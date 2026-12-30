//! `fp review`: before committing, whether the change wants refactoring first. It measures
//! each changed file before and after and reports what the change added: discarded errors,
//! functions pushed among the repository's most branching, paired operations (these decide the
//! verdict), and new I/O and configuration gates, how many code files it spans and the usual
//! partners it leaves out (notes). A finding whose confident strength is for a purpose
//! `[decide]` doesn't list costs one line, as in `fp plan`, and never the verdict. Advice
//! only: it never fails.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::diff_text::{AS_GIT_MAKES_IT, git_diff};
use crate::hazards::Spot;
use crate::measure::{FileMetrics, operation_pairs};
use crate::project::Project;
use crate::scratch::ScratchDir;
use crate::testcode::TestRules;

/// What to compare.
#[derive(Clone, Debug)]
pub enum Against {
    /// The working tree (and untracked files) against the commit it shares with this base
    /// (`git merge-base <base> HEAD`).
    WorkingTree(String),
    /// The index against HEAD: what `git commit` would record.
    Staged,
}

/// One thing the change added.
#[derive(Clone, Debug, Serialize)]
pub struct Added {
    pub kind: &'static str,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub text: String,
    /// Whether it decides the verdict (otherwise a note).
    pub decides: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Review {
    pub files: Vec<String>,
    /// Changed paths fp doesn't measure (docs, scripts, data), named once rather than dropped.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_measured: Vec<String>,
    pub code_files: usize,
    pub verdict: &'static str,
    pub added: Vec<Added>,
    /// What the findings the change brings whose strength only advises cost here, strongest
    /// first (`fp plan`'s cost line, for the same reason).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cost: Vec<crate::plan::Cost>,
    /// What the findings the change brings add up to in agent turns, for reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_turns: Option<crate::priors::ExpectedTurns>,
    /// Files that changed with a changed file in at least half its changes, left out here. In the
    /// data always; the text names them only with `all`.
    pub missing_partners: Vec<(String, String, f64)>,
    /// Why the repository's committed calibration may no longer describe it, if so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_calibration: Option<String>,
    /// Project guidance blocks fired by the change's paths or added lines, in configuration
    /// order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<crate::guidance::Fired>,
    /// Changed code files whose clean result fp can't vouch for, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unvouched: Vec<Unvouched>,
    /// What the change did to duplication and dead code (`crate::change`): in the JSON only, and
    /// only when it could be measured (the reason is said on stderr otherwise).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_measures: Option<crate::change::Change>,
    /// What the change names and can't be read, so none of the above counts it.
    #[serde(skip)]
    pub unreadable: Vec<String>,
}

/// A changed code file whose clean result fp can't vouch for: fp couldn't read all of it, or a
/// finding that decides here was never measured in its language (and the repository isn't
/// calibrated for it), so finding nothing says less than it seems to.
#[derive(Clone, Debug, Serialize)]
pub struct Unvouched {
    pub file: String,
    pub language: &'static str,
    /// fp couldn't measure it at all.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unmeasured: bool,
    /// The first line fp's parser couldn't make sense of: past it, checks may miss things.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<usize>,
    /// Findings fp review's checks decide on here that no later-fix study measured in its
    /// language, with no calibration for them here (`priors::unstudied_in`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unstudied: Vec<&'static str>,
}

/// The findings fp review's checks may decide on: what a clean result in a file says it hasn't.
const DECIDING_CHECKS: &[&str] = &["swallowed_errors", "complex_function", "paired_state"];

pub(crate) fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = crate::diff_text::command(repo)
        .args(args)
        .output()
        .context("running git")?;
    if !out.status.success() {
        anyhow::bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

/// A changed path (relative to the repository), and its contents before and after (`None`:
/// it didn't exist then).
type Change = (String, Option<Vec<u8>>, Option<Vec<u8>>);

/// A changed code path and the sides the review reads, borrowed from [`ChangeAnswers`].
type SideRef<'a> = (&'a str, Option<&'a [u8]>, Option<&'a [u8]>);

/// What a change to the working tree names that can't be read, relative to the repository: a
/// file, or the directory that keeps the files in it from being looked at. A review of the index
/// reads none of them.
fn unreadable_in<'a>(
    repo: &Path,
    against: &Against,
    names: impl IntoIterator<Item = &'a String>,
) -> BTreeSet<String> {
    let mut unread = BTreeSet::new();
    if matches!(against, Against::Staged) {
        return unread;
    }
    for name in names {
        match std::fs::symlink_metadata(repo.join(name)) {
            Ok(m) if m.is_file() => {
                let opened = std::fs::File::open(repo.join(name));
                if opened.is_err_and(|e| crate::walk::cannot_read(&e)) {
                    unread.insert(name.clone());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                let seen = Path::new(name)
                    .ancestors()
                    .find(|d| repo.join(d).symlink_metadata().is_ok());
                if let Some(dir) = seen.filter(|d| !d.as_os_str().is_empty()) {
                    unread.insert(dir.to_string_lossy().into_owned());
                }
            }
            _ => {}
        }
    }
    unread
}

/// Whether `name` is one of `unread`, or in one.
fn under(unread: &BTreeSet<String>, name: &str) -> bool {
    unread.iter().any(|u| Path::new(name).starts_with(u))
}

/// Arguments for `git diff` that keep it from opening any of `unread`.
fn without(unread: &BTreeSet<String>) -> Vec<String> {
    let mut args: Vec<String> = unread
        .iter()
        .map(|u| format!(":(top,literal,exclude){u}"))
        .collect();
    if !args.is_empty() {
        args.insert(0, "--".to_owned());
    }
    args
}

/// One changed path's two sides as `git diff --raw` gives them: the modes and object ids.
/// A zero mode is a side that isn't there; a zero object id is no object for that side (the
/// working tree side of `git diff`, or an intent-to-add file's new side).
#[derive(Clone, Debug)]
struct RawChange {
    old_mode: u32,
    new_mode: u32,
    old_oid: String,
    new_oid: String,
    status: u8,
    /// The raw path was valid UTF-8 (a path that isn't has no name git can be asked by).
    valid_utf8: bool,
}

/// Whether a mode is a blob (bytes in an object, a symlink's target among them), rather than
/// a tree or a submodule's commit.
fn mode_is_blob(mode: u32) -> bool {
    mode != 0 && mode != 0o040000 && mode != 0o160000
}

/// Whether a mode is a symbolic link or a submodule's pointer: neither is a file with bytes
/// to count, whatever its name suggests.
fn mode_is_link(mode: u32) -> bool {
    mode == 0o120000 || mode == 0o160000
}

/// An object id that names no object (all zeros, or absent in a synthetic entry).
fn zero_oid(oid: &str) -> bool {
    oid.bytes().all(|b| b == b'0')
}

/// `git diff --raw --no-abbrev --no-renames -z` entries: one header and one path per NUL
/// separator. A header is `:oldmode newmode oldoid newoid status`.
fn parse_raw_changes(out: &[u8]) -> Result<BTreeMap<String, RawChange>> {
    let mut entries = BTreeMap::new();
    let mut tokens = out.split(|&b| b == 0);
    while let Some(header) = tokens.next() {
        if header.is_empty() {
            continue;
        }
        let path = tokens.next().ok_or_else(|| {
            anyhow::anyhow!(
                "git diff --raw: no path after {}",
                String::from_utf8_lossy(header)
            )
        })?;
        if path.is_empty() {
            continue;
        }
        let header = String::from_utf8_lossy(header);
        let rest = header
            .strip_prefix(':')
            .ok_or_else(|| anyhow::anyhow!("git diff --raw: unexpected header {header}"))?;
        let mut fields = rest.split(' ');
        let old_mode = fields
            .next()
            .ok_or_else(|| anyhow::anyhow!("git diff --raw: no old mode in {header}"))?;
        let new_mode = fields
            .next()
            .ok_or_else(|| anyhow::anyhow!("git diff --raw: no new mode in {header}"))?;
        let old_oid = fields
            .next()
            .ok_or_else(|| anyhow::anyhow!("git diff --raw: no old object id in {header}"))?
            .to_owned();
        let new_oid = fields
            .next()
            .ok_or_else(|| anyhow::anyhow!("git diff --raw: no new object id in {header}"))?
            .to_owned();
        let status = fields
            .next()
            .ok_or_else(|| anyhow::anyhow!("git diff --raw: no status in {header}"))?
            .as_bytes()
            .first()
            .copied()
            .unwrap_or(b'?');
        if fields.next().is_some() {
            anyhow::bail!("git diff --raw: unexpected header {header}");
        }
        let old_mode = u32::from_str_radix(old_mode, 8)
            .with_context(|| format!("git diff --raw: bad old mode {old_mode} in {header}"))?;
        let new_mode = u32::from_str_radix(new_mode, 8)
            .with_context(|| format!("git diff --raw: bad new mode {new_mode} in {header}"))?;
        let valid_utf8 = std::str::from_utf8(path).is_ok();
        let key = String::from_utf8_lossy(path).into_owned();
        let change = RawChange {
            old_mode,
            new_mode,
            old_oid,
            new_oid,
            status,
            valid_utf8,
        };
        // Two paths that differ only in bytes UTF-8 has no spelling for get the same lossy
        // name; the valid UTF-8 path wins, whatever their order in git's answer.
        match entries.entry(key) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(change);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                if valid_utf8 && !slot.get().valid_utf8 {
                    slot.insert(change);
                }
            }
        }
    }
    Ok(entries)
}

/// The mode git's tree at `base` gives `name`, asked by name alone (no object read): `None`
/// where the base has no such path. A path with a glob character is literal, not a pattern.
fn base_mode(repo: &Path, base: &str, name: &str) -> Result<Option<u32>> {
    let out = git(
        repo,
        &["--literal-pathspecs", "ls-tree", "-z", base, "--", name],
    )?;
    let Some(entry) = out.split(|&b| b == 0).find(|e| !e.is_empty()) else {
        return Ok(None);
    };
    let meta = entry.split(|&b| b == b'\t').next().unwrap_or(entry);
    let text = String::from_utf8_lossy(meta);
    let mode = text
        .split_whitespace()
        .next()
        .with_context(|| format!("git ls-tree {base}: no mode for {name}"))?;
    Ok(Some(u32::from_str_radix(mode, 8).with_context(|| {
        format!("git ls-tree {base}: bad mode {mode}")
    })?))
}

/// Whether a changed path is one `change_measures` reads at the base: a packaging file at the
/// repository's root, or a file without an extension.
fn packaging_candidate(name: &str) -> bool {
    matches!(
        name,
        "pyproject.toml" | "setup.py" | "setup.cfg" | "package.json"
    ) || Path::new(name).extension().is_none()
}

/// The answers to git's questions about one change, asked once: the changed paths with their
/// modes and object ids (`git diff --raw`), untracked files when reviewing the working tree,
/// which of them can't be read, and the bytes of each changed code file's two sides from one
/// `git cat-file --batch` (with the base bytes of packaging files when `need_packaging`).
pub struct ChangeAnswers {
    against: Against,
    initial: bool,
    entries: BTreeMap<String, RawChange>,
    names: Vec<String>,
    untracked: Vec<String>,
    unread: BTreeSet<String>,
    code: Vec<Change>,
    old_extra: BTreeMap<String, Option<Vec<u8>>>,
    /// Changed paths whose base side is a blob git's tree knows, yet no bytes came back: a
    /// lost object, not a path that isn't there.
    lost_base: BTreeSet<String>,
}

impl ChangeAnswers {
    /// Ask git and the file system once about `against` (a working tree base is resolved to its
    /// merge base here, once).
    pub fn gather(repo: &Path, against: &Against, need_packaging: bool) -> Result<Self> {
        Self::gather_initial(repo, against, need_packaging, false)
    }

    /// Gather an initial staged change against git's empty tree, when HEAD was found unborn.
    pub fn gather_initial(
        repo: &Path,
        against: &Against,
        need_packaging: bool,
        initial: bool,
    ) -> Result<Self> {
        let against = match against {
            Against::WorkingTree(base) => Against::WorkingTree(merge_base(repo, base)?),
            Against::Staged => Against::Staged,
        };
        let mut args = vec!["diff"];
        if matches!(&against, Against::Staged) {
            args.push("--cached");
        }
        args.extend(["--raw", "--no-abbrev", "-z", "--no-renames"]);
        let base = match &against {
            Against::Staged => "HEAD".to_owned(),
            Against::WorkingTree(base) => base.clone(),
        };
        // Only an unborn HEAD compares the index against git's empty tree.
        if !initial {
            args.push(&base);
        }
        let mut entries = parse_raw_changes(&git(repo, &args)?)?;
        if initial && entries.values().any(|entry| entry.status == b'U') {
            anyhow::bail!(
                "the index has unresolved conflicts; resolve and stage them before review"
            );
        }
        let untracked = match &against {
            Against::Staged => Vec::new(),
            Against::WorkingTree(_) => {
                let out = git(repo, &["ls-files", "-z", "--others", "--exclude-standard"])?;
                let names: Vec<(String, bool)> = out
                    .split(|&b| b == 0)
                    .filter(|n| !n.is_empty())
                    .map(|raw| {
                        (
                            String::from_utf8_lossy(raw).into_owned(),
                            std::str::from_utf8(raw).is_ok(),
                        )
                    })
                    .collect();
                for (name, valid_utf8) in &names {
                    let untracked = RawChange {
                        old_mode: 0,
                        new_mode: 0,
                        old_oid: String::new(),
                        new_oid: String::new(),
                        status: b'A',
                        valid_utf8: *valid_utf8,
                    };
                    match entries.entry(name.clone()) {
                        std::collections::btree_map::Entry::Vacant(slot) => {
                            slot.insert(untracked);
                        }
                        std::collections::btree_map::Entry::Occupied(mut slot) => {
                            // An invalid tracked path sharing the lossy name must not hide a
                            // valid untracked file that is the one this working tree has.
                            if *valid_utf8 && !slot.get().valid_utf8 {
                                slot.insert(untracked);
                            }
                        }
                    }
                }
                names.into_iter().map(|(name, _)| name).collect()
            }
        };
        // An unmerged path's raw line need not carry the base's mode (a conflict's old side
        // can be the index's stage, not the base); ask git for the base mode of those paths
        // only, once each.
        for (name, entry) in entries.iter_mut() {
            if entry.status == b'U' {
                entry.old_mode = base_mode(repo, &base, name)?.unwrap_or(0);
            }
        }
        let names: Vec<String> = entries.keys().cloned().collect();
        let unread = unreadable_in(repo, &against, &names);
        let code_names: Vec<String> = names
            .iter()
            .filter(|n| {
                entries
                    .get(n.as_str())
                    .is_some_and(|entry| entry.valid_utf8)
                    && crate::lang::Language::of(Path::new(n.as_str())).is_some()
                    && !under(&unread, n)
            })
            .cloned()
            .collect();
        let mut specs: Vec<String> = Vec::new();
        let mut old_slots: Vec<Option<usize>> = Vec::with_capacity(code_names.len());
        let mut new_slots: Vec<Option<usize>> = Vec::with_capacity(code_names.len());
        let head = match &against {
            Against::Staged => "HEAD".to_owned(),
            Against::WorkingTree(base) => base.clone(),
        };
        for name in &code_names {
            let entry = &entries[name];
            // A working-tree conflict's raw old object is the index's stage 2, not the base:
            // read the base by name there, as a staged unmerged entry's index has no file to
            // read. Every other side can be fetched by the object id the raw answer named.
            let old = match &against {
                Against::Staged if entry.status == b'U' => Some(format!("{head}:{name}")),
                Against::Staged if mode_is_blob(entry.old_mode) && !zero_oid(&entry.old_oid) => {
                    Some(entry.old_oid.clone())
                }
                Against::Staged if mode_is_blob(entry.old_mode) => Some(format!("{head}:{name}")),
                Against::Staged => None,
                Against::WorkingTree(_) => Some(format!("{head}:{name}")),
            }
            .map(|spec| {
                let i = specs.len();
                specs.push(spec);
                i
            });
            let new = (matches!(&against, Against::Staged)
                && entry.status != b'U'
                && mode_is_blob(entry.new_mode)
                && !zero_oid(&entry.new_oid))
            .then(|| {
                let i = specs.len();
                specs.push(entry.new_oid.clone());
                i
            });
            old_slots.push(old);
            new_slots.push(new);
        }
        let code_set: BTreeSet<&str> = code_names.iter().map(String::as_str).collect();
        let mut extra_slots: Vec<(String, usize)> = Vec::new();
        if need_packaging {
            for name in &names {
                if code_set.contains(name.as_str()) || under(&unread, name) {
                    continue;
                }
                if packaging_candidate(name) {
                    let i = specs.len();
                    specs.push(format!("{head}:{name}"));
                    extra_slots.push((name.clone(), i));
                }
            }
        }
        let mut fetched = blobs(repo, &specs);
        let mut lost_base = BTreeSet::new();
        let mut code = Vec::with_capacity(code_names.len());
        for (i, name) in code_names.into_iter().enumerate() {
            let before = old_slots[i].and_then(|j| fetched[j].take());
            let entry = entries
                .get(name.as_str())
                .expect("changed path has an entry");
            if entry.valid_utf8 && mode_is_blob(entry.old_mode) && before.is_none() {
                lost_base.insert(name.clone());
            }
            let after = match &against {
                Against::Staged => new_slots[i].and_then(|j| fetched[j].take()),
                Against::WorkingTree(_) => std::fs::read(repo.join(&name)).ok(),
            };
            code.push((name, before, after));
        }
        let mut old_extra = BTreeMap::new();
        for (name, j) in extra_slots {
            let before = fetched[j].take();
            let entry = entries
                .get(name.as_str())
                .expect("changed path has an entry");
            if entry.valid_utf8 && mode_is_blob(entry.old_mode) && before.is_none() {
                lost_base.insert(name.clone());
            }
            old_extra.insert(name, before);
        }
        Ok(Self {
            against,
            initial,
            entries,
            names,
            untracked,
            unread,
            code,
            old_extra,
            lost_base,
        })
    }

    fn base(&self) -> &str {
        match &self.against {
            Against::Staged => "HEAD",
            Against::WorkingTree(base) => base,
        }
    }

    fn code_change(&self, name: &str) -> Option<&Change> {
        let i = self
            .code
            .binary_search_by(|(n, _, _)| n.as_str().cmp(name))
            .ok()?;
        self.code.get(i)
    }

    /// The bytes of `name` at the base, as one side of the change: `None` where no file is
    /// there (absent, a directory or a submodule), or where git's object is lost (see
    /// [`ChangeAnswers::base_lost`]).
    fn base_before(&self, name: &str) -> Option<Vec<u8>> {
        if let Some((_, before, _)) = self.code_change(name) {
            return before.clone();
        }
        self.old_extra.get(name).cloned().flatten()
    }

    /// The bytes of `name`'s side the walk should judge: the after side when there is one,
    /// otherwise the before side. Code bytes were already read by `gather`; other files are
    /// read here from the index or working tree, and from the base for a deletion.
    fn visible_bytes(
        &self,
        repo: &Path,
        name: &str,
        blobs: &mut crate::blob_batch::BlobReader,
    ) -> Option<Vec<u8>> {
        if let Some((_, before, after)) = self.code_change(name) {
            return after.clone().or_else(|| before.clone());
        }
        let entry = self.entries.get(name)?;
        let after = match &self.against {
            Against::WorkingTree(_) => {
                let path = repo.join(name);
                (path.symlink_metadata().is_ok()).then(|| std::fs::read(path).unwrap_or_default())
            }
            Against::Staged if entry.status == b'U' => Some(Vec::new()),
            Against::Staged if mode_is_blob(entry.new_mode) => {
                if zero_oid(&entry.new_oid) {
                    Some(Vec::new())
                } else {
                    match blobs.checked_bytes(&entry.new_oid) {
                        Ok(Some(bytes)) => Some(bytes),
                        Ok(None) | Err(_) => Some(Vec::new()),
                    }
                }
            }
            Against::Staged => None,
        };
        if after.is_some() {
            return after;
        }
        if !entry.valid_utf8 || !mode_is_blob(entry.old_mode) {
            return None;
        }
        match blobs.checked_bytes(&format!("{}:{name}", self.base())) {
            Ok(Some(bytes)) => Some(bytes),
            Ok(None) | Err(_) => Some(Vec::new()),
        }
    }

    /// Whether `name`'s base side is a blob whose bytes git could not give: missing data, not
    /// "not there".
    fn base_lost(&self, name: &str) -> bool {
        self.lost_base.contains(name)
    }

    /// Every changed path, sorted and without repeats.
    fn names(&self) -> &[String] {
        &self.names
    }

    /// The changed paths packaging files are read from, minus those under a path that can't
    /// be read.
    fn packaging_names(&self) -> Vec<String> {
        self.names
            .iter()
            .filter(|n| !under(&self.unread, n))
            .cloned()
            .collect()
    }
}

/// What `git cat-file blob` would print for each of `specs` (`<rev>:<path>`, or `:<path>` for
/// the index), `None` where git has no such blob, in one `git cat-file --batch`. What isn't a blob at a path
/// (a directory, a submodule's pointer: git has a tree or a commit there) is no file, and is
/// `None` as a missing path is. A spec git can't be asked in one line (a name with a line break)
/// and any trouble with the batch go to `git cat-file blob` one by one, which says the same.
fn blobs(repo: &Path, specs: &[String]) -> Vec<Option<Vec<u8>>> {
    blobs_by(repo, specs, batch)
}

/// `blobs`, with the batch (`batch` itself, or what a test puts in its place).
fn blobs_by(
    repo: &Path,
    specs: &[String],
    batch: impl FnOnce(&Path, &[String]) -> Option<Vec<Option<Vec<u8>>>>,
) -> Vec<Option<Vec<u8>>> {
    let one_by_one = |specs: &[String]| -> Vec<Option<Vec<u8>>> {
        specs
            .iter()
            .map(|s| git(repo, &["cat-file", "blob", s]).ok())
            .collect()
    };
    if specs.is_empty() {
        return Vec::new();
    }
    if specs.iter().any(|s| s.contains(['\n', '\r'])) {
        return one_by_one(specs);
    }
    batch(repo, specs).unwrap_or_else(|| one_by_one(specs))
}

/// The batch itself; `None` when git or its answer isn't as expected. The requests are written
/// from another thread while the answers are read, so neither side waits on a full pipe.
fn batch(repo: &Path, specs: &[String]) -> Option<Vec<Option<Vec<u8>>>> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.quotePath=false", "cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let mut stdout = std::io::BufReader::new(child.stdout.take()?);
    let got = std::thread::scope(|scope| {
        scope.spawn(move || {
            let mut w = std::io::BufWriter::new(&mut stdin);
            for s in specs {
                if writeln!(w, "{s}").is_err() {
                    break;
                }
            }
            let _ = w.flush();
            // `stdin` drops here: git sees the end of the requests.
        });
        let got = crate::blob_batch::answers(specs, &mut stdout);
        if got.is_none() {
            // So the thread writing the requests, if git is no longer reading, gets an error.
            let _ = child.kill();
        }
        got
    });
    let _ = child.wait();
    got
}

/// The lines a change adds, for guidance diff triggers: git diff -U0 (staged against HEAD or
/// the working tree against the base), plus every line of untracked files in the working tree.
fn added_lines_for_guidance(
    repo: &Path,
    against: &Against,
    unread: &BTreeSet<String>,
    untracked: &[String],
    initial: bool,
) -> Result<Vec<String>> {
    let leave = without(unread);
    let mut args = match against {
        Against::Staged if initial => vec!["--cached", "-U0", "--no-renames"],
        Against::Staged => vec!["--cached", "-U0", "--no-renames", "HEAD"],
        Against::WorkingTree(base) => vec!["-U0", "--no-renames", base],
    };
    args.extend(leave.iter().map(String::as_str));
    let out = git_diff(repo, &args)?;
    let mut lines = Vec::new();
    let mut in_hunk = false;
    for line in out.lines() {
        if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk && let Some(added) = line.strip_prefix('+') {
            lines.push(added.to_owned());
        }
    }
    if let Against::WorkingTree(_) = against {
        for name in untracked
            .iter()
            .filter(|l| !l.is_empty() && !under(unread, l))
        {
            if let Ok(bytes) = std::fs::read(repo.join(name)) {
                let text = String::from_utf8_lossy(&bytes);
                lines.extend(text.lines().map(str::to_owned));
            }
        }
    }
    Ok(lines)
}

fn measured(
    repo: &Path,
    name: &str,
    code: &[u8],
    tests: &crate::testcode::TestRules,
) -> Option<(FileMetrics, Vec<Spot>)> {
    let path = PathBuf::from(name);
    let (language, grammar) = crate::lang::Language::of(&path)?;
    let full = repo.join(name);
    let inputs = tests.inputs(language, grammar, &path, &full, true);
    let (mut metrics, spots) =
        crate::measure::measure_file_with_spots(&full, &path, code, &inputs).ok()?;
    // The review reads only these; the rest of a measurement is dropped before the next file
    // is read, so a large change keeps only what it uses.
    metrics.facts = Default::default();
    metrics.dead_facts = None;
    metrics.types = Vec::new();
    metrics.repeats = Vec::new();
    metrics.dead = Vec::new();
    metrics.test_only = Vec::new();
    metrics.test_regions = Vec::new();
    metrics.path = String::new();
    for f in &mut metrics.functions {
        f.copies = Vec::new();
    }
    Some((metrics, spots))
}

/// The branches past which a function stands out: the repository's top 1% (at least 10), as
/// the overview's complex_function has it.
pub fn complex_threshold(project: &Project) -> u64 {
    let v: Vec<u64> = project
        .files
        .iter()
        .filter(|f| !f.is_test)
        .flat_map(|f| &f.functions)
        .filter(|g| !g.is_test)
        .map(|g| g.cyclomatic)
        .collect();
    complex_threshold_of(v)
}

/// The branches past which a function stands out, from the branches of every function.
pub fn complex_threshold_of(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    let i = ((v.len() as f64) * 0.99).floor() as usize;
    v.get(i.min(v.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0)
        .max(10)
}

/// What a changed file read to (`review` reads them in parallel).
#[allow(clippy::large_enum_variant)] // one value per changed file, used once and dropped
enum Read<'a> {
    Deleted,
    Unmeasured(String),
    Test(String),
    Code {
        name: String,
        now: FileMetrics,
        was: Option<FileMetrics>,
        spots_was: Vec<Spot>,
        spots_now: Vec<Spot>,
        before: Option<&'a [u8]>,
        after: &'a [u8],
    },
}

/// One changed file, before and after.
struct Changed {
    shown: String,
    now: FileMetrics,
    was: Option<FileMetrics>,
    spots_now: Vec<Spot>,
    spots_was: Vec<Spot>,
}

/// Hazards in the new version whose code wasn't there before: discarded errors (they decide)
/// and I/O calls, by kind (notes).
fn new_hazards(c: &Changed, out: &mut Vec<Added>) {
    let mut had: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for s in &c.spots_was {
        *had.entry((s.kind, s.code.as_str())).or_default() += 1;
    }
    let mut io_new: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for s in &c.spots_now {
        let left = had.entry((s.kind, s.code.as_str())).or_default();
        if *left > 0 {
            *left -= 1;
        } else if s.kind == "swallowed_errors" {
            out.push(Added {
                kind: "swallowed_errors",
                file: c.shown.clone(),
                line: Some(s.line),
                text: format!("discards an error: {}", s.code),
                decides: true,
            });
        } else if s.kind == "external_io" {
            io_new.entry(s.what.as_str()).or_default().push(s.line);
        }
    }
    for (what, lines) in io_new {
        let what = if what == "files" { "file" } else { what };
        out.push(Added {
            kind: "external_io",
            file: c.shown.clone(),
            line: lines.first().copied(),
            text: count(lines.len(), &format!("{what} I/O call")),
            decides: false,
        });
    }
}

/// Configuration gates the new version has and the old didn't (notes).
fn new_gates(c: &Changed, out: &mut Vec<Added>) {
    let gates = |s: &[Spot]| -> BTreeSet<String> {
        s.iter()
            .filter(|s| s.kind == "config_gates")
            .map(|s| s.what.clone())
            .collect()
    };
    for g in gates(&c.spots_now).difference(&gates(&c.spots_was)) {
        let line = c
            .spots_now
            .iter()
            .find(|s| s.kind == "config_gates" && &s.what == g);
        out.push(Added {
            kind: "config_gates",
            file: c.shown.clone(),
            line: line.map(|s| s.line),
            text: format!("a new configuration gate, {g}: the change must hold under it"),
            decides: false,
        });
    }
}

/// Paired operations (open/close and the like) the new version has and the old didn't.
fn new_pairs(c: &Changed, out: &mut Vec<Added>) {
    let pairs = |f: &FileMetrics| -> BTreeSet<(String, String)> {
        operation_pairs(f.functions.iter().map(|g| g.name.as_str()))
            .into_iter()
            .collect()
    };
    let was = c.was.as_ref().map(pairs).unwrap_or_default();
    for (a, b) in pairs(&c.now).difference(&was) {
        out.push(Added {
            kind: "paired_state",
            file: c.shown.clone(),
            line: c
                .now
                .functions
                .iter()
                .find(|g| &g.name == a)
                .map(|g| g.start_line),
            text: format!(
                "a new paired operation, {a} / {b}: keep the pair in one place or behind a guard"
            ),
            decides: true,
        });
    }
}

/// The branches each function of the result had before the change, by position in
/// `c.now.functions`. A name that is unique on both sides is its function's. Closures share one
/// (`outer.<anonymous>`), so those are paired within the name by their tokens (the clone
/// tokens): identical ones first, then the most alike first, at least [`CLOSURE_SIMILARITY`] of
/// the longer one's tokens, one to one, ties in file order. One with no old version is new, and
/// is never compared with another closure's branches. Known limit: a single closure replaced
/// by another of the same name still pairs, and can read as grown. A closure too short to have
/// tokens (under `clones::MIN_TOKENS`) pairs only with an unchanged one (the same counts). Only
/// the functions `grown_functions` can report (not tests, at least `complex` branches) are
/// looked up; a name with none of those is left alone.
fn branches_before(c: &Changed, complex: u64, max_work: usize) -> Vec<Option<u64>> {
    use std::collections::{HashMap, VecDeque};
    let Some(was) = c.was.as_ref() else {
        return vec![None; c.now.functions.len()];
    };
    let mut old: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, g) in was.functions.iter().enumerate() {
        old.entry(g.name.as_str()).or_default().push(i);
    }
    let mut new: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, g) in c.now.functions.iter().enumerate() {
        new.entry(g.name.as_str()).or_default().push(i);
    }
    // Each function's tokens, by its place in `functions`.
    fn tokens(f: &FileMetrics) -> Vec<Option<&[u32]>> {
        let mut v = vec![None; f.functions.len()];
        for t in &f.clone_tokens {
            if let Some(slot) = v.get_mut(t.function) {
                *slot = Some(t.ids.as_slice());
            }
        }
        v
    }
    let (ids_was, ids_now) = (tokens(was), tokens(&c.now));
    let mut out = vec![None; c.now.functions.len()];
    for (name, rs) in &new {
        let Some(ps) = old.get(name) else { continue };
        if !rs.iter().any(|&r| {
            let g = &c.now.functions[r];
            !g.is_test && g.cyclomatic >= complex
        }) {
            continue;
        }
        if let ([r], [p]) = (rs.as_slice(), ps.as_slice()) {
            out[*r] = Some(was.functions[*p].cyclomatic);
            continue;
        }
        let (mut ps, mut rs) = (ps.clone(), rs.clone());
        ps.sort_unstable();
        rs.sort_unstable();
        // Identical first: the same tokens, or, too short to have any, the same counts; the
        // first old one in file order.
        let counts = |g: &crate::measure::FunctionMetrics| (g.cyclomatic, g.lexical_tokens, g.sloc);
        let mut by_tokens: HashMap<&[u32], VecDeque<usize>> = HashMap::new();
        let mut by_counts: HashMap<(u64, u64, u64), VecDeque<usize>> = HashMap::new();
        for &p in &ps {
            match ids_was[p] {
                Some(t) => by_tokens.entry(t).or_default().push_back(p),
                None => by_counts
                    .entry(counts(&was.functions[p]))
                    .or_default()
                    .push_back(p),
            }
        }
        let mut taken_p = vec![false; was.functions.len()];
        let mut left = Vec::new();
        for r in rs {
            let found = match ids_now[r] {
                Some(t) => by_tokens.get_mut(t).and_then(VecDeque::pop_front),
                None => by_counts
                    .get_mut(&counts(&c.now.functions[r]))
                    .and_then(VecDeque::pop_front),
            };
            match found {
                Some(p) => {
                    out[r] = Some(was.functions[p].cyclomatic);
                    taken_p[p] = true;
                }
                None => left.push(r),
            }
        }
        ps.retain(|&p| !taken_p[p]);
        // Then the most alike first. The longest common subsequence is at most the shorter
        // one's length, so a pair whose lengths differ by more than the bar is not compared.
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        let mut work = 0usize;
        'count: for &r in &left {
            let Some(b) = ids_now[r] else { continue };
            for &p in &ps {
                let Some(a) = ids_was[p] else { continue };
                if (a.len().min(b.len()) as f64) >= CLOSURE_SIMILARITY * a.len().max(b.len()) as f64
                {
                    pairs.push((r, p));
                    // The bit-parallel comparison reads each token of one against the words of the other.
                    work = work.saturating_add(b.len() * a.len().div_ceil(64));
                    if work > max_work {
                        // Leave at once: the pairs listed so far would only use memory.
                        break 'count;
                    }
                }
            }
        }
        if work > max_work {
            // Too many to compare: none of these pairs, so they read as new, not as grown.
            continue;
        }
        let mut masks: HashMap<usize, crate::clones::lcs::Masks> = HashMap::new();
        let mut cand: Vec<(f64, usize, usize)> = Vec::new();
        for (r, p) in pairs {
            let (Some(a), Some(b)) = (ids_was[p], ids_now[r]) else {
                continue;
            };
            let m = masks
                .entry(p)
                .or_insert_with(|| crate::clones::lcs::Masks::new(a));
            let sim = m.lcs(b) as f64 / a.len().max(b.len()) as f64;
            if sim >= CLOSURE_SIMILARITY {
                cand.push((sim, r, p));
            }
        }
        cand.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
        let mut taken_r = vec![false; c.now.functions.len()];
        for (_, r, p) in cand {
            if !taken_r[r] && !taken_p[p] {
                out[r] = Some(was.functions[p].cyclomatic);
                taken_r[r] = true;
                taken_p[p] = true;
            }
        }
    }
    out
}

/// The most work (word steps of the bit-parallel comparison: the tokens of one closure times the
/// 64-token words of the other, summed over the pairs) spent on the closures of one name, after
/// the identical ones are paired and the ones whose lengths differ by more than the bar are left
/// out. More, and none of them is compared: they read as new, not as grown. About 2,000
/// callbacks of one name, all edited, are 4 million pairs; 300 closures of 150 branches, 90,000
/// pairs of 1,700 tokens each.
const MAX_CLOSURE_WORK: usize = 20_000_000;

/// How much of the longer closure's tokens the two share (their longest common subsequence)
/// for one to be the other's old version. A choice, not a measurement: the clone search's bar
/// is 0.93 of the shorter, which would lose a closure that really grows.
const CLOSURE_SIMILARITY: f64 = 0.5;

/// Functions the change pushed past the repository's most branching.
fn grown_functions(c: &Changed, complex: u64, out: &mut Vec<Added>) {
    grown_within(c, complex, MAX_CLOSURE_WORK, out);
}

/// `grown_functions`, comparing closures by their tokens up to `max_work`.
fn grown_within(c: &Changed, complex: u64, max_work: usize, out: &mut Vec<Added>) {
    let before = branches_before(c, complex, max_work);
    for (g, old) in c.now.functions.iter().zip(before) {
        if g.is_test || g.cyclomatic < complex {
            continue;
        }
        // Already past the line, a branch or two more says little: it counts when the change
        // takes it past the line, or adds 5 or more.
        if old.is_some_and(|o| o >= complex && g.cyclomatic < o + 5) {
            continue;
        }
        let what = match old {
            Some(o) => format!("{} grew from {o} to {} branches", g.name, g.cyclomatic),
            None => format!("new function {} has {} branches", g.name, g.cyclomatic),
        };
        out.push(Added {
            kind: "complex_function",
            file: c.shown.clone(),
            line: Some(g.start_line),
            text: format!("{what} (the repository's top 1% starts at {complex})"),
            decides: true,
        });
    }
}

/// What the findings of one changed code file add: its hazards, gates, pairs and grown
/// functions.
fn added_for(c: &Changed, complex: u64, out: &mut Vec<Added>) {
    new_hazards(c, out);
    new_gates(c, out);
    new_pairs(c, out);
    grown_functions(c, complex, out);
}

/// One changed file: its name, its contents before and after the change (`None` where the file
/// isn't there).
pub type ChangedFile = (String, Option<Vec<u8>>, Option<Vec<u8>>);

/// What a change adds, from its changed files' contents before and after (`None`: the file
/// didn't exist then), as `fp review --base` would report them before the research decides
/// which may call for a refactor: `decides` is what the rules allow (true for the discarded
/// errors, paired operations and grown functions). `base` is the root the names are under (for
/// the display path and test conventions); `complex` the repository's top-1% branches
/// (`complex_threshold`). Files fp doesn't read, test files and deletions are skipped.
pub fn added_of(
    base: &Path,
    tests: &TestRules,
    complex: u64,
    changed: &[ChangedFile],
) -> Vec<Added> {
    let mut added = Vec::new();
    for (name, before, after) in changed {
        let Some(after) = after else { continue };
        let Some((now, spots_now)) = measured(base, name, after, tests).filter(|(m, _)| !m.is_test)
        else {
            continue;
        };
        let (was, spots_was) = match before
            .as_deref()
            .and_then(|b| measured(base, name, b, tests))
        {
            Some((m, s)) => (Some(m), s),
            None => (None, Vec::new()),
        };
        let c = Changed {
            shown: name.clone(),
            was,
            spots_was,
            spots_now,
            now,
        };
        added_for(&c, complex, &mut added);
    }
    added
}

/// The commit at which `repo` forked from `base`: `git merge-base base HEAD`.
fn merge_base(repo: &Path, base: &str) -> Result<String> {
    let out = git(repo, &["merge-base", base, "HEAD"])?;
    let sha = String::from_utf8_lossy(&out).trim().to_owned();
    anyhow::ensure!(
        !sha.is_empty(),
        "git merge-base {base} HEAD: no common ancestor"
    );
    Ok(sha)
}

/// `git diff --numstat` with `args`.
fn numstat(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut all = vec!["diff"];
    all.extend(AS_GIT_MAKES_IT);
    all.push("--numstat");
    all.extend(args);
    git(repo, &all)
}

#[cfg(test)]
pub(crate) fn changed_lines(repo: &Path, against: &Against, unread: &BTreeSet<String>) -> usize {
    changed_lines_for_base(repo, against, unread, false)
}

/// Lines the change adds and removes, in every file (git's numstat; binary files count 0).
fn changed_lines_for_base(
    repo: &Path,
    against: &Against,
    unread: &BTreeSet<String>,
    initial: bool,
) -> usize {
    let leave = without(unread);
    let mut args = match against {
        Against::Staged if initial => vec!["--cached", "-z"],
        Against::Staged => vec!["--cached", "-z", "HEAD"],
        Against::WorkingTree(base) => vec!["-z", base],
    };
    args.extend(leave.iter().map(String::as_str));
    let out = numstat(repo, &args);
    let text = String::from_utf8_lossy(&out.unwrap_or_default()).into_owned();
    crate::gitpath::numstat_z(&text)
        .iter()
        .map(|e| (e.added.unwrap_or(0) + e.deleted.unwrap_or(0)) as usize)
        .sum()
}

/// The names a change brings into its files (identifiers each file didn't use before), and
/// how many lines it changed, for a note when it brings in more than this repository's changes
/// usually do for their size (research note 22: such changes go wrong more often).
#[derive(Default)]
struct NewNames {
    names: BTreeMap<String, String>,
    changed_lines: usize,
}

/// New names per changed line past which a change is noted, when the repository has no
/// calibration: wicket's 75th percentile (791 changes, note 22).
const NEW_NAMES_PER_LINE: f64 = 0.13;

impl NewNames {
    fn add(&mut self, c: &Changed, before: &[u8], after: &[u8]) {
        // Names its version before the change didn't use; changed lines are counted for the
        // whole change, after (`changed_lines`).
        let (before, after) = (
            String::from_utf8_lossy(before),
            String::from_utf8_lossy(after),
        );
        let language = c.now.language;
        let known: BTreeSet<String> = crate::symbols::identifiers(language, &before)
            .into_iter()
            .collect();
        for w in crate::symbols::identifiers(language, &after) {
            if !known.contains(&w) {
                self.names.entry(w).or_insert_with(|| c.shown.clone());
            }
        }
    }

    fn note(&self, p75: Option<f64>, out: &mut Vec<Added>) {
        let bar = p75.unwrap_or(NEW_NAMES_PER_LINE);
        let n = self.names.len();
        if n < 5 || self.changed_lines == 0 || (n as f64 / self.changed_lines as f64) <= bar {
            return;
        }
        let shown: Vec<&str> = self.names.keys().take(5).map(String::as_str).collect();
        let more = if n > 5 { ", …" } else { "" };
        let whose = if p75.is_some() {
            "this repository's"
        } else {
            "a studied Rust project's"
        };
        out.push(Added {
            kind: "new_symbols",
            file: self.names.values().next().cloned().unwrap_or_default(),
            line: None,
            text: format!(
                "brings in {n} names its files didn't use ({}{more}): {:.2} per changed line, past {whose} usual {bar:.2}; changes bringing in many new names go wrong more often (note 22)",
                shown.join(", "),
                n as f64 / self.changed_lines as f64
            ),
            decides: false,
        });
    }
}

/// Partners that change with a changed code file in at least half its changes, left out. The
/// 0.5 stays: no share measured better (note 31), so the text keeps them behind `--all`.
fn missing_partners(
    project: &Project,
    code_ids: &BTreeSet<usize>,
    show: &dyn Fn(&str) -> String,
) -> Vec<(String, String, f64)> {
    let Some(h) = &project.history else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &id in code_ids {
        for (p, share) in crate::plan::partners_of(&h[id]) {
            if share >= 0.5 && !code_ids.contains(&p) && !project.files[p].is_test && seen.insert(p)
            {
                out.push((
                    show(&project.files[p].path),
                    show(&project.files[id].path),
                    share,
                ));
            }
        }
    }
    out
}

/// Account for a changed file fp couldn't measure: unless its path says it is a test, it counts
/// as a changed code file and is labelled, so a clean result isn't read as one fp vouches for.
fn unmeasured_code_file(
    name: &str,
    shown: String,
    tests: &TestRules,
    code_files: &mut usize,
    unvouched: &mut Vec<Unvouched>,
) {
    let Some((language, _)) = crate::lang::Language::of(Path::new(name)) else {
        return;
    };
    if tests.is_test_file(language, Path::new(name)) {
        return;
    }
    *code_files += 1;
    unvouched.push(Unvouched {
        file: shown,
        language: language.family().name(),
        unmeasured: true,
        parse_error: None,
        unstudied: Vec::new(),
    });
}

/// Review the change in `repo` (`project` is its working tree, for thresholds and history).
pub fn review(
    project: &Project,
    repo: &Path,
    against: &Against,
    show: &dyn Fn(&str) -> String,
) -> Result<Review> {
    let answers = ChangeAnswers::gather(repo, against, false)?;
    review_with_answers(project, repo, &answers, show)
}

/// Review the change with the answers git gave once ([`ChangeAnswers`]).
pub fn review_with_answers(
    project: &Project,
    repo: &Path,
    answers: &ChangeAnswers,
    show: &dyn Fn(&str) -> String,
) -> Result<Review> {
    // A branch is reviewed from where it forked, not from the base branch's moving tip.
    let against = &answers.against;
    let config = &project.config;
    let tests = crate::testcode::TestRules::new(&config.tests)?
        .with_typing(&config.typing)?
        .with_clone_tokens(true);
    let unread = &answers.unread;
    // To be named: those the walk's rules don't leave out anyway.
    let visible = crate::walk::Visible::new(repo, &project.exclude, project.left_out.clone())?;
    let mut blobs = crate::blob_batch::BlobReader::new(repo);
    let mut guidance_paths = Vec::new();
    for name in answers.names() {
        let bytes = answers
            .visible_bytes(repo, name, &mut blobs)
            .unwrap_or_default();
        if visible.keep(Path::new(name), Some(bytes)).is_some() {
            guidance_paths.push(name.clone());
        }
    }
    let hidden: BTreeSet<String> = answers
        .names()
        .iter()
        .filter(|n| !guidance_paths.contains(n))
        .cloned()
        .collect();
    let mut leave = unread.clone();
    leave.extend(hidden);
    let unreadable: BTreeSet<String> = unreadable_in(repo, against, &guidance_paths);
    let guidance_lines =
        added_lines_for_guidance(repo, against, &leave, &answers.untracked, answers.initial)?;
    let guidance = project.guidance.fired(&guidance_paths, &guidance_lines);
    let not_measured: Vec<String> = guidance_paths
        .iter()
        .filter(|n| crate::lang::Language::of(Path::new(n)).is_none())
        .map(|n| show(&repo.join(n).to_string_lossy()))
        .collect();
    let complex = complex_threshold(project);
    let mut names = NewNames::default();
    let (mut added, mut files, mut code_ids, mut code_files) =
        (Vec::new(), Vec::new(), BTreeSet::new(), 0);
    // Each code file read, with its language and first syntax error; and those fp couldn't.
    let (mut checked, mut unvouched) = (Vec::new(), Vec::new());
    let code: Vec<SideRef<'_>> = answers
        .code
        .iter()
        .filter_map(|(name, before, after)| {
            let rel = Path::new(name);
            let before = before.as_deref().filter(|b| visible.keeps(rel, b));
            let after = after.as_deref().filter(|b| visible.keeps(rel, b));
            (before.is_some() || after.is_some()).then_some((name.as_str(), before, after))
        })
        .collect();
    // Each chunk's sides are read in parallel (the work of one file doesn't touch another's);
    // the results come back in the files' order and are used before the next chunk is read, so
    // a large change holds only a bounded number of measurements at once.
    const READ_CHUNK: usize = 16;
    for chunk in code.chunks(READ_CHUNK) {
        let read: Vec<Read<'_>> = {
            use rayon::prelude::*;
            let tests = &tests;
            chunk
                .par_iter()
                .map(|(name, before, after)| {
                    let (name, before, after) = (*name, *before, *after);
                    let Some(after) = after else {
                        return Read::Deleted;
                    };
                    let Some((now, spots_now)) = measured(repo, name, after, tests) else {
                        return Read::Unmeasured(name.to_owned());
                    };
                    if now.is_test {
                        return Read::Test(name.to_owned());
                    }
                    let (was, spots_was) = match before.and_then(|b| measured(repo, name, b, tests))
                    {
                        Some((m, s)) => (Some(m), s),
                        None => (None, Vec::new()),
                    };
                    Read::Code {
                        was,
                        spots_was,
                        spots_now,
                        now,
                        before,
                        after,
                        name: name.to_owned(),
                    }
                })
                .collect()
        };
        for r in read {
            let (mut c, before, after) = match r {
                Read::Deleted => continue,
                Read::Unmeasured(name) => {
                    let shown = show(&repo.join(&name).to_string_lossy());
                    files.push(shown.clone());
                    unmeasured_code_file(&name, shown, &tests, &mut code_files, &mut unvouched);
                    continue;
                }
                Read::Test(name) => {
                    files.push(show(&repo.join(&name).to_string_lossy()));
                    continue;
                }
                Read::Code {
                    name,
                    now,
                    was,
                    spots_was,
                    spots_now,
                    before,
                    after,
                } => {
                    let shown = show(&repo.join(&name).to_string_lossy());
                    files.push(shown.clone());
                    code_files += 1;
                    checked.push((shown.clone(), now.language, now.parse_error));
                    code_ids.extend(project.find(&repo.join(&name)));
                    let c = Changed {
                        shown,
                        was,
                        spots_was,
                        spots_now,
                        now,
                    };
                    (c, before, after)
                }
            };
            added_for(&c, complex, &mut added);
            // Tokens pair closures only while finding grown functions.
            c.now.clone_tokens = Vec::new();
            if let Some(was) = &mut c.was {
                was.clone_tokens = Vec::new();
            }
            if let Some(before) = before {
                names.add(&c, before, after);
            }
        }
    }
    // Per changed line of the whole change, every file included, as the research measured it.
    names.changed_lines = changed_lines_for_base(repo, against, &leave, answers.initial);
    names.note(
        crate::calibrate::load(repo).and_then(|c| c.new_names_per_line_p75),
        &mut added,
    );
    // The research decides which additions may call for a refactor (priors.toml, and
    // footprint.toml's `[decide]` says for which purposes).
    let cal = crate::calibrate::load(repo);
    let purposes = &config.decide.purposes;
    for a in &mut added {
        if a.decides && !crate::priors::decides_in(a.kind, purposes, cal.as_ref()) {
            a.decides = false;
        }
    }
    // What the notes cost, where the research is confident about a purpose that doesn't decide.
    let mut cost: Vec<crate::plan::Cost> = Vec::new();
    for a in &added {
        if cost.iter().any(|c| c.kind == a.kind) {
            continue;
        }
        if let Some((purpose, strength)) = crate::priors::advises_in(a.kind, purposes, cal.as_ref())
        {
            cost.push(crate::plan::Cost {
                kind: a.kind,
                purpose,
                mean: strength.mean,
            });
        }
    }
    cost.sort_by(|a, b| b.mean.total_cmp(&a.mean));
    // A clean result fp can't vouch for: a file it couldn't read all of, or one in a language
    // the research behind a deciding check never measured.
    for (file, language, parse_error) in checked {
        let mut unstudied =
            crate::priors::unstudied_in(language, DECIDING_CHECKS, purposes, cal.as_ref());
        // A finding the change added is present, not one whose absence needs vouching for.
        unstudied.retain(|kind| {
            !added
                .iter()
                .any(|a| a.file.as_str() == file.as_str() && a.kind == *kind)
        });
        if parse_error.is_some() || !unstudied.is_empty() {
            unvouched.push(Unvouched {
                file,
                language: language.family().name(),
                unmeasured: false,
                parse_error,
                unstudied,
            });
        }
    }
    let verdict = if added.iter().any(|a| a.decides) {
        "consider_refactoring"
    } else {
        "commit_as_is"
    };
    let expected_turns = crate::priors::expected_turns(added.iter().map(|a| a.kind), cal.as_ref());
    Ok(Review {
        files,
        not_measured,
        code_files,
        verdict,
        added,
        cost,
        expected_turns,
        missing_partners: missing_partners(project, &code_ids, show),
        stale_calibration: if answers.initial {
            None
        } else {
            cal.as_ref().and_then(|c| crate::calibrate::stale(repo, c))
        },
        guidance,
        unvouched,
        change_measures: None,
        unreadable: unreadable.into_iter().collect(),
    })
}

/// What the change did to duplication and dead code, for `fp review --json`. The result is the
/// working tree read again with clone tokens and dead facts (a changed file as `against` has it:
/// the index's for `--staged`); the parent is the same files with each changed file's bytes at
/// the base. Metadata and scripts are read from the working tree, as the base had them where
/// they changed.
///
/// `project` is that tree measured once, with its clone tokens (`Options::clone_tokens`): the
/// review and the change measures read the same files, nothing is measured twice.
pub fn change_measures(
    repo: &Path,
    against: &Against,
    project: &crate::project::Project,
) -> Result<crate::change::Change> {
    let answers = ChangeAnswers::gather(repo, against, true)?;
    change_measures_with_answers(repo, &answers, project, false)
}

/// The error for a base object git's tree says is a blob but whose bytes git cannot give:
/// the same wording as asking `git cat-file blob` for it one by one did.
fn base_missing(repo: &Path, base: &str, name: &str) -> anyhow::Error {
    let spec = format!("{base}:{name}");
    let why = match git(repo, &["cat-file", "blob", &spec]) {
        Err(e) => e,
        Ok(_) => anyhow::anyhow!("git cat-file blob {spec}: object was missing from the batch"),
    };
    why.context(format!("{name} at {base}"))
}

/// `change_measures`, with the answers git gave once ([`ChangeAnswers`]).
pub fn change_measures_with_answers(
    repo: &Path,
    answers: &ChangeAnswers,
    project: &crate::project::Project,
    study: bool,
) -> Result<crate::change::Change> {
    use crate::change::{self, Edit, Setup};
    let against = &answers.against;
    anyhow::ensure!(
        project.clone_tokens,
        "the project was measured without clone tokens (the change measures need them)"
    );
    let rules = crate::testcode::TestRules::new(&project.config.tests)?
        .with_typing(&project.config.typing)?
        .with_clone_tokens(true);
    let visible = crate::walk::Visible::new(repo, &project.exclude, project.left_out.clone())?;
    // The files the change touched that the project did not measure as they are in the result,
    // measured from their bytes at the result.
    let project_paths: std::collections::HashSet<&str> =
        project.files.iter().map(|f| f.path.as_str()).collect();
    let mut fresh: Vec<crate::measure::FileMetrics> = Vec::new();
    let mut touched: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut edits = Vec::new();
    for (name, before, after) in &answers.code {
        let entry = answers
            .entries
            .get(name.as_str())
            .ok_or_else(|| anyhow::anyhow!("{name}: no raw diff entry for a changed code file"))?;
        // The walk skips symlinks: a link is no file here, on either side (its "bytes" would be
        // its target's, or its target path). Nor is a submodule's pointer one, though its path
        // may look like a file's: the working tree has a directory there.
        let link_now = match against {
            Against::Staged => mode_is_link(entry.new_mode),
            Against::WorkingTree(_) => std::fs::symlink_metadata(repo.join(name))
                .is_ok_and(|m| m.file_type().is_symlink() || m.is_dir()),
        };
        let link_was = mode_is_link(entry.old_mode);
        let (before, after) = (
            before.clone().filter(|_| !link_was),
            after.clone().filter(|_| !link_now),
        );
        let gone = link_now
            || match against {
                Against::Staged => entry.status == b'U' || entry.new_mode == 0,
                Against::WorkingTree(_) => !repo.join(name).exists(),
            };
        anyhow::ensure!(
            after.is_some() || gone,
            "{name}: its changed version can't be read"
        );
        if before.is_none() && !link_was && answers.base_lost(name) {
            return Err(base_missing(repo, answers.base(), name));
        }
        let rel = Path::new(name);
        let before = visible.keep(rel, before);
        let after = visible.keep(rel, after);
        let path = crate::walk::tidy(&repo.join(name))
            .to_string_lossy()
            .into_owned();
        // The project measured these very bytes when the file is in the working tree as `after`
        // has it (always, but for a staged change the working tree has changed again).
        let measured = after.is_some()
            && project_paths.contains(path.as_str())
            && match against {
                Against::WorkingTree(_) => true,
                Against::Staged => std::fs::read(repo.join(name)).ok() == after,
            };
        if !measured {
            touched.insert(path.clone());
            if let (Some(bytes), Some((language, grammar))) =
                (&after, crate::lang::Language::of(rel))
            {
                fresh.push(crate::measure::measure_file(
                    Path::new(&path),
                    rel,
                    bytes,
                    &rules.inputs(language, grammar, rel, Path::new(&path), true),
                )?);
            }
        }
        if before.is_some() || after.is_some() {
            edits.push(Edit {
                path,
                role: name.clone(),
                before,
                after,
            });
        }
    }
    // Packaging files and scripts that changed, with their bytes at the base.
    let mut packaging: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    for name in answers.packaging_names() {
        let metadata = matches!(
            name.as_str(),
            "pyproject.toml" | "setup.py" | "setup.cfg" | "package.json"
        );
        let bare = Path::new(&name).extension().is_none();
        if !metadata && !bare {
            continue;
        }
        let before = answers.base_before(&name);
        if before.is_none() && answers.base_lost(&name) {
            return Err(base_missing(repo, answers.base(), &name));
        }
        packaging.push((
            name.clone(),
            if metadata {
                before
            } else {
                visible.keep(Path::new(&name), before)
            },
        ));
    }
    let mut result_pack = crate::dead::sweep::Packaging::read(repo);
    result_pack.scripts = crate::dead::scripts::read(&project.bare);
    let parent_pack = {
        let scratch = ScratchDir::create("fp-review")?;
        change::parent_packaging(
            repo,
            &project.bare,
            &result_pack,
            &packaging,
            scratch.path(),
        )?
    };
    let read = |path: &str| std::fs::read(path).ok();
    let files: Vec<&crate::measure::FileMetrics> = project
        .files
        .iter()
        .filter(|f| !touched.contains(&f.path))
        .chain(&fresh)
        .collect();
    change::measure_refs(
        &files,
        &edits,
        &Setup {
            tests: &rules,
            dead: &project.config.dead,
            result_pack: &result_pack,
            parent_pack: &parent_pack,
            params: crate::clones::Params::default(),
            study,
            read: Some(&read),
        },
    )
}

/// How the review reads as text.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shown<'a> {
    /// For a hook: nothing at all when there is nothing to say.
    pub hint: bool,
    /// List the reference tier in full, not as counts.
    pub all: bool,
    /// The command that reviewed it (`fp review --staged`, say), for the one that lists the
    /// rest.
    pub command: &'a str,
}

/// The review as text for an agent, in two tiers (research note 25): *act on this*, what the
/// change added that decides the verdict or whose cost the research is confident of; and *for
/// reference*, the rest, as counts per file with the command that lists them (`all` lists
/// them here). Then the files whose clean result fp can't vouch for. Advice either way.
pub fn text(r: &Review, how: Shown) -> String {
    text_with_repo(r, how, None)
}

/// Like [`text`], with the repository reviewed (so unstudied text can say when this clone's
/// history is plainly too short to calibrate).
pub fn text_with_repo(r: &Review, how: Shown, repo: Option<&Path>) -> String {
    text_with_unborn(r, how, repo, false)
}

/// Review text, with the branch's missing history distinguished from a short history.
pub fn text_with_unborn(r: &Review, how: Shown, repo: Option<&Path>, unborn: bool) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    // Partners left out are named only with `all`: no share predicted that a left-out partner
    // gets changed soon after, beyond how often the file changes anyway (docs/reference/commands.md, "Partners
    // left out"), so they neither show nor keep a clean change from reading as clean.
    let hidden;
    let r = if how.all || r.missing_partners.is_empty() {
        r
    } else {
        hidden = Review {
            missing_partners: Vec::new(),
            ..r.clone()
        };
        &hidden
    };
    // A hook speaks up for two-file commits only when something else is to be said.
    let wide = if how.hint { 3 } else { 2 };
    let guidance = guidance_text(r, how);
    let notes = !r.added.is_empty()
        || !r.missing_partners.is_empty()
        || r.code_files >= wide
        || !r.unvouched.is_empty()
        || !guidance.is_empty();
    if how.hint && r.verdict == "commit_as_is" && !notes {
        return out;
    }
    let studying = if how.hint {
        Vec::new()
    } else {
        studying_lines(r.change_measures.as_ref(), repo, how.all)
    };
    if r.code_files == 0 && r.unvouched.is_empty() {
        if !how.hint {
            out.push_str("fp review: no code files fp reads changed\n");
            out.push_str(&not_measured_text(r, how.hint));
        }
        out.push_str(&guidance);
        if !studying.is_empty() {
            if how.all {
                out.push_str("for reference\n");
            } else {
                let _ = writeln!(out, "for reference  ({} --all lists them)", how.command);
            }
            append_studying(&mut out, &studying, how.all);
        }
        return out;
    }
    // A clean change has nothing to act on or for reference: one line, not the tiers.
    if !how.hint && is_clean(r) && studying.is_empty() {
        let _ = writeln!(
            out,
            "fp review: COMMIT AS IS  ({} changed)",
            count(r.code_files, "code file")
        );
        return out;
    }
    let verdict = if r.verdict == "consider_refactoring" {
        "CONSIDER REFACTORING FIRST"
    } else {
        "COMMIT AS IS"
    };
    let _ = writeln!(
        out,
        "fp review: {verdict}  ({} changed)",
        count(r.code_files, "code file")
    );
    out.push_str(&not_measured_text(r, how.hint));
    out.push_str(&guidance);
    let act = act_text(r, how.command);
    if !act.is_empty() {
        out.push_str("act on this\n");
        out.push_str(&act);
    }
    let mut reference = if how.all {
        reference_all(r, wide)
    } else {
        reference_counts(r, wide)
    };
    append_studying(&mut reference, &studying, how.all);
    if !reference.is_empty() {
        if how.all {
            out.push_str("for reference\n");
        } else {
            let _ = writeln!(out, "for reference  ({} --all lists them)", how.command);
        }
        out.push_str(&reference);
    }
    let too_few = if !unborn && r.unvouched.iter().any(|u| !u.unstudied.is_empty()) {
        crate::plan::too_few_changes(repo)
    } else {
        None
    };
    unvouched_text(&r.unvouched, &mut out, too_few, unborn);
    // Said once, and only beside other advice: a hint isn't the place to start with it.
    if let Some(why) = &r.stale_calibration
        && !out.is_empty()
    {
        let _ = writeln!(out, "  calibration  {why}");
    }
    out
}

fn append_studying(out: &mut String, studying: &[String], all: bool) {
    use std::fmt::Write;
    let shown = if all {
        studying.len()
    } else {
        studying.len().min(crate::studying::LINES)
    };
    for (i, line) in studying.iter().take(shown).enumerate() {
        let more = if i + 1 == shown && shown < studying.len() {
            format!(" ({} more; rerun with --all)", studying.len() - shown)
        } else {
            String::new()
        };
        let _ = writeln!(out, "  studying  {line}{more}");
    }
}

/// The change measures' reference-only lines. The cut is on the shared run of the
/// shorter function, and a mixed-language pair has no language-specific reading.
fn studying_lines(
    change: Option<&crate::change::Change>,
    repo: Option<&Path>,
    all: bool,
) -> Vec<String> {
    use crate::studying::{self, Kind};
    let Some(change) = change else {
        return Vec::new();
    };
    let display = |p: &str| -> String {
        repo.and_then(|root| Path::new(p).strip_prefix(root).ok())
            .unwrap_or_else(|| Path::new(p))
            .to_string_lossy()
            .into_owned()
    };
    let language = |p: &str| crate::lang::Language::of(Path::new(p)).map(|x| x.0);
    let rate = |kind, a: &str, b: Option<&str>| {
        let l = language(a);
        let same = b.is_none_or(|b| language(b) == l);
        studying::rate_text(if same {
            l.and_then(|l| studying::reading(kind, l, None))
        } else {
            None
        })
    };
    // A rule's other places, as fp plan names them: the first and how many more, or all.
    let places = |p: &crate::change::RepeatPlace, skip_self: bool| -> String {
        let sites: Vec<_> = p
            .others
            .iter()
            .filter(|s| {
                !skip_self
                    || (s.path.as_str(), s.name.as_str(), s.line)
                        != (p.path.as_str(), p.function.as_str(), p.line)
            })
            .collect();
        let shown = if all { sites.len() } else { 1 };
        let mut out: Vec<String> = sites
            .iter()
            .take(shown)
            .map(|p| format!("{}, {}:{}", p.name, display(&p.path), p.line))
            .collect();
        if sites.len() > out.len() {
            out.push(format!("{} more", sites.len() - out.len()));
        }
        out.join(" and ")
    };
    let cut = |run: u32, tokens: u32| tokens > 0 && u64::from(run) * 10 >= u64::from(tokens) * 8;
    let mut out = Vec::new();
    for p in &change.studying_pairs {
        if cut(p.run, p.tokens) {
            out.push(format!(
                "{} at {}:{} repeats older {} at {}:{}; {}",
                p.new.name,
                display(&p.new.path),
                p.new.line,
                p.like.name,
                display(&p.like.path),
                p.like.line,
                rate(Kind::CopyAdded, &p.new.path, Some(&p.like.path))
            ));
        }
    }
    for p in &change.studying_missed {
        if cut(p.run, p.tokens) {
            out.push(format!(
                "{} at {}:{} was not edited in the part shared with {} at {}:{}; {}",
                p.copy.function,
                display(&p.copy.path),
                p.copy.line,
                p.edited.function,
                display(&p.edited.path),
                p.edited.line,
                rate(Kind::CopyLeftOut, &p.copy.path, Some(&p.edited.path))
            ));
        }
    }
    for p in &change.studying_rules_added {
        out.push(format!(
            "{} at {}:{} adds a repeated rule, like one in {}; {}",
            p.function,
            display(&p.path),
            p.line,
            places(p, true),
            rate(Kind::RuleAdded, &p.path, None)
        ));
    }
    for p in &change.studying_rules_missed {
        out.push(format!(
            "{} at {}:{} has a repeated rule left unchanged, edited in {}; {}",
            p.function,
            display(&p.path),
            p.line,
            places(p, false),
            rate(Kind::RuleLeftOut, &p.path, None)
        ));
    }
    for p in &change.studying_orphaned {
        if p.confidence != Some(crate::dead::Confidence::Low) {
            out.push(format!(
                "{} at {}:{} looks unused after the change; {}",
                p.name,
                display(&p.path),
                p.line,
                rate(Kind::Orphaned, &p.path, None)
            ));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Nothing to act on or for reference: no added finding or note, cost, missing partner,
/// unvouched file, guidance, unmeasured path or stale calibration.
fn is_clean(r: &Review) -> bool {
    r.verdict == "commit_as_is"
        && r.added.is_empty()
        && r.cost.is_empty()
        && r.expected_turns.is_none()
        && r.missing_partners.is_empty()
        && r.unvouched.is_empty()
        && r.guidance.is_empty()
        && r.not_measured.is_empty()
        && r.stale_calibration.is_none()
}

/// The files fp doesn't measure, named once on one line instead of failing or vanishing.
fn not_measured_text(r: &Review, hint: bool) -> String {
    if hint || r.not_measured.is_empty() {
        return String::new();
    }
    format!(
        "not measured  {}  (fp reads Python, TypeScript, Rust or Go code, not ignored)\n",
        r.not_measured.join(", ")
    )
}

/// The guidance section for this review: titles only in a hook hint (change-triggered blocks
/// only), otherwise every fired block in full.
fn guidance_text(r: &Review, how: Shown) -> String {
    if how.hint {
        crate::guidance::hint_text(&r.guidance, how.command)
    } else {
        crate::guidance::text(&r.guidance)
    }
}

/// The tier to act on: what the change added that decides the verdict, and what the research
/// is confident its findings cost.
fn act_text(r: &Review, command: &str) -> String {
    use std::fmt::Write;
    let mut act = String::new();
    let decided: Vec<&Added> = r.added.iter().filter(|a| a.decides).collect();
    for a in decided.iter().take(8) {
        let at = a.line.map(|l| format!(":{l}")).unwrap_or_default();
        let _ = writeln!(act, "  {}{at}  {}", a.file, a.text);
    }
    if decided.len() > 8 {
        let _ = writeln!(
            act,
            "  and {} more ({command} --json lists them)",
            decided.len() - 8,
        );
    }
    for purpose in crate::overview::PURPOSES {
        let these: Vec<String> = r
            .cost
            .iter()
            .filter(|c| c.purpose == *purpose)
            .map(|c| format!("{} {:+.2}", c.kind, c.mean))
            .collect();
        if let Some(what) = crate::plan::cost_text(*purpose)
            && !these.is_empty()
        {
            let _ = writeln!(act, "  cost     {what} ({}, research)", these.join(", "));
        }
    }
    act
}

/// The change-level expected-turns line, for reference.
fn turns_text(r: &Review, out: &mut String) {
    use std::fmt::Write;
    if let Some(t) = &r.expected_turns {
        let _ = writeln!(out, "  turns    {}", t.text());
    }
}

/// The reference tier in full: every note, the partners left out, the files spanned.
fn reference_all(r: &Review, wide: usize) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    turns_text(r, &mut out);
    for a in r.added.iter().filter(|a| !a.decides) {
        let at = a.line.map(|l| format!(":{l}")).unwrap_or_default();
        let _ = writeln!(out, "  note     {}{at}  {}", a.file, a.text);
    }
    for (p, of, share) in &r.missing_partners {
        let _ = writeln!(
            out,
            "  partner  {p} changed in {:.0}% of {of}'s changes, and isn't in this one",
            share * 100.0
        );
    }
    if r.code_files >= wide {
        let _ = writeln!(
            out,
            "  change   {}: agents fail and are fixed later more as a change spans more code files; check each is needed",
            count(r.code_files, "code file")
        );
    }
    out
}

/// The reference tier as counts: notes per file, by kind, then the change's partners left out
/// and the files it spans in one line.
fn reference_counts(r: &Review, wide: usize) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    turns_text(r, &mut out);
    let mut by_file: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for a in r.added.iter().filter(|a| !a.decides) {
        by_file.entry(a.file.as_str()).or_default().push(a.kind);
    }
    for (file, kinds) in by_file {
        let mut seen = BTreeSet::new();
        let unique: Vec<&str> = kinds.iter().copied().filter(|k| seen.insert(*k)).collect();
        let _ = writeln!(
            out,
            "  {file}  {}: {}",
            count(kinds.len(), "note"),
            unique.join(", ")
        );
    }
    let mut change = Vec::new();
    if r.code_files >= wide {
        change.push(count(r.code_files, "code file"));
    }
    match r.missing_partners.len() {
        0 => {}
        1 => change.push("1 usual partner isn't in it".into()),
        n => change.push(format!("{n} usual partners aren't in it")),
    }
    if !change.is_empty() {
        let _ = writeln!(out, "  change   {}", change.join("; "));
    }
    out
}

/// The files whose clean result fp can't vouch for: those it couldn't read all of, one line
/// each, then those in a language the research never measured, one line per language.
fn unvouched_text(unvouched: &[Unvouched], out: &mut String, too_few: Option<usize>, unborn: bool) {
    use std::fmt::Write;
    if unvouched.is_empty() {
        return;
    }
    out.push_str("not vouched for\n");
    for u in unvouched {
        if u.unmeasured {
            let _ = writeln!(
                out,
                "  {}  fp couldn't measure it: nothing found there means nothing",
                u.file
            );
        } else if let Some(line) = u.parse_error {
            let _ = writeln!(
                out,
                "  {}  fp's parser couldn't make sense of the code at line {line}: fp's checks may miss what the change adds past it",
                u.file
            );
        }
    }
    let mut by: BTreeMap<(&str, &[&str]), Vec<&str>> = BTreeMap::new();
    for u in unvouched.iter().filter(|u| !u.unstudied.is_empty()) {
        by.entry((u.language, u.unstudied.as_slice()))
            .or_default()
            .push(u.file.as_str());
    }
    for ((language, kinds), files) in by {
        let shown: Vec<&str> = files.iter().take(3).copied().collect();
        let more = if files.len() > 3 { ", …" } else { "" };
        let _ = writeln!(
            out,
            "  {}{more}  {}",
            shown.join(", "),
            crate::plan::unstudied_text(language, kinds, too_few, unborn)
        );
    }
}

fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blob_batch::answers;
    use crate::test_support::Scratch;

    #[test]
    fn change_reference_rates_and_copy_cut_are_specific() {
        use crate::change::{Change, MissedCopy, PairAdded, Place, RepeatPlace, Site};
        let site = |name: &str| Site {
            path: "src/a.rs".into(),
            name: name.into(),
            line: 1,
        };
        let place = |name: &str| Place {
            path: "src/a.rs".into(),
            function: name.into(),
            line: 1,
        };
        let mut c = Change::default();
        c.studying_pairs.push(PairAdded {
            new: site("new"),
            like: site("old"),
            similarity: 1.0,
            run: 80,
            tokens: 100,
        });
        c.studying_pairs.push(PairAdded {
            new: site("weak"),
            like: site("old"),
            similarity: 1.0,
            run: 79,
            tokens: 100,
        });
        c.studying_missed.push(MissedCopy {
            edited: place("edited"),
            copy: place("missed"),
            run: 80,
            tokens: 100,
        });
        c.studying_rules_added.push(RepeatPlace {
            path: "src/a.rs".into(),
            function: "rule".into(),
            line: 2,
            end_line: 2,
            pattern: "x".into(),
            others: vec![site("there")].into(),
        });
        for language in ["rs", "js"] {
            let mut left = c.clone();
            for m in &mut left.studying_missed {
                m.copy.path = format!("src/a.{language}");
                m.edited.path = format!("src/a.{language}");
            }
            let lines = studying_lines(Some(&left), None, false);
            assert!(
                lines
                    .iter()
                    .any(|s| s.contains("missed") && s.ends_with("; not checked yet")),
                "{lines:?}"
            );
        }
        let lines = studying_lines(Some(&c), None, false);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(
            lines
                .iter()
                .any(|s| s.contains("not checked yet") && s.contains("new"))
        );
        assert!(
            lines
                .iter()
                .any(|s| s.contains("not checked yet") && s.contains("missed"))
        );
        assert!(
            lines
                .iter()
                .any(|s| s.contains("rule") && s.contains("not checked yet"))
        );
        assert!(!lines.iter().any(|s| s.contains("weak")));
    }

    #[test]
    fn studied_changes_are_reference_only_capped_and_silent_in_hints() {
        let mut change = crate::change::Change::default();
        for line in 1..=5 {
            change
                .studying_rules_added
                .push(crate::change::RepeatPlace {
                    path: "a.py".into(),
                    function: "f".into(),
                    line,
                    end_line: line,
                    pattern: "x".into(),
                    others: Default::default(),
                });
        }
        let r = Review {
            files: vec!["a.py".into()],
            not_measured: vec![],
            code_files: 1,
            verdict: "commit_as_is",
            added: vec![],
            cost: vec![],
            expected_turns: None,
            missing_partners: vec![],
            stale_calibration: None,
            guidance: vec![],
            unvouched: vec![],
            change_measures: Some(change),
            unreadable: vec![],
        };
        let how = Shown {
            command: "fp review",
            ..Shown::default()
        };
        let normal = text(&r, how);
        assert!(normal.contains("COMMIT AS IS"));
        assert!(normal.contains("for reference"));
        assert!(!normal.contains("act on this"));
        assert_eq!(normal.matches("  studying  ").count(), 3, "{normal}");
        assert!(normal.contains("2 more; rerun with --all"));
        let all = text(&r, Shown { all: true, ..how });
        assert_eq!(all.matches("  studying  ").count(), 5, "{all}");
        assert!(text(&r, Shown { hint: true, ..how }).is_empty());
        let clean = Review {
            change_measures: None,
            ..r
        };
        assert_eq!(
            text(&clean, how),
            "fp review: COMMIT AS IS  (1 code file changed)\n"
        );
    }

    /// A repository of its own with `big` (3 MB), `small`, and `dir/` in its one commit.
    fn blob_repo(name: &str) -> Scratch {
        let root = Scratch::new(
            std::env::temp_dir().join(format!("fp-blobs-{}-{name}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&*root);
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("big"), vec![b'x'; 3 << 20]).unwrap();
        std::fs::write(root.join("small"), "one\n").unwrap();
        std::fs::write(root.join("dir/f"), "two\n").unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "c",
            ],
        ] {
            git(&root, args).unwrap();
        }
        root
    }

    /// `repo` gets a submodule's commit among its objects, and the index a pointer to it at `name`.
    fn pointer_at(repo: &Path, name: &str) {
        let sub = Scratch::new(repo.with_file_name(format!(
            "{}-sub",
            repo.file_name().unwrap().to_string_lossy()
        )));
        let _ = std::fs::remove_dir_all(&*sub);
        std::fs::create_dir_all(&*sub).unwrap();
        let run = |dir: &Path, args: &[&str]| {
            let o = Command::new("git")
                .current_dir(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
            String::from_utf8(o.stdout).unwrap().trim().to_owned()
        };
        run(&sub, &["init", "-q"]);
        std::fs::write(sub.join("x"), "1\n").unwrap();
        run(&sub, &["add", "."]);
        run(&sub, &["commit", "-q", "-m", "s"]);
        let sha = run(&sub, &["rev-parse", "HEAD"]);
        run(repo, &["fetch", "-q", sub.to_str().unwrap()]);
        let info = format!("160000,{sha},{name}");
        run(repo, &["update-index", "--add", "--cacheinfo", &info]);
    }

    fn specs(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn a_big_object_is_read_whole_and_a_short_answer_is_a_failed_batch() {
        let repo = blob_repo("big");
        let s = specs(&["HEAD:big", "HEAD:small", "HEAD:nothing"]);
        let got = blobs(&repo, &s);
        assert_eq!(got[0].as_deref(), Some(&vec![b'x'; 3 << 20][..]));
        assert_eq!(got[1].as_deref(), Some(&b"one\n"[..]));
        assert_eq!(got[2], None, "git has no such blob");
        let one = |text: &[u8]| answers(&specs(&["a"]), &mut std::io::Cursor::new(text));
        assert_eq!(one(b"h blob 3\nabc\n"), Some(vec![Some(b"abc".to_vec())]));
        assert_eq!(one(b"a missing\n"), Some(vec![None]));
        // Fewer bytes than announced, no bytes, a missing newline, a head that isn't one.
        assert_eq!(one(b"h blob 10\nabc"), None);
        assert_eq!(one(b"h blob 3\nabc"), None);
        assert_eq!(one(b""), None);
        assert_eq!(one(b"junk\n"), None);
        // An announced size is only a claim: this one is far past what memory could hold, and
        // the answer is a failed batch, not an allocation.
        assert_eq!(one(b"h blob 1099511627776\nabc\n"), None);
        assert_eq!(
            one(format!("h blob {}\nabc", usize::MAX >> 1).as_bytes()),
            None
        );
    }

    #[test]
    fn a_failed_batch_is_answered_one_by_one_as_git_cat_file_blob_says() {
        let repo = blob_repo("failed");
        let s = specs(&["HEAD:small", "HEAD:nothing", "HEAD:dir/f"]);
        let shown: Vec<_> = s
            .iter()
            .map(|s| git(&repo, &["cat-file", "blob", s]).ok())
            .collect();
        assert_eq!(shown[0].as_deref(), Some(&b"one\n"[..]));
        let got = blobs_by(&repo, &s, |_, _| None);
        assert_eq!(got, shown);
        // And a name with a line break never goes to a batch at all.
        let broken = specs(&["HEAD:a\nb"]);
        let got = blobs_by(&repo, &broken, |_, _| panic!("asked the batch"));
        assert_eq!(got, vec![None]);
    }

    #[test]
    fn a_pointer_or_a_directory_that_became_a_file_has_no_version_before() {
        let repo = blob_repo("became");
        pointer_at(&repo, "lib.py");
        std::fs::create_dir_all(repo.join("bar.py")).unwrap();
        std::fs::write(repo.join("bar.py/in.py"), "x = 1\n").unwrap();
        let run = |args: &[&str]| {
            let o = Command::new("git")
                .current_dir(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
        };
        run(&["add", "bar.py"]);
        run(&["commit", "-q", "-m", "a pointer and a directory"]);
        // Each becomes a file, staged.
        run(&["rm", "-q", "--cached", "lib.py"]);
        run(&["rm", "-q", "-r", "--cached", "bar.py"]);
        std::fs::remove_dir_all(repo.join("bar.py")).unwrap();
        let _ = std::fs::remove_dir_all(repo.join("lib.py"));
        for name in ["lib.py", "bar.py"] {
            std::fs::write(repo.join(name), "y = 2\n").unwrap();
        }
        run(&["add", "lib.py", "bar.py"]);
        let mut got = ChangeAnswers::gather(&repo, &Against::Staged, false)
            .unwrap()
            .code;
        got.retain(|c| c.0 == "lib.py" || c.0 == "bar.py");
        let new = Some(b"y = 2\n".to_vec());
        assert_eq!(
            got,
            vec![
                ("bar.py".to_owned(), None, new.clone()),
                ("lib.py".to_owned(), None, new),
            ]
        );
    }

    #[test]
    fn an_object_that_is_no_blob_is_no_file_by_the_batch_and_one_by_one_alike() {
        let repo = blob_repo("tree");
        // A directory (a tree), and a submodule's pointer whose commit is among the objects
        // (`git show` would print it).
        pointer_at(&repo, "ptr.py");
        let s = specs(&[
            "HEAD:dir",
            "HEAD:small",
            ":ptr.py",
            "HEAD:nothing",
            "HEAD:big",
        ]);
        let shown = git(&repo, &["show", ":ptr.py"]).unwrap();
        assert!(
            shown.starts_with(b"commit "),
            "git show prints it: {shown:?}"
        );
        let one_by_one = blobs_by(&repo, &s, |_, _| None);
        let got = blobs(&repo, &s);
        assert_eq!(got[1].as_deref(), Some(&b"one\n"[..]));
        assert_eq!(got[4].as_deref(), Some(&vec![b'x'; 3 << 20][..]));
        for i in [0, 2, 3] {
            assert_eq!(got[i], None, "{}", s[i]);
        }
        assert_eq!(got, one_by_one, "the batch and one by one agree");
    }

    fn rust(code: &str) -> FileMetrics {
        let path = Path::new("a.rs");
        let (language, grammar) = crate::lang::Language::of(path).unwrap();
        let tests = crate::testcode::TestRules::default();
        let inputs = tests.inputs(language, grammar, path, path, true);
        crate::measure::measure_file(path, path, code.as_bytes(), &inputs).unwrap()
    }

    #[test]
    fn a_review_side_keeps_its_spots_from_the_same_parse_and_drops_what_it_does_not_read() {
        let code = b"import os\n\ndef f(path):\n    try:\n        os.remove(path)\n    except OSError:\n        pass\n";
        let tests = TestRules::default().with_clone_tokens(true);
        let (m, spots) = measured(Path::new("."), "a.py", code, &tests).unwrap();
        let want = crate::plan::spots_in(Path::new("a.py"), code).unwrap();
        assert_eq!(spots, want);
        assert!(
            spots.iter().any(|s| s.kind == "swallowed_errors"),
            "{spots:?}"
        );
        assert!(m.facts.declared.is_empty() && m.facts.imports.is_empty());
        assert!(m.dead_facts.is_none() && m.types.is_empty());
    }

    /// A closure with `n` branches (plus one). Literals are blanked in the tokens, so closures of
    /// one shape are alike whatever `tag` is; a `tag` starting with `L` is the other shape.
    fn closure(tag: &str, n: usize) -> String {
        let one = |k: usize| {
            if tag.starts_with('L') {
                format!("for i in 0..{k} {{ t += i * x; }}\\n")
            } else {
                format!("if x == {k} {{ return {k}{tag}; }}\\n")
            }
        };
        let ifs: String = (0..n).map(one).collect();
        format!("let _{tag} = |x: u32| -> u32 {{ let mut t = 0; {ifs} t }};\\n")
    }

    fn findings(was: &[(&str, usize)], now: &[(&str, usize)]) -> Vec<String> {
        findings_within(was, now, super::MAX_CLOSURE_WORK)
    }

    fn findings_within(
        was: &[(&str, usize)],
        now: &[(&str, usize)],
        max_work: usize,
    ) -> Vec<String> {
        let host = |cs: &[(&str, usize)]| {
            let body: String = cs.iter().map(|(t, n)| closure(t, *n)).collect();
            format!("fn host() {{\n{body}}}\n")
        };
        let c = Changed {
            shown: "a.rs".into(),
            now: rust(&host(now)),
            was: Some(rust(&host(was))),
            spots_now: Vec::new(),
            spots_was: Vec::new(),
        };
        let mut out = Vec::new();
        grown_within(&c, 10, max_work, &mut out);
        out.into_iter().map(|a| a.text).collect()
    }

    #[test]
    fn a_closure_is_not_compared_with_another_closure_of_the_same_name() {
        // `a` is removed; `b` and `c` are not touched. Paired by name alone, `b` and `c` were
        // compared with whichever closure came last.
        let (a, b, c) = (("a", 1), ("b", 23), ("c", 24));
        assert_eq!(findings(&[a, b, c], &[b, c]), Vec::<String>::new());
        assert_eq!(findings(&[b, c], &[a, b, c]), Vec::<String>::new());
        assert_eq!(findings(&[c, b], &[b, c]), Vec::<String>::new());
        // The old last closure is small: by name alone every closure was compared with it.
        assert_eq!(findings(&[b, c, a], &[b, c]), Vec::<String>::new());
    }

    #[test]
    fn an_untouched_dense_short_closure_is_not_new() {
        // Eleven branches in under 50 tokens: no tokens to pair by, and past the line of 10.
        let dense = "let _d = |a: bool, b: bool| a && b && a && b && a && b && a && b && a && b && a && b;\n";
        let host = |cs: String| rust(&format!("fn host() {{\n{cs}}}\n"));
        let c = Changed {
            shown: "a.rs".into(),
            now: host(format!("{dense}{}", closure("b", 30))),
            was: Some(host(format!("{}{dense}", closure("a", 1)))),
            spots_now: Vec::new(),
            spots_was: Vec::new(),
        };
        assert!(
            c.now
                .functions
                .iter()
                .any(|g| g.cyclomatic >= 10 && g.sloc <= 2)
        );
        let mut out = Vec::new();
        grown_functions(&c, 10, &mut out);
        let t: Vec<_> = out.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(t.len(), 1, "{t:?}");
        assert!(t[0].contains("has 31 branches"), "{t:?}");
    }

    /// `n` closures of one name, each of `branches` branches.
    fn many(n: usize, branches: usize) -> Vec<(String, usize)> {
        (0..n).map(|k| (format!("m{k}"), branches)).collect()
    }

    /// The findings with a small limit on the work: 100,000 word steps, which 10 x 10 closures of
    /// 12 branches use a third of, and 40 x 40 six times over.
    fn findings_of(was: &[(String, usize)], now: &[(String, usize)]) -> Vec<String> {
        let w: Vec<(&str, usize)> = was.iter().map(|(t, n)| (t.as_str(), *n)).collect();
        let c: Vec<(&str, usize)> = now.iter().map(|(t, n)| (t.as_str(), *n)).collect();
        findings_within(&w, &c, 100_000)
    }

    #[test]
    fn many_edited_closures_of_one_name_pair_within_the_limit_and_read_new_beyond_it() {
        // 10 x 10: paired, each grew by one branch, and nothing is said.
        let r = findings_of(&many(10, 12), &many(10, 13));
        assert!(
            r.is_empty(),
            "{} findings, the first {:?}",
            r.len(),
            r.first()
        );
        // 40 x 40 is past the limit: none is compared, each reads as new, never as grown.
        let r = findings_of(&many(40, 12), &many(40, 13));
        assert_eq!(r.len(), 40);
        assert!(
            r.iter().all(|t| t.starts_with("new function")),
            "{:?}",
            r.first()
        );
        // Past the limit the untouched ones still pair (they are identical): only the edited ones
        // read new. Five untouched closures of 30 branches stand among 40 edited ones.
        let (mut was, mut now) = (many(40, 12), many(40, 13));
        for k in 0..5 {
            was.push((format!("u{k}"), 30));
            now.push((format!("u{k}"), 30));
        }
        let r = findings_of(&was, &now);
        assert_eq!(
            r.len(),
            40,
            "{:?}",
            r.iter().find(|t| t.contains("31 branches"))
        );
        assert!(r.iter().all(|t| t.contains("has 14 branches")));
        // The same closures unedited pair by their tokens, however many.
        assert!(findings_of(&many(40, 12), &many(40, 12)).is_empty());
    }

    #[test]
    fn a_closure_of_another_shape_is_not_paired_below_the_bar() {
        // A rewritten closure shares under half of its tokens with the old one: new, not grown.
        // (With the bar at 0 it would pair and read "grew from 13 to 26".)
        let r = findings(&[("s", 30), ("a", 12)], &[("s", 30), ("La", 25)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].starts_with("new function"), "{r:?}");
    }

    #[test]
    fn one_old_closure_is_paired_with_one_new_closure_only() {
        // Two new closures are alike to the one old one; only one is its new version, the other
        // is new. (Paired with both, the second would say nothing.)
        let r = findings(
            &[("p", 15), ("La", 30)],
            &[("q", 16), ("r", 17), ("La", 30)],
        );
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].starts_with("new function"), "{r:?}");
    }

    #[test]
    fn alike_new_closures_take_the_old_one_in_file_order() {
        // Two new closures with the same tokens, one old one close to both: the first is its
        // new version.
        let host = |cs: &[(&str, usize)]| {
            let body: String = cs.iter().map(|(t, n)| closure(t, *n)).collect();
            rust(&format!("fn host() {{\n{body}}}\n"))
        };
        let c = Changed {
            shown: "a.rs".into(),
            now: host(&[("b", 31), ("c", 31)]),
            was: Some(host(&[("a", 30), ("La", 15)])),
            spots_now: Vec::new(),
            spots_was: Vec::new(),
        };
        let before = branches_before(&c, 10, MAX_CLOSURE_WORK);
        let first = c
            .now
            .functions
            .iter()
            .position(|g| g.name == "host.<anonymous>")
            .unwrap();
        assert_eq!(before[first], Some(31), "{before:?}");
        assert_eq!(before[first + 1], None, "{before:?}");
    }

    #[test]
    fn alike_closures_pair_in_file_order() {
        // Literals are blanked in tokens and the sizes here are equal: the first old one goes
        // with the first new one, so removing one before two alike closures changes nothing.
        let (a, b, c) = (("a", 12), ("b", 12), ("c", 12));
        assert_eq!(findings(&[a, b, c], &[b, c]), Vec::<String>::new());
    }

    #[test]
    fn a_closure_without_an_old_version_is_new_not_grown() {
        let r = findings(&[("a", 12)], &[("a", 12), ("b", 30)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(
            r[0].starts_with("new function host.<anonymous> has 31 branches"),
            "{r:?}"
        );
    }

    #[test]
    fn a_closure_left_over_is_new_not_grown_from_a_small_one() {
        // A small closure is removed and an unrelated big one added: the only two left are not
        // each other's old version.
        let r = findings(&[("s", 30), ("a", 1)], &[("s", 30), ("b", 23)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(
            r[0].starts_with("new function host.<anonymous> has 24 branches"),
            "{r:?}"
        );
    }

    #[test]
    fn a_closure_that_grew_is_not_lost_to_a_removed_bigger_one() {
        // A (other shape, 26 branches) is removed and B grows from 20 to 28: B is not A's
        // successor, and its growth is said.
        let r = findings(&[("La", 26), ("b", 20)], &[("b", 28)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].contains("grew from 21 to 29 branches"), "{r:?}");
    }

    #[test]
    fn a_closure_that_grew_is_reported_also_when_another_was_removed() {
        let r = findings(&[("a", 1), ("b", 3), ("c", 24)], &[("b", 3), ("c", 26)]);
        assert_eq!(r.len(), 0, "2 is not 5 more: {r:?}");
        let r = findings(&[("a", 1), ("b", 20), ("c", 30)], &[("b", 20), ("c", 40)]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].contains("grew from 31 to 41 branches"), "{r:?}");
    }

    #[test]
    fn an_unmeasured_file_is_labelled_unless_it_is_a_test_and_still_counts_as_changed() {
        let tests = TestRules::default();
        let mut code_files = 0;
        let mut unvouched = Vec::new();
        // A test file fp couldn't measure is passed over, not labelled.
        unmeasured_code_file(
            "tests/test_a.py",
            "tests/test_a.py".into(),
            &tests,
            &mut code_files,
            &mut unvouched,
        );
        assert_eq!(code_files, 0);
        assert!(unvouched.is_empty());
        // A code file fp couldn't measure counts as changed and is labelled, so the header
        // doesn't read "0 code files changed".
        unmeasured_code_file(
            "src/a.py",
            "src/a.py".into(),
            &tests,
            &mut code_files,
            &mut unvouched,
        );
        assert_eq!(code_files, 1);
        assert_eq!(unvouched.len(), 1);
        assert!(unvouched[0].unmeasured);
        assert_eq!(unvouched[0].language, "python");
        let r = Review {
            files: vec!["src/a.py".into()],
            not_measured: Vec::new(),
            code_files,
            verdict: "commit_as_is",
            added: Vec::new(),
            cost: Vec::new(),
            expected_turns: None,
            missing_partners: Vec::new(),
            stale_calibration: None,
            guidance: Vec::new(),
            unvouched,
            change_measures: None,
            unreadable: Vec::new(),
        };
        let said = text(&r, Shown::default());
        assert!(
            said.contains("fp review: COMMIT AS IS  (1 code file changed)\n"),
            "{said}"
        );
        assert!(
            said.contains(
                "not vouched for\n  src/a.py  fp couldn't measure it: nothing found there means nothing\n"
            ),
            "{said}"
        );
        assert!(!said.contains("0 code files changed"), "{said}");
        assert!(
            !text(
                &r,
                Shown {
                    hint: true,
                    ..Shown::default()
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn partners_left_out_are_named_only_with_all_and_never_spoil_a_clean_change() {
        let r = Review {
            files: vec!["src/a.py".into()],
            not_measured: Vec::new(),
            code_files: 1,
            verdict: "commit_as_is",
            added: Vec::new(),
            cost: Vec::new(),
            expected_turns: None,
            missing_partners: vec![("src/b.py".into(), "src/a.py".into(), 0.8)],
            stale_calibration: None,
            guidance: Vec::new(),
            unvouched: Vec::new(),
            change_measures: None,
            unreadable: Vec::new(),
        };
        let said = text(&r, Shown::default());
        assert_eq!(said, "fp review: COMMIT AS IS  (1 code file changed)\n");
        let hint = text(
            &r,
            Shown {
                hint: true,
                ..Shown::default()
            },
        );
        assert!(hint.is_empty(), "{hint}");
        let all = text(
            &r,
            Shown {
                all: true,
                ..Shown::default()
            },
        );
        assert!(
            all.contains("src/b.py changed in 80% of src/a.py's changes, and isn't in this one"),
            "{all}"
        );
    }

    #[test]
    fn diff_settings_do_not_hide_the_added_lines() {
        let repo = crate::diff_text::scratch::Repo::new("review");
        repo.unusual_settings();
        let against = Against::WorkingTree("HEAD~".into());
        let untracked = crate::gitpath::nul_paths(
            &git(
                repo.path(),
                &["ls-files", "-z", "--others", "--exclude-standard"],
            )
            .unwrap(),
        )
        .into_iter()
        .filter(|n| !n.is_empty())
        .collect::<Vec<_>>();
        let got =
            added_lines_for_guidance(repo.path(), &against, &BTreeSet::new(), &untracked, false)
                .unwrap();
        assert_eq!(got, ["++ new plus", "# note", "x8 = 80", "m = 3"]);
    }

    /// git takes a file in a directory that is shut for one that is gone: none of its lines count
    /// as removed, and its name stands for the directory.
    #[cfg(unix)]
    #[test]
    fn lines_of_a_file_that_cant_be_read_are_no_lines_removed() {
        use std::os::unix::fs::PermissionsExt;
        let repo = crate::diff_text::scratch::Repo::empty("unreadable");
        let locked = repo.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        let shut = |mode| {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        std::fs::write(repo.path().join("a.py"), "x = 1\n").unwrap();
        std::fs::write(locked.join("b.py"), "y = 1\n".repeat(50)).unwrap();
        repo.git(&["add", "."]);
        repo.git(&["commit", "-q", "-m", "one"]);
        std::fs::write(repo.path().join("a.py"), "x = 2\n").unwrap();
        shut(0);
        let refused = std::fs::read_dir(&locked).is_err();
        let against = Against::WorkingTree("HEAD".into());
        let names = ["a.py".to_owned(), "locked/b.py".to_owned()];
        let unread = unreadable_in(repo.path(), &against, &names);
        let lines = changed_lines_for_base(repo.path(), &against, &unread, false);
        let staged = unreadable_in(repo.path(), &Against::Staged, &names);
        shut(0o755);
        assert!(
            refused,
            "these tests need a user that chmod shuts out (not root)"
        );
        assert_eq!(unread.into_iter().collect::<Vec<_>>(), ["locked"]);
        assert_eq!(lines, 2);
        assert!(staged.is_empty(), "the index is read from git's objects");
    }
    /// A repository with `a.py`, a glob-named file, a directory and a submodule pointer
    /// (whose commit is among the parent's objects, so `git show HEAD:sm` prints it), used to
    /// check the questions the old `exists`, `blob_at` and `blobs` tests asked.
    fn base_shape_repo(name: &str) -> (Scratch, PathBuf) {
        let root = Scratch::new(
            std::env::temp_dir().join(format!("fp-base-shape-{}-{name}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&*root);
        let (sub, par) = (root.join("sub"), root.join("par"));
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(par.join("dir")).unwrap();
        let run = |dir: &Path, args: &[&str]| {
            let o = Command::new("git")
                .current_dir(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "protocol.file.allow=always",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            String::from_utf8_lossy(&o.stdout).trim().to_owned()
        };
        run(&sub, &["init", "-q"]);
        std::fs::write(sub.join("x"), "1\n").unwrap();
        run(&sub, &["add", "."]);
        run(&sub, &["commit", "-q", "-m", "s"]);
        run(&par, &["init", "-q"]);
        std::fs::write(par.join("a.py"), "x = 1\n").unwrap();
        std::fs::write(par.join("star*.py"), "y = 2\n").unwrap();
        std::fs::write(par.join("dir/in.py"), "z = 3\n").unwrap();
        run(&par, &["add", "."]);
        let sub_arg = sub.to_string_lossy().into_owned();
        for pointer in ["sm", "lib*.py"] {
            run(&par, &["submodule", "add", "-q", &sub_arg, pointer]);
        }
        run(&par, &["commit", "-q", "-m", "m"]);
        run(&par, &["fetch", "-q", &sub_arg]);
        (root, par)
    }

    #[test]
    fn base_modes_and_blobs_answer_globs_directories_lost_blobs_and_line_breaks() {
        let (_scratch, par) = base_shape_repo("modes");
        let mode = |name: &str| base_mode(&par, "HEAD", name).unwrap();
        assert_eq!(mode("a.py"), Some(0o100644));
        assert_eq!(mode("star*.py"), Some(0o100644));
        assert_eq!(mode("dir"), Some(0o040000));
        assert_eq!(mode("sm"), Some(0o160000));
        assert_eq!(mode("lib*.py"), Some(0o160000));
        for none in ["b.py", "b*.py", "b?.py", "b[1].py"] {
            assert_eq!(mode(none), None, "{none}");
        }
        assert!(base_mode(&par.join("nowhere"), "HEAD", "a.py").is_err());
        // A pointer's commit is among the parent's objects: `git show` prints it, but it is
        // no blob, as a directory isn't.
        let shown = git(&par, &["show", "HEAD:sm"]).unwrap();
        assert!(shown.starts_with(b"commit "), "{shown:?}");
        let wanted = specs(&[
            "HEAD:a.py",
            "HEAD:star*.py",
            "HEAD:dir",
            "HEAD:sm",
            "HEAD:lib*.py",
            "HEAD:b*.py",
            "HEAD:b?.py",
            "HEAD:b[1].py",
        ]);
        let got = blobs(&par, &wanted);
        assert_eq!(got[0].as_deref(), Some(&b"x = 1\n"[..]));
        assert_eq!(got[1].as_deref(), Some(&b"y = 2\n"[..]));
        for (i, none) in [2, 3, 4, 5, 6, 7].into_iter().enumerate() {
            assert_eq!(got[none], None, "{}", wanted[i + 2]);
        }
        // Answered one by one (a name with a line break goes to `git cat-file blob` so): a
        // path with a glob character that isn't there is none, and one that is there is read.
        let one = blobs(&par, &specs(&["HEAD:no*\nx", "HEAD:a.py"]));
        assert_eq!(one, vec![None, Some(b"x = 1\n".to_vec())]);
        // A blob git has lost is not "not there": the tree still gives its mode, and the
        // batch has no bytes; ChangeAnswers marks it lost.
        let sha = String::from_utf8(git(&par, &["rev-parse", "HEAD:a.py"]).unwrap())
            .unwrap()
            .trim()
            .to_owned();
        std::fs::remove_file(par.join(".git/objects").join(&sha[..2]).join(&sha[2..])).unwrap();
        assert_eq!(mode("a.py"), Some(0o100644));
        assert_eq!(blobs(&par, &specs(&["HEAD:a.py"])), vec![None]);
        std::fs::write(par.join("a.py"), "x = 2\n").unwrap();
        git(&par, &["add", "a.py"]).unwrap();
        let answers = ChangeAnswers::gather(&par, &Against::Staged, true).unwrap();
        assert!(answers.base_lost("a.py"));
        assert!(answers.base_before("a.py").is_none());
    }

    #[test]
    fn a_raw_path_that_is_not_utf8_is_kept_lossy_and_marked() {
        let (old, new) = ("a".repeat(40), "b".repeat(40));
        let mut raw = format!(":100644 100644 {old} {new} M").into_bytes();
        raw.push(0);
        raw.extend_from_slice(b"bad\xff.py");
        raw.push(0);
        let got = parse_raw_changes(&raw).unwrap();
        let key = String::from_utf8_lossy(b"bad\xff.py").into_owned();
        assert_eq!(got.keys().collect::<Vec<_>>(), [&key]);
        assert!(!got[&key].valid_utf8);
    }

    #[test]
    fn a_valid_utf8_path_wins_over_an_invalid_one_with_the_same_lossy_name() {
        let (old, new) = ("a".repeat(40), "b".repeat(40));
        let (invalid_old, invalid_new) = ("c".repeat(40), "d".repeat(40));
        let mut valid = format!(":100644 100644 {old} {new} M").into_bytes();
        valid.push(0);
        valid.extend_from_slice(b"bad\xef\xbf\xbd.py");
        valid.push(0);
        let mut invalid = format!(":100755 100755 {invalid_old} {invalid_new} M").into_bytes();
        invalid.push(0);
        invalid.extend_from_slice(b"bad\xff.py");
        invalid.push(0);
        let key = String::from_utf8_lossy(b"bad\xef\xbf\xbd.py").into_owned();
        for order in [[&valid, &invalid], [&invalid, &valid]] {
            let mut raw = Vec::new();
            for part in order {
                raw.extend_from_slice(part);
            }
            let got = parse_raw_changes(&raw).unwrap();
            assert_eq!(got.len(), 1);
            let entry = &got[&key];
            assert!(entry.valid_utf8);
            assert_eq!(entry.old_mode, 0o100644);
            assert_eq!(entry.new_mode, 0o100644);
            assert_eq!(entry.old_oid, old);
            assert_eq!(entry.new_oid, new);
        }
    }

    #[test]
    fn a_raw_diff_answer_gives_each_changed_path_its_modes_ids_and_status() {
        let (old, new) = ("a".repeat(40), "b".repeat(40));
        let zero = "0".repeat(40);
        let mut raw = Vec::new();
        for (header, path) in [
            (format!(":100644 100644 {old} {new} M"), "a b.py"),
            (format!(":000000 100644 {zero} {new} A"), "new\nfile"),
            (format!(":100644 000000 {old} {zero} D"), "gone"),
        ] {
            raw.extend_from_slice(header.as_bytes());
            raw.push(0);
            raw.extend_from_slice(path.as_bytes());
            raw.push(0);
        }
        let got = parse_raw_changes(&raw).unwrap();
        assert_eq!(
            got.keys().map(String::as_str).collect::<Vec<_>>(),
            ["a b.py", "gone", "new\nfile"]
        );
        let changed = &got["a b.py"];
        assert_eq!(
            (changed.old_mode, changed.new_mode, changed.status),
            (0o100644, 0o100644, b'M')
        );
        assert_eq!(
            (changed.old_oid.as_str(), changed.new_oid.as_str()),
            (old.as_str(), new.as_str())
        );
        assert!(zero_oid(&got["new\nfile"].old_oid));
        assert!(!zero_oid(&got["new\nfile"].new_oid));
        assert_eq!(got["gone"].status, b'D');
        assert_eq!(got["gone"].new_mode, 0);
    }
}

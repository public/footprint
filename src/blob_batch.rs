//! One lazy, long-lived `git cat-file --batch` reader for the object ids and paths a command
//! asks about, with a one-by-one `git cat-file blob` fallback when the batch can't answer.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// The most `answers` reserves before the bytes of an object have arrived.
const FIRST_RESERVE: usize = 1 << 20;

/// A name whose blob exists in the tree (`<rev>:<path>`) or object id that git could not read,
/// as opposed to one that is not there at all.
#[derive(Debug)]
pub(crate) struct Unreadable(pub(crate) String);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreadable {}

/// What `git cat-file --batch` answered (`stdout`) for each of `specs`, as the reader expects
/// it: `Some` where git gave an answer, `None` for the whole batch where an answer isn't as
/// expected, or shorter than it announced. A missing path, an ambiguous one, a `submodule`
/// answer, or a tree or commit at that path is an answer (`None` in the returned vector), not
/// a broken batch.
/// The size git announces is no more than a claim until the bytes have come: the buffer starts
/// at `FIRST_RESERVE` at most and grows with what arrives.
pub(crate) fn answers<S: AsRef<str>>(
    specs: &[S],
    stdout: &mut impl BufRead,
) -> Option<Vec<Option<Vec<u8>>>> {
    let mut got: Vec<Option<Vec<u8>>> = Vec::with_capacity(specs.len());
    for _ in specs {
        let mut head = String::new();
        if stdout.read_line(&mut head).ok()? == 0 {
            return None;
        }
        let head = head.trim_end_matches('\n');
        let mut parts = head.rsplitn(3, ' ');
        let last = parts.next()?;
        if last == "missing" || last == "ambiguous" || last == "submodule" {
            got.push(None);
            continue;
        }
        let size: usize = last.parse().ok()?;
        let kind = parts.next()?;
        let mut body = Vec::with_capacity(size.min(FIRST_RESERVE));
        let mut object = Read::take(&mut *stdout, size as u64);
        let read = if kind == "blob" {
            object.read_to_end(&mut body).ok()?
        } else {
            // A tree or a commit is no file: its bytes are read past, not kept.
            std::io::copy(&mut object, &mut std::io::sink()).ok()? as usize
        };
        if read != size {
            return None;
        }
        let mut newline = [0u8; 1];
        stdout.read_exact(&mut newline).ok()?;
        got.push((kind == "blob").then_some(body));
    }
    Some(got)
}

struct BatchChild {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Drop for BatchChild {
    fn drop(&mut self) {
        // Close its input first, then make sure it is gone and reaped.
        let _ = self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A lazy reader of blobs from one repository: the first request git can take in a line starts
/// one `git cat-file --batch`, and later requests reuse it one at a time. A name with a line
/// break, or a batch that has failed, is read with one `git cat-file blob` each; a failed batch
/// is never restarted.
pub(crate) struct BlobReader {
    repo: PathBuf,
    git: PathBuf,
    child: Option<BatchChild>,
    dead: bool,
    /// Blob paths (`<rev>` -> path -> is a blob) in trees already looked at to tell a path
    /// that isn't there from a blob git can't read.
    trees: HashMap<String, HashMap<Vec<u8>, bool>>,
}

impl BlobReader {
    pub(crate) fn new(repo: &Path) -> Self {
        Self::with_program(repo, PathBuf::from("git"))
    }

    fn with_program(repo: &Path, git: PathBuf) -> Self {
        Self {
            repo: repo.to_path_buf(),
            git,
            child: None,
            dead: false,
            trees: HashMap::new(),
        }
    }

    fn start(&mut self) -> bool {
        let mut child = match Command::new(&self.git)
            .arg("-C")
            .arg(&self.repo)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => return false,
        };
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        };
        self.child = Some(BatchChild {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
        });
        true
    }

    /// One request and its one answer from the batch: `Ok(None)` is a path git answered has
    /// no blob (the batch is still usable); `Err(())` is a broken batch.
    fn request(&mut self, spec: &str) -> Result<Option<Vec<u8>>, ()> {
        let batch = self.child.as_mut().ok_or(())?;
        let stdin = batch.stdin.as_mut().ok_or(())?;
        writeln!(stdin, "{spec}").map_err(|_| ())?;
        stdin.flush().map_err(|_| ())?;
        let mut got = answers(&[spec], &mut batch.stdout).ok_or(())?;
        if got.len() != 1 {
            return Err(());
        }
        Ok(got.pop().unwrap_or(None))
    }

    fn one(&self, spec: &str) -> Option<Vec<u8>> {
        let out = Command::new(&self.git)
            .arg("-C")
            .arg(&self.repo)
            .args(["cat-file", "blob", spec])
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)
    }

    /// The bytes of the blob `spec` names (`<rev>:<path>`, `:<path>`, or a bare object id), or
    /// `None` when git has no blob there or can't give it.
    pub(crate) fn bytes(&mut self, spec: &str) -> Option<Vec<u8>> {
        if spec.contains(['\n', '\r']) {
            return self.one(spec);
        }
        if self.dead {
            return self.one(spec);
        }
        if self.child.is_none() && !self.start() {
            self.dead = true;
            return self.one(spec);
        }
        match self.request(spec) {
            Ok(answer) => answer,
            Err(()) => {
                self.dead = true;
                // Reap the broken batch before asking one by one, and never restart it.
                self.child = None;
                self.one(spec)
            }
        }
    }

    /// The blob's text, lossy as `git show <rev>:<path>` printed it, or `None` when it isn't
    /// there.
    #[cfg(test)]
    pub(crate) fn text(&mut self, spec: &str) -> Option<String> {
        self.bytes(spec)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The blob's bytes, or `None` when git has no file at that path (absent, a tree or a
    /// submodule); `Err` when a blob is there in the tree but git can't read it.
    pub(crate) fn checked_bytes(&mut self, spec: &str) -> Result<Option<Vec<u8>>, Unreadable> {
        if let Some(bytes) = self.bytes(spec) {
            return Ok(Some(bytes));
        }
        let is_blob = match spec.split_once(':') {
            Some((rev, path)) if !rev.is_empty() => self
                .tree_entry_is_blob(rev, path)
                .map_err(|why| Unreadable(format!("git cat-file blob {spec}: {why}")))?,
            // A bare object id that gave no bytes is an unreadable object; an index path has
            // no tree here to tell it apart.
            None => true,
            Some(_) => true,
        };
        if is_blob {
            Err(self.unreadable(spec))
        } else {
            Ok(None)
        }
    }

    /// The blob's checked text, lossy as git prints it; see [`Self::checked_bytes`].
    pub(crate) fn checked_text(&mut self, spec: &str) -> Result<Option<String>, Unreadable> {
        Ok(self
            .checked_bytes(spec)?
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// Whether `path` is a blob in `rev`'s tree. A directory or submodule is not a file.
    fn tree_entry_is_blob(&mut self, rev: &str, path: &str) -> Result<bool, String> {
        if !self.trees.contains_key(rev) {
            let out = Command::new(&self.git)
                .arg("-C")
                .arg(&self.repo)
                .args(["ls-tree", "-r", "-z", "--full-tree", rev])
                .output()
                .map_err(|e| format!("git ls-tree {rev}: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "git ls-tree {rev}: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            let mut entries = HashMap::new();
            for record in out.stdout.split(|&b| b == 0) {
                if record.is_empty() {
                    continue;
                }
                let Some(tab) = record.iter().position(|&b| b == b'\t') else {
                    return Err(format!("git ls-tree {rev}: unexpected record"));
                };
                let mut fields = record[..tab].split(|&b| b == b' ');
                let _mode = fields.next();
                let kind = fields.next().unwrap_or_default();
                entries.insert(record[tab + 1..].to_vec(), kind == b"blob");
            }
            if self.trees.len() >= 4 {
                self.trees.clear();
            }
            self.trees.insert(rev.to_owned(), entries);
        }
        Ok(self
            .trees
            .get(rev)
            .and_then(|entries| entries.get(path.as_bytes()))
            .copied()
            .unwrap_or(false))
    }

    /// The reason git gives for a blob it can't read.
    fn unreadable(&self, spec: &str) -> Unreadable {
        let why = match Command::new(&self.git)
            .arg("-C")
            .arg(&self.repo)
            .args(["cat-file", "blob", spec])
            .output()
        {
            Ok(out) if !out.status.success() => {
                let text = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                if text.is_empty() {
                    "object unavailable".to_owned()
                } else {
                    text
                }
            }
            Ok(_) => "object unavailable".to_owned(),
            Err(e) => e.to_string(),
        };
        Unreadable(format!("git cat-file blob {spec}: {why}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{Scratch, within};
    use std::io::Cursor;
    #[cfg(unix)]
    use std::time::Duration;

    #[test]
    fn answers_reads_a_tree_or_commit_whole_and_the_blob_after_it() {
        let specs = ["a", "b", "c", "d"];
        let text = b"1111111111111111111111111111111111111111 tree 4\nabcd\n\
2222222222222222222222222222222222222222 commit 3\nxyz\n\
3333333333333333333333333333333333333333 blob 5\nhello\n\
4444444444444444444444444444444444444444 blob 2\nhi\n";
        assert_eq!(
            answers(&specs, &mut Cursor::new(text)),
            Some(vec![
                None,
                None,
                Some(b"hello".to_vec()),
                Some(b"hi".to_vec())
            ])
        );
        // A tree or commit cut short is a broken batch, not a blob.
        assert_eq!(
            answers(&specs[..1], &mut Cursor::new(b"1111 tree 10\nabc")),
            None
        );
        assert_eq!(
            answers(&specs[..1], &mut Cursor::new(b"1111 commit 3\nxy")),
            None
        );
        // Missing paths with spaces, and one ending in " missing", are still answers.
        let missing = answers(&["a"], &mut Cursor::new(b"HEAD:no such path missing\n"));
        assert_eq!(missing, Some(vec![None]));
        let missing = answers(&["a"], &mut Cursor::new(b"HEAD:gone missing missing\n"));
        assert_eq!(missing, Some(vec![None]));
        // A submodule answer is no file, and the batch goes on to the blob after it.
        let submodule = answers(
            &["a", "b"],
            &mut Cursor::new(
                b"0123456789abcdef0123456789abcdef01234567 submodule\n\
4444444444444444444444444444444444444444 blob 2\nhi\n",
            ),
        );
        assert_eq!(submodule, Some(vec![None, Some(b"hi".to_vec())]));
    }

    #[cfg(unix)]
    fn scratch(name: &str) -> Scratch {
        let root =
            std::env::temp_dir().join(format!("fp-blob-batch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Scratch::new(root)
    }

    #[cfg(unix)]
    fn run_git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[cfg(unix)]
    fn run_git_stdin(dir: &Path, args: &[&str], input: &str) -> String {
        let mut child = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[cfg(unix)]
    fn git_repo(name: &str, files: &[(&str, &str)]) -> Scratch {
        let root = scratch(name);
        run_git(&root, &["init", "-q"]);
        for (path, body) in files {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, body).unwrap();
        }
        run_git(&root, &["add", "."]);
        run_git(&root, &["commit", "-q", "--allow-empty", "-m", "c"]);
        root
    }

    #[cfg(unix)]
    fn script(path: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    fn sh_quote(path: &Path) -> String {
        format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
    }

    #[cfg(unix)]
    fn logging_git(root: &Path, log: &Path) -> PathBuf {
        let wrapper = root.join("git-wrapper.sh");
        let script_text = format!(
            "#!/bin/sh\n\
printf 'CALL\\0' >> {log}\n\
for a in \"$@\"; do printf '%s\\0' \"$a\" >> {log}; done\n\
exec git \"$@\"\n",
            log = sh_quote(log)
        );
        script(&wrapper, &script_text);
        wrapper
    }

    #[cfg(unix)]
    fn calls(log: &Path) -> Vec<Vec<String>> {
        let bytes = std::fs::read(log).unwrap_or_default();
        let mut calls = Vec::new();
        let mut current: Option<Vec<String>> = None;
        for part in bytes.split(|&b| b == 0) {
            if part == b"CALL" {
                if let Some(done) = current.take() {
                    calls.push(done);
                }
                current = Some(Vec::new());
            } else if part.is_empty() {
                continue;
            } else if let Some(args) = current.as_mut() {
                args.push(String::from_utf8_lossy(part).into_owned());
            }
        }
        if let Some(done) = current {
            calls.push(done);
        }
        calls
    }

    #[cfg(unix)]
    #[test]
    fn one_batch_answers_missing_spaces_and_a_name_ending_in_missing() {
        within(
            "one_batch_answers_missing_spaces_and_a_name_ending_in_missing",
            one_batch_answers_missing_spaces_and_a_name_ending_in_missing_body,
        );
    }

    #[cfg(unix)]
    fn one_batch_answers_missing_spaces_and_a_name_ending_in_missing_body() {
        let root = git_repo(
            "real",
            &[
                ("a.py", "one\n"),
                ("with space.py", "spaced\n"),
                ("ends missing", "tail\n"),
                ("dir.py/inner.py", "x = 1\n"),
            ],
        );
        let head = run_git(&root, &["rev-parse", "HEAD"]);
        let absent = "0123456789abcdef0123456789abcdef01234567";
        run_git(
            &root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{head},sub"),
            ],
        );
        run_git(
            &root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{absent},absent"),
            ],
        );
        run_git(&root, &["commit", "-q", "-m", "sub"]);
        let log = root.join("log");
        let wrapper = logging_git(&root, &log);
        let mut reader = BlobReader::with_program(&root, wrapper);
        assert_eq!(reader.bytes("HEAD:a.py"), Some(b"one\n".to_vec()));
        assert_eq!(reader.bytes("HEAD:no such path"), None);
        assert_eq!(reader.bytes("HEAD:dir.py"), None, "a tree is no file");
        assert_eq!(
            reader.bytes("HEAD:sub"),
            None,
            "a submodule commit is no file"
        );
        assert_eq!(
            reader.bytes("HEAD:absent"),
            None,
            "a submodule commit the repository does not have is no file"
        );
        assert_eq!(
            reader.bytes("HEAD:with space.py"),
            Some(b"spaced\n".to_vec())
        );
        assert_eq!(reader.bytes("HEAD:ends missing"), Some(b"tail\n".to_vec()));
        assert_eq!(reader.bytes("HEAD:gone missing"), None);
        assert_eq!(reader.text("HEAD:a.py").as_deref(), Some("one\n"));
        let calls = calls(&log);
        assert_eq!(calls.len(), 1, "one batch for every request: {calls:?}");
        assert!(calls[0].iter().any(|a| a == "--batch"));
    }

    #[cfg(unix)]
    #[test]
    fn checked_tells_a_missing_file_from_a_blob_git_cant_read() {
        within(
            "checked_tells_a_missing_file_from_a_blob_git_cant_read",
            checked_tells_a_missing_file_from_a_blob_git_cant_read_body,
        );
    }

    #[cfg(unix)]
    fn checked_tells_a_missing_file_from_a_blob_git_cant_read_body() {
        let root = git_repo(
            "checked",
            &[("a.py", "one\n"), ("dir.py/inner.py", "x = 1\n")],
        );
        let blob = run_git(&root, &["rev-parse", "HEAD:a.py"]);
        let mut reader = BlobReader::new(&root);
        assert_eq!(
            reader.checked_text("HEAD:a.py").unwrap().as_deref(),
            Some("one\n")
        );
        assert_eq!(reader.checked_bytes("HEAD:absent.py").unwrap(), None);
        assert_eq!(
            reader.checked_bytes("HEAD:dir.py").unwrap(),
            None,
            "a tree is no file"
        );
        std::fs::remove_file(
            root.join(".git")
                .join("objects")
                .join(&blob[..2])
                .join(&blob[2..]),
        )
        .unwrap();
        let mut reader = BlobReader::new(&root);
        let err = reader.checked_bytes("HEAD:a.py").unwrap_err();
        let text = err.to_string();
        assert!(text.starts_with("git cat-file blob HEAD:a.py: "), "{text}");
        assert!(text.contains("bad file"), "git's reason is kept: {text}");
        assert_eq!(
            reader.checked_bytes("HEAD:absent.py").unwrap(),
            None,
            "a missing path is still no file beside a lost blob"
        );
        assert_eq!(
            reader.checked_bytes("HEAD:dir.py").unwrap(),
            None,
            "a tree is still no file beside a lost blob"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_with_a_line_break_goes_one_by_one_and_the_batch_stays_for_others() {
        within(
            "a_name_with_a_line_break_goes_one_by_one_and_the_batch_stays_for_others",
            a_name_with_a_line_break_goes_one_by_one_and_the_batch_stays_for_others_body,
        );
    }

    #[cfg(unix)]
    fn a_name_with_a_line_break_goes_one_by_one_and_the_batch_stays_for_others_body() {
        let root = git_repo("newline", &[("b.py", "bee\n")]);
        // Names with a line break go into git only, never on disk: a file with such a name
        // can't be saved with the box if the test is stopped.
        for (name, body) in [("line\nbreak.py", "nl\n"), ("line\rbreak.py", "cr\n")] {
            let blob = run_git_stdin(&root, &["hash-object", "-w", "--stdin"], body);
            run_git(
                &root,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("100644,{blob},{name}"),
                ],
            );
        }
        run_git(&root, &["commit", "-q", "-m", "names"]);
        let log = root.join("log");
        let wrapper = logging_git(&root, &log);
        let mut reader = BlobReader::with_program(&root, wrapper);
        assert_eq!(reader.bytes("HEAD:line\nbreak.py"), Some(b"nl\n".to_vec()));
        assert_eq!(reader.bytes("HEAD:line\rbreak.py"), Some(b"cr\n".to_vec()));
        assert_eq!(reader.bytes("HEAD:b.py"), Some(b"bee\n".to_vec()));
        let calls = calls(&log);
        assert_eq!(calls.len(), 3, "two one-by-one and one batch: {calls:?}");
        assert!(calls[0].iter().any(|a| a == "blob"));
        assert!(calls[0].iter().any(|a| a == "HEAD:line\nbreak.py"));
        assert!(calls[1].iter().any(|a| a == "blob"));
        assert!(calls[1].iter().any(|a| a == "HEAD:line\rbreak.py"));
        assert!(calls[2].iter().any(|a| a == "--batch"));
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_batch_is_reaped_never_restarted_and_every_later_request_is_one_by_one() {
        let root = scratch("fake");
        let log = root.join("log");
        let pids = root.join("pids");
        let fake = root.join("fake-git.sh");
        let text = format!(
            "#!/bin/sh\n\
printf '%s\\n' \"$$\" >> {pids}\n\
batch=0\n\
for a in \"$@\"; do case \"$a\" in --batch) batch=1;; esac; done\n\
if [ \"$batch\" = 1 ]; then\n\
  printf 'CALL batch\\n' >> {log}\n\
  while IFS= read -r req; do\n\
    case \"$req\" in\n\
      *missing*) printf '%s missing\\n' \"$req\" ;;\n\
      *broken*) printf 'not a header\\n'; exit 0 ;;\n\
      *short*) printf '0000000000000000000000000000000000000000 blob 10\\nabc'; exit 0 ;;\n\
      *tree*) printf '0000000000000000000000000000000000000000 tree 4\\nabcd\\n' ;;\n\
      *) printf '0000000000000000000000000000000000000000 blob 6\\nhello\\n\\n' ;;\n\
    esac\n\
  done\n\
else\n\
  printf 'CALL blob\\n' >> {log}\n\
  printf 'fallback\\n'\n\
fi\n",
            pids = sh_quote(&pids),
            log = sh_quote(&log),
        );
        script(&fake, &text);
        let repo = Path::new("/nonexistent-repo-not-used");
        let fake_for_thread = fake.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BlobReader::with_program(repo, fake_for_thread);
            let tree = reader.bytes("HEAD:tree");
            let missing = reader.bytes("HEAD:missing");
            let hello = reader.bytes("HEAD:hello");
            let broken = reader.bytes("HEAD:broken");
            let later = reader.bytes("HEAD:later");
            drop(reader);
            let _ = tx.send((tree, missing, hello, broken, later));
        });
        let (tree, missing, hello, broken, later) = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("BlobReader hung");
        assert_eq!(tree, None);
        assert_eq!(missing, None);
        assert_eq!(hello, Some(b"hello\n".to_vec()));
        assert_eq!(broken, Some(b"fallback\n".to_vec()));
        assert_eq!(later, Some(b"fallback\n".to_vec()));
        let log_text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            log_text.lines().filter(|l| *l == "CALL batch").count(),
            1,
            "no restart: {log_text:?}"
        );
        assert_eq!(
            log_text.lines().filter(|l| *l == "CALL blob").count(),
            2,
            "the broken request and every later one: {log_text:?}"
        );
        let alive = |pid: &str| {
            Command::new("sh")
                .args(["-c", "kill -0 \"$1\"", "sh", pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap()
        };
        assert!(
            alive(&std::process::id().to_string()),
            "sh kill -0 cannot find this test's own pid"
        );
        for pid in std::fs::read_to_string(&pids).unwrap().lines() {
            assert!(!alive(pid), "child {pid} left behind");
        }

        // A batch cut short in its body fails the same way and also doesn't hang.
        let mut reader = BlobReader::with_program(Path::new("/nonexistent-repo-not-used"), fake);
        assert_eq!(reader.bytes("HEAD:short"), Some(b"fallback\n".to_vec()));
        drop(reader);
    }
}

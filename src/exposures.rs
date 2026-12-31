//! Research only (research note 51): the exposure file of a repository's history, one JSON line
//! per first-parent change, for `scripts/copy-exposures`. The schema is described there.
//! No outcome is read: nothing about a commit after a change is used to say anything about it.

use std::io::Write;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use crate::change::exposures::Exposure;
use crate::change_rows::{Exposures, differing, made_no_file};
use crate::lang::Language;

pub const SCHEMA: &str = "fp-copy-exposures/1";

/// The changes to extract: the first-parent history of `head`, by commit time.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// A full commit id, so a run names exactly what it read.
    pub head: String,
    /// Changes committed at this Unix time or later.
    pub since: Option<i64>,
    /// Changes committed before this Unix time.
    pub until: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Measured,
    /// It changed no code file fp measures.
    NoCode,
    /// It has no parent (or a shallow clone does not hold it).
    Root,
    /// Its code could not be measured; the reason goes to standard error.
    Failed,
}

#[derive(Serialize)]
#[serde(tag = "record", rename_all = "snake_case")]
enum Record<'a> {
    Header {
        schema: &'a str,
        fp_version: &'a str,
        head: &'a str,
        since: Option<i64>,
        until: Option<i64>,
        shallow: bool,
    },
    Change {
        change: &'a str,
        parent: Option<&'a str>,
        time: i64,
        merge: bool,
        status: Status,
        copies_missed: Option<usize>,
        literal_cases_unread: Option<usize>,
        edited_any_clone_group: Option<bool>,
        clone_groups_edited: Option<usize>,
        exposure: Option<&'a Exposure>,
    },
    End {
        changes: usize,
    },
}

pub(crate) fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .context("running git")?;
    ensure!(
        out.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn line(out: &mut impl Write, record: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *out, record)?;
    out.write_all(b"\n")?;
    Ok(())
}

/// Writes the exposure file, oldest change first. A git failure is an error: what was written
/// is then incomplete (it has no `end` record).
pub fn extract(repo: &Path, options: &Options, out: &mut impl Write) -> Result<()> {
    let head = options.head.as_str();
    let resolved = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{head}^{{commit}}"),
        ],
    )?;
    ensure!(
        resolved.trim() == head,
        "the head must be a full commit id: {head:?}"
    );
    let shallow = git(repo, &["rev-parse", "--is-shallow-repository"])?.trim() == "true";
    let log = git(
        repo,
        &[
            "rev-list",
            "--first-parent",
            "--reverse",
            "--no-commit-header",
            "--format=%H %ct %P",
            head,
        ],
    )?;
    line(
        out,
        &Record::Header {
            schema: SCHEMA,
            fp_version: env!("CARGO_PKG_VERSION"),
            head,
            since: options.since,
            until: options.until,
            shallow,
        },
    )?;
    let mut measure = Exposures::new(repo);
    let mut changes = 0;
    for commit in log.lines() {
        let mut fields = commit.split(' ').filter(|f| !f.is_empty());
        let change = fields.next().context("git rev-list: no commit")?;
        let time: i64 = fields.next().context("git rev-list: no time")?.parse()?;
        let parents: Vec<&str> = fields.collect();
        if options.since.is_some_and(|s| time < s) || options.until.is_some_and(|u| time >= u) {
            continue;
        }
        let parent = parents.first().copied();
        let mut exposure = None;
        let mut measures = None;
        let status = match parent {
            None => Status::Root,
            Some(parent)
                if !differing(repo, parent, change)?
                    .iter()
                    .any(|d| Language::of(Path::new(&d.path)).is_some())
                    && made_no_file(repo, parent, change)?.is_empty() =>
            {
                Status::NoCode
            }
            Some(parent) => match measure.one(change, parent)? {
                Ok((found, met)) => {
                    measures = Some(found);
                    exposure = Some(met);
                    Status::Measured
                }
                Err(e) => {
                    eprintln!("{change}: {e:#}");
                    Status::Failed
                }
            },
        };
        line(
            out,
            &Record::Change {
                change,
                parent,
                time,
                merge: parents.len() > 1,
                status,
                copies_missed: measures.as_ref().map(|m| m.copies_missed),
                literal_cases_unread: measures.as_ref().map(|m| m.literal_cases_unread),
                edited_any_clone_group: measures.as_ref().map(|m| m.edited_any_clone_group),
                clone_groups_edited: measures.as_ref().map(|m| m.clone_groups_edited),
                exposure: exposure.as_ref(),
            },
        )?;
        changes += 1;
    }
    line(out, &Record::End { changes })?;
    Ok(())
}

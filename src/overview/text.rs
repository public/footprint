//! The overview as text: the files that need attention with their findings, then the totals,
//! the history as a whole and what wasn't measured.

use std::fmt::Write as _;

use super::findings::plural;
use super::model::{Finding, Overview};

/// The overview as text: what was measured, the files needing attention (at most `files` of
/// them), and the project's totals.
pub fn text(o: &Overview, files: usize) -> String {
    text_with_unborn(o, files, false)
}

/// As `text`, with the reason branch history is unavailable when HEAD is unborn.
pub fn text_with_unborn(o: &Overview, files: usize, unborn: bool) -> String {
    text_with_history_reason(o, files, unborn, false)
}

/// As `text`, with the reason history was unavailable or left out.
pub fn text_with_history_reason(
    o: &Overview,
    files: usize,
    unborn: bool,
    history_skipped: bool,
) -> String {
    let mut out = String::new();
    let m = &o.measured;
    let langs: Vec<String> = m
        .languages
        .iter()
        .map(|(l, n)| format!("{} {n}", l.name()))
        .collect();
    let mut sources = vec![format!("{} files ({})", m.files, langs.join(", "))];
    if let Some(c) = m.commits {
        sources.push(format!("{c} commits"));
    }
    if let (Some(s), Some(t)) = (m.agent_sessions, m.agent_tasks)
        && s > 0
    {
        sources.push(format!("{s} agent sessions ({t} tasks)"));
    }
    if let Some(info) = &m.agent_summary {
        sources.push(format!("agents {}", info.text()));
    }
    let _ = writeln!(out, "{}: {}", o.repo, sources.join(", "));

    let mut paths: Vec<&str> = Vec::new();
    let mut shown: Vec<&Finding> = Vec::new();
    for f in &o.findings {
        if !paths.contains(&f.path.as_str()) {
            paths.push(&f.path);
        }
    }
    if paths.is_empty() {
        let _ = writeln!(out, "\nNothing stands out.");
    } else {
        let _ = writeln!(out, "\nNeeds attention");
        for path in paths.iter().take(files) {
            let _ = writeln!(out, "  {path}");
            let of_file: Vec<&Finding> = o.findings.iter().filter(|f| f.path == *path).collect();
            file_findings(&mut out, &of_file);
            shown.extend(of_file);
        }
        if paths.len() > files {
            let _ = writeln!(
                out,
                "  … {} more files (--top N to see more, --json for all)",
                paths.len() - files
            );
        }
    }

    if !o.area_findings.is_empty() {
        let _ = writeln!(out, "\nModels by area");
        for f in &o.area_findings {
            let _ = write!(out, "  {}\n{}", f.path, finding_text(f));
        }
    }

    out.push_str(&super::copies::text(&o.copy_groups));

    let a = &o.overall;
    let total = a.code_tokens + a.test_tokens;
    let share = |x: u64| {
        if total == 0 {
            0.0
        } else {
            x as f64 * 100.0 / total as f64
        }
    };
    let _ = writeln!(out, "\nOverall");
    let _ = writeln!(
        out,
        "  code {} tokens, tests {} ({:.0}%, {:.0}% inline in code files)",
        thousands(a.code_tokens),
        thousands(a.test_tokens),
        share(a.test_tokens),
        share(a.inline_test_tokens)
    );
    let _ = writeln!(
        out,
        "  {} of {} code files have no test importing them or named for them",
        a.untested_code_files, a.code_files
    );
    let _ = writeln!(
        out,
        "  {:.1}% of lines ({}) match lines of a similar function elsewhere, {}",
        a.duplicated_share * 100.0,
        thousands(a.duplicated_lines),
        plural(a.clone_groups, "clone group")
    );
    if a.cycles > 0 {
        let _ = writeln!(
            out,
            "  {}, the largest of {} files",
            plural(a.cycles, "dependency cycle"),
            a.largest_cycle
        );
    }

    let mut missing = Vec::new();
    if m.commits.is_none() {
        missing.push(if history_skipped {
            "git history (left out on request)"
        } else if unborn {
            "git history (this branch has no commits yet)"
        } else {
            "git history (not a git repository)"
        });
    }
    if m.agent_sessions.is_none_or(|s| s == 0) {
        missing.push("agent activity (no sessions recorded for this repository)");
    }
    if let Some(h) = &o.history_summary {
        super::history::text(h, &mut out);
    }
    out.push_str(&legend(&shown));
    if !missing.is_empty() {
        let _ = writeln!(out, "\nNot measured: {}.", missing.join("; "));
    }
    out
}

/// A file's findings; several branchy functions of one file share one line.
fn file_findings(out: &mut String, findings: &[&Finding]) {
    let mut done: Vec<&str> = Vec::new();
    for f in findings {
        let same: Vec<&&Finding> = findings.iter().filter(|g| g.kind == f.kind).collect();
        let groups = f.kind == "complex_function" && same.len() > 1;
        if !groups {
            out.push_str(&finding_text(f));
        } else if !done.contains(&f.kind) {
            done.push(f.kind);
            let list: Vec<String> = same
                .iter()
                .map(|g| {
                    let n = format!("{}/{} lines", g.evidence["branches"], g.evidence["lines"]);
                    format!(
                        "{} {n} (line {})",
                        g.function.as_deref().unwrap_or("?"),
                        g.line.unwrap_or(0)
                    )
                })
                .collect();
            let what = "functions with many branches for their length (branches/lines)";
            out.push_str(&finding_text(&Finding {
                message: format!("{} {what}: {}", same.len(), list.join(", ")),
                ..(*f).clone()
            }));
        }
    }
}

/// One finding as two indented lines: where it came from and what it says, then what to do.
pub fn finding_text(f: &Finding) -> String {
    format!(
        "    {:<7}  {} [{}]\n             → {}\n",
        f.purpose.name(),
        f.message,
        f.support.name(),
        f.action
    )
}

/// What each purpose present means, and how well each kind of finding shown is supported.
fn legend(findings: &[&Finding]) -> String {
    let mut out = String::new();
    let mut purposes: Vec<super::model::Purpose> = findings.iter().map(|f| f.purpose).collect();
    purposes.sort();
    purposes.dedup();
    if purposes.is_empty() {
        return out;
    }
    let _ = writeln!(out, "\nWhat the tags mean");
    for p in purposes {
        let _ = writeln!(out, "  {:<7}  {}", p.name(), p.question());
        let mut kinds: Vec<&str> = findings
            .iter()
            .filter(|f| f.purpose == p)
            .map(|f| f.kind)
            .collect();
        kinds.sort();
        kinds.dedup();
        for k in kinds {
            let (_, why) = super::model::basis(k);
            let _ = writeln!(
                out,
                "           {k}: {} ({why})",
                super::model::support(k).name()
            );
        }
    }
    out
}

fn thousands(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{}k", n / 1000)
    } else {
        n.to_string()
    }
}

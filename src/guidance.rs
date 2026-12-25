//! Triggered guidance: project-written blocks shown when a file list or a change matches them.
//!
//! A project lists blocks in `footprint.toml`'s `[guidance]` (`[[guidance.block]]`), or names
//! markdown files whose blocks are guarded by pi-lens's `<!-- trigger: {json} -->` lines. A
//! block fires when it is `always`, when one of the changed paths matches one of its
//! gitignore-style `paths` globs (from the repository root), or when one of the added lines
//! matches its `diff` regex. Nothing here is project-specific: the blocks are the project's.

use std::path::Path;

use anyhow::{Context, Result, bail};
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::GuidanceBlock;

/// The compiled guidance blocks from a project's configuration.
#[derive(Default)]
pub struct Rules {
    blocks: Vec<Block>,
}

/// One compiled guidance block.
pub struct Block {
    pub title: String,
    pub text: String,
    pub always: bool,
    paths: Gitignore,
    diff: Option<Regex>,
}

/// A fired guidance block, as commands print and serialise it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fired {
    pub title: String,
    pub text: String,
    /// Always blocks are shown in full, but a hook hint only names change-triggered ones.
    #[serde(skip)]
    pub always: bool,
}

impl From<&Block> for Fired {
    fn from(b: &Block) -> Self {
        Fired {
            title: b.title.clone(),
            text: b.text.clone(),
            always: b.always,
        }
    }
}

impl Rules {
    /// Compile the blocks `config` lists, reading the markdown files it names from `root`.
    pub fn load(config: &crate::config::Guidance, root: &Path) -> Result<Rules> {
        let mut blocks = Vec::new();
        for (i, block) in config.blocks.iter().enumerate() {
            let label = inline_label(block, i);
            if let Some(block) = confine_globs(block.clone(), &label) {
                blocks.push(compile(block, &label)?);
            }
        }
        for file in &config.files {
            let Some(path) = crate::config::confine(root, file, "guidance file") else {
                continue;
            };
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading guidance file {}", path.display()))?;
            for raw in parse_markdown(&text, file)? {
                let block = GuidanceBlock {
                    title: raw.title,
                    text: raw.text,
                    paths: raw.paths,
                    diff: raw.diff,
                    always: raw.always,
                };
                let label = format!(
                    "guidance block {} in {}",
                    name_or_position(&block, raw.line),
                    file
                );
                if let Some(block) = confine_globs(block, &label) {
                    blocks.push(compile(block, &label)?);
                }
            }
        }
        Ok(Rules { blocks })
    }

    /// The blocks that fire for `paths` (repository-relative, `/` separated) and `added` lines
    /// of a change, in configuration order.
    pub fn fired(&self, paths: &[String], added: &[String]) -> Vec<Fired> {
        self.blocks
            .iter()
            .filter(|b| b.fires(paths, added))
            .map(Fired::from)
            .collect()
    }

    /// The blocks that fire for a file list or plan, with no diff lines.
    pub fn fired_paths(&self, paths: &[String]) -> Vec<Fired> {
        self.fired(paths, &[])
    }

    /// Every block's title and whether it is always on, in configuration order: what a
    /// calibration lists before any change has fired them.
    pub fn titles(&self) -> Vec<(String, bool)> {
        self.blocks
            .iter()
            .map(|b| (b.title.clone(), b.always))
            .collect()
    }

    /// Whether any blocks are configured.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

impl Block {
    fn fires(&self, paths: &[String], added: &[String]) -> bool {
        self.always
            || (!self.paths.is_empty() && paths.iter().any(|p| self.matches_path(p)))
            || self
                .diff
                .as_ref()
                .is_some_and(|re| added.iter().any(|line| re.is_match(line)))
    }

    /// Whether `path` matches this block's gitignore patterns. Check the path before its
    /// parents, so a `!` negation can bring a file back even when its directory matched an
    /// earlier pattern (git's own check-ignore cannot re-include it). Skip the empty parent
    /// of a root-level path: a wildcard directory pattern must not match the root itself.
    fn matches_path(&self, path: &str) -> bool {
        let path = Path::new(path);
        if path.has_root() {
            return self.paths.matched(path, false).is_ignore();
        }
        let mut current = path;
        loop {
            let is_dir = current != path;
            match self.paths.matched(current, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
            match current.parent() {
                Some(parent) if !parent.as_os_str().is_empty() && parent != Path::new(".") => {
                    current = parent;
                }
                _ => return false,
            }
        }
    }
}

/// A repository-relative path with `/` separators, for matching guidance globs.
pub fn relative_path(root: &Path, path: &Path) -> String {
    let abs = std::path::absolute(path)
        .map(|p| crate::resolve::normalise(&p))
        .unwrap_or_else(|_| path.to_path_buf());
    let rel = abs.strip_prefix(root).unwrap_or(&abs);
    rel.to_string_lossy().replace('\\', "/")
}

/// The text for fired blocks, in full.
pub fn text(blocks: &[Fired]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    if blocks.is_empty() {
        return out;
    }
    out.push_str("guidance\n");
    for b in blocks {
        let title = if b.title.trim().is_empty() {
            "(untitled)"
        } else {
            b.title.trim()
        };
        let _ = writeln!(out, "  {title}");
        for line in b.text.lines() {
            if line.trim().is_empty() {
                out.push('\n');
            } else {
                let _ = writeln!(out, "    {line}");
            }
        }
    }
    out.push('\n');
    out
}

/// For a hook: the titles of change-triggered blocks (not always blocks), pointing at the full
/// command.
pub fn hint_text(blocks: &[Fired], command: &str) -> String {
    use std::fmt::Write;
    let titles: Vec<&str> = blocks
        .iter()
        .filter(|b| !b.always)
        .map(|b| b.title.trim())
        .map(|t| if t.is_empty() { "(untitled)" } else { t })
        .collect();
    if titles.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "guidance  {}  ({command} prints them in full)",
        titles.join(", ")
    );
    out
}

fn inline_label(block: &GuidanceBlock, i: usize) -> String {
    let title = block.title.trim();
    if title.is_empty() {
        format!("guidance block #{}", i + 1)
    } else {
        format!("guidance block {title:?}")
    }
}

fn name_or_position(block: &GuidanceBlock, line: usize) -> String {
    let title = block.title.trim();
    if title.is_empty() {
        format!("at line {line}")
    } else {
        format!("{title:?} at line {line}")
    }
}

/// Drop the `paths` globs that leave the repository (`../x`, `a/../../x`), with a warning.
fn confine_globs(mut block: GuidanceBlock, label: &str) -> Option<GuidanceBlock> {
    let had = !block.paths.is_empty();
    block.paths.retain(|g| {
        let rel = g.strip_prefix('!').unwrap_or(g);
        let ok = crate::config::is_confined(rel.trim_start_matches('/'));
        if !ok {
            crate::sanitize::eprintln(format_args!(
                "warning: {label}: paths glob {g:?} is outside the repository; skipped"
            ));
        }
        ok
    });
    // A block whose only trigger was dropped would never fire: skip it, not an error.
    if had && block.paths.is_empty() && block.diff.is_none() && !block.always {
        return None;
    }
    Some(block)
}

fn compile(block: GuidanceBlock, label: &str) -> Result<Block> {
    if !block.always && block.paths.is_empty() && block.diff.is_none() {
        bail!("{label}: no trigger (set paths, diff or always)");
    }
    let mut builder = GitignoreBuilder::new(".");
    builder.allow_unclosed_class(false);
    for g in &block.paths {
        builder
            .add_line(None, g)
            .with_context(|| format!("{label}: bad paths glob {g:?}"))?;
    }
    let paths = builder
        .build()
        .with_context(|| format!("{label}: bad paths glob"))?;
    if !block.always && block.diff.is_none() && paths.num_ignores() == 0 {
        bail!("{label}: no trigger (set paths, diff or always)");
    }
    let diff = match &block.diff {
        Some(pattern) => Some(
            Regex::new(pattern).with_context(|| format!("{label}: bad diff regex {pattern:?}"))?,
        ),
        None => None,
    };
    Ok(Block {
        title: block.title,
        text: block.text,
        always: block.always,
        paths,
        diff,
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct TriggerSpec {
    paths: Vec<String>,
    diff: Option<String>,
    always: bool,
}

struct RawBlock {
    title: String,
    text: String,
    paths: Vec<String>,
    diff: Option<String>,
    always: bool,
    line: usize,
}

/// Read a markdown file of triggered blocks: each `<!-- trigger: {json} -->` line starts a
/// block whose title is the nearest heading above it and whose text runs to the next trigger
/// or heading.
fn parse_markdown(source: &str, file: &str) -> Result<Vec<RawBlock>> {
    let mut out = Vec::new();
    let mut heading = String::new();
    let mut fence = false;
    let mut current: Option<Pending> = None;

    let finish = |p: Pending, out: &mut Vec<RawBlock>| -> Result<()> {
        let spec: TriggerSpec = serde_json::from_str(&p.json)
            .with_context(|| format!("guidance block at {file}:{}: bad trigger JSON", p.line))?;
        out.push(RawBlock {
            title: p.title,
            text: trim_blank(&p.body).join("\n"),
            paths: spec.paths,
            diff: spec.diff,
            always: spec.always,
            line: p.line,
        });
        Ok(())
    };

    for (i, line) in source.lines().enumerate() {
        let lineno = i + 1;
        let trimmed = line.trim_start();
        if is_fence(trimmed) {
            if let Some(p) = &mut current {
                p.body.push(line.to_owned());
            }
            fence = !fence;
            continue;
        }
        if !fence {
            if let Some(json) = trigger_json(trimmed) {
                if let Some(p) = current.take() {
                    finish(p, &mut out)?;
                }
                current = Some(Pending {
                    title: heading.clone(),
                    line: lineno,
                    json,
                    body: Vec::new(),
                });
                continue;
            }
            if let Some(h) = heading_text(trimmed) {
                if let Some(p) = current.take() {
                    finish(p, &mut out)?;
                }
                heading = h.to_owned();
                continue;
            }
        }
        if let Some(p) = &mut current {
            p.body.push(line.to_owned());
        }
    }
    if let Some(p) = current.take() {
        finish(p, &mut out)?;
    }
    Ok(out)
}

struct Pending {
    title: String,
    line: usize,
    json: String,
    body: Vec<String>,
}

fn is_fence(trimmed: &str) -> bool {
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

fn trigger_json(trimmed: &str) -> Option<String> {
    let rest = trimmed.strip_prefix("<!--")?.trim_start();
    let rest = rest.strip_prefix("trigger:")?.trim();
    let rest = rest.strip_suffix("-->")?.trim();
    Some(rest.to_owned())
}

fn heading_text(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix(' ').map(str::trim_end)
}

fn trim_blank(lines: &[String]) -> &[String] {
    let start = lines
        .iter()
        .position(|l| !l.trim().is_empty())
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .map_or(start, |i| i + 1);
    &lines[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(
        title: &str,
        text: &str,
        paths: &[&str],
        diff: Option<&str>,
        always: bool,
    ) -> GuidanceBlock {
        GuidanceBlock {
            title: title.into(),
            text: text.into(),
            paths: paths.iter().map(|s| (*s).to_owned()).collect(),
            diff: diff.map(str::to_owned),
            always,
        }
    }

    fn rules(blocks: Vec<GuidanceBlock>, files: Vec<(&str, &str)>, root: &Path) -> Rules {
        for (name, content) in &files {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        Rules::load(
            &crate::config::Guidance {
                files: files.iter().map(|(n, _)| (*n).to_owned()).collect(),
                blocks,
            },
            root,
        )
        .unwrap()
    }

    fn blk(title: &str, paths: &[&str], always: bool) -> GuidanceBlock {
        GuidanceBlock {
            title: title.into(),
            text: "t".into(),
            paths: paths.iter().map(|p| (*p).to_owned()).collect(),
            diff: None,
            always,
        }
    }

    #[test]
    fn guidance_files_and_globs_outside_the_repository_are_skipped() {
        let tmp = std::env::temp_dir().join(format!("fp-guidance-confine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        std::fs::create_dir_all(repo.join("docs")).unwrap();
        let secret = "## Leak\n<!-- trigger: {\"always\": true} -->\nSECRET\n";
        std::fs::write(tmp.join("outside.md"), secret).unwrap();
        std::fs::write(
            repo.join("docs/ok.md"),
            "## Fine\n<!-- trigger: {\"always\": true} -->\nok\n",
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(tmp.join("outside.md"), repo.join("docs/link.md")).unwrap();
        let abs = tmp.join("outside.md").to_string_lossy().into_owned();
        let mut files = vec![
            abs,
            "../outside.md".to_owned(),
            "docs/../../outside.md".to_owned(),
            "docs/link.md".to_owned(),
            "docs/ok.md".to_owned(),
        ];
        files.dedup();
        let rules = Rules::load(
            &crate::config::Guidance {
                files,
                blocks: vec![
                    blk("Up", &["../x/*.rs"], false),
                    blk("Mixed", &["../x/*.rs", "src/**", "/lib/*.rs"], false),
                ],
            },
            &repo,
        )
        .unwrap();
        let titles: Vec<String> = rules.titles().into_iter().map(|(t, _)| t).collect();
        assert_eq!(titles, ["Mixed", "Fine"]);
        let fired = |p: &str| rules.fired_paths(&[p.to_owned()]).len();
        assert_eq!(fired("src/a/b.rs"), 2);
        assert_eq!(fired("lib/a.rs"), 2);
        assert_eq!(fired("x/a.rs"), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn markdown_blocks_take_the_heading_above_and_text_to_the_next_one() {
        let source = "# Shapes\n\n## Paths\n<!-- trigger: {\"paths\": [\"clients/path-*.ts\"], \"diff\": \"resolve\\\\(\"} -->\n1. first shape\n2. second shape\n\n## Always\n<!-- trigger: {\"always\": true} -->\nRead this always.\n\nText in a fence:\n```\n## not a heading\n<!-- trigger: {\"always\": true} -->\n```\n## Last\nNo trigger here.\n";
        let raw = parse_markdown(source, "docs/defect-shapes.md").unwrap();
        assert_eq!(raw.len(), 2);
        assert_eq!(raw[0].title, "Paths");
        assert_eq!(raw[0].text, "1. first shape\n2. second shape");
        assert_eq!(raw[0].paths, vec!["clients/path-*.ts"]);
        assert_eq!(raw[0].diff.as_deref(), Some("resolve\\("));
        assert_eq!(raw[1].title, "Always");
        assert_eq!(
            raw[1].text,
            "Read this always.\n\nText in a fence:\n```\n## not a heading\n<!-- trigger: {\"always\": true} -->\n```"
        );
        assert!(raw[1].always);
    }

    #[test]
    fn a_block_with_no_trigger_or_a_bad_regex_is_an_error_naming_it() {
        let tmp = std::env::temp_dir().join(format!("fp-guidance-unit-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let err = Rules::load(
            &crate::config::Guidance {
                files: Vec::new(),
                blocks: vec![block("Untriggered note", "text", &[], None, false)],
            },
            &tmp,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("Untriggered note"), "{err}");
        assert!(err.contains("no trigger"), "{err}");

        let err = Rules::load(
            &crate::config::Guidance {
                files: Vec::new(),
                blocks: vec![block("Bad regex", "text", &[], Some("(unclosed"), false)],
            },
            &tmp,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("Bad regex"), "{err}");
        assert!(err.contains("bad diff regex"), "{err}");

        let err = Rules::load(
            &crate::config::Guidance {
                files: Vec::new(),
                blocks: vec![block("Bad glob", "text", &["["], None, false)],
            },
            &tmp,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("Bad glob"), "{err}");
        assert!(err.contains("bad paths glob"), "{err}");

        let err = Rules::load(
            &crate::config::Guidance {
                files: vec!["bad.md".into()],
                blocks: Vec::new(),
            },
            &tmp,
        )
        .map(|_| ())
        .unwrap_err()
        .to_string();
        assert!(err.contains("bad.md"), "{err}");

        std::fs::write(
            tmp.join("bad.md"),
            "## Shape\n<!-- trigger: not json -->\ntext\n",
        )
        .unwrap();
        let err = Rules::load(
            &crate::config::Guidance {
                files: vec!["bad.md".into()],
                blocks: Vec::new(),
            },
            &tmp,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("bad.md:2"), "{err}");

        std::fs::write(
            tmp.join("empty.md"),
            "## Empty trigger\n<!-- trigger: {} -->\ntext\n",
        )
        .unwrap();
        let err = Rules::load(
            &crate::config::Guidance {
                files: vec!["empty.md".into()],
                blocks: Vec::new(),
            },
            &tmp,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("Empty trigger"), "{err}");
        assert!(err.contains("no trigger"), "{err}");
        assert!(err.contains("empty.md"), "{err}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn blocks_fire_on_paths_diff_and_always_in_order() {
        let tmp = std::env::temp_dir().join(format!("fp-guidance-match-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let compiled = rules(
            vec![
                block(
                    "Paths",
                    "path text",
                    &["clients/path-*.ts", "src/**/*.rs"],
                    None,
                    false,
                ),
                block(
                    "Diff",
                    "diff text",
                    &[],
                    Some("PathKeyedMap|resolve\\("),
                    false,
                ),
                block("Always", "always text", &[], None, true),
            ],
            Vec::new(),
            &tmp,
        );
        let fire = |paths: &[&str], lines: &[&str]| -> Vec<String> {
            let p: Vec<String> = paths.iter().map(|s| (*s).to_owned()).collect();
            let l: Vec<String> = lines.iter().map(|s| (*s).to_owned()).collect();
            compiled
                .fired(&p, &l)
                .into_iter()
                .map(|b| b.title)
                .collect()
        };
        assert_eq!(fire(&["clients/path-keys.ts"], &[]), ["Paths", "Always"]);
        assert_eq!(fire(&["src/a/b.rs"], &[]), ["Paths", "Always"]);
        assert_eq!(
            fire(&["docs/x.md"], &["let m = PathKeyedMap::new();"]),
            ["Diff", "Always"]
        );
        assert_eq!(
            fire(&["docs/x.md"], &["let p = path.resolve();"]),
            ["Diff", "Always"]
        );
        assert_eq!(fire(&["docs/x.md"], &["plain line"]), ["Always"]);
        // A glob from the root does not match a path outside its directory.
        assert_eq!(fire(&["other/clients/path-keys.ts"], &[]), ["Always"]);
        // A directory pattern matches the files under it.
        let dir_rules = rules(
            vec![block("Dir", "dir text", &["docs/"], None, false)],
            Vec::new(),
            &tmp,
        );
        let p = vec!["docs/a/b.md".to_owned()];
        assert_eq!(
            dir_rules
                .fired(&p, &[])
                .into_iter()
                .map(|b| b.title)
                .collect::<Vec<_>>(),
            ["Dir"]
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn anchored_names_and_stars_match_like_gitignore() {
        let tmp = std::env::temp_dir().join(format!("fp-guidance-anchor-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let compiled = rules(
            vec![
                blk("bare-name", &["Cargo.toml"], false),
                blk("rooted-name", &["/Cargo.toml"], false),
                blk("bare-star", &["*.rs"], false),
                blk("rooted-star", &["/*.rs"], false),
                blk("rooted-src", &["/src/*.rs"], false),
                blk("src", &["src/*.rs"], false),
            ],
            Vec::new(),
            &tmp,
        );
        let fire = |path: &str| -> Vec<String> {
            compiled
                .fired_paths(&[path.to_owned()])
                .into_iter()
                .map(|b| b.title)
                .collect()
        };
        assert_eq!(fire("Cargo.toml"), ["bare-name", "rooted-name"]);
        assert_eq!(fire("crates/a/Cargo.toml"), ["bare-name"]);
        assert_eq!(fire("root.rs"), ["bare-star", "rooted-star"]);
        assert_eq!(fire("src/a.rs"), ["bare-star", "rooted-src", "src"]);
        assert_eq!(fire("src/deep/a.rs"), ["bare-star"]);
        assert_eq!(fire("other/src/a.rs"), ["bare-star"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn star_does_not_cross_slashes_and_double_star_matches_any_depth() {
        let tmp = std::env::temp_dir().join(format!("fp-guidance-stars-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let compiled = rules(
            vec![
                blk("one-level", &["src/*.rs"], false),
                blk("any-depth", &["src/**/*.rs"], false),
                blk("rooted", &["/*.rs"], false),
                blk("anywhere", &["**/*.rs"], false),
            ],
            Vec::new(),
            &tmp,
        );
        let fire = |path: &str| -> Vec<String> {
            compiled
                .fired_paths(&[path.to_owned()])
                .into_iter()
                .map(|b| b.title)
                .collect()
        };
        assert_eq!(fire("src/a.rs"), ["one-level", "any-depth", "anywhere"]);
        assert_eq!(fire("src/a/b.rs"), ["any-depth", "anywhere"]);
        assert_eq!(fire("a.rs"), ["rooted", "anywhere"]);
        assert_eq!(fire("other/a.rs"), ["anywhere"]);
        assert!(fire("src/a.txt").is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn directory_patterns_fire_for_files_under_them_at_any_depth() {
        let tmp = std::env::temp_dir().join(format!("fp-guidance-dirs-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let compiled = rules(
            vec![
                blk("root-docs", &["/docs/"], false),
                blk("any-docs", &["docs/"], false),
                blk("docs-name", &["docs"], false),
                blk("src-dir", &["src/"], false),
            ],
            Vec::new(),
            &tmp,
        );
        let fire = |path: &str| -> Vec<String> {
            compiled
                .fired_paths(&[path.to_owned()])
                .into_iter()
                .map(|b| b.title)
                .collect()
        };
        assert_eq!(fire("docs/a.md"), ["root-docs", "any-docs", "docs-name"]);
        assert_eq!(
            fire("docs/sub/b.md"),
            ["root-docs", "any-docs", "docs-name"]
        );
        assert_eq!(fire("src/docs/c.md"), ["any-docs", "docs-name", "src-dir"]);
        assert_eq!(fire("pkg/src/a.rs"), ["src-dir"]);
        assert_eq!(fire("docs"), ["docs-name"]);
        assert!(fire("docs.txt").is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn negated_patterns_follow_order_and_can_reinclude_under_an_ignored_directory() {
        let tmp = std::env::temp_dir().join(format!("fp-guidance-negate-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let fires = |patterns: &[&str], path: &str| {
            let compiled = rules(vec![blk("B", patterns, false)], Vec::new(), &tmp);
            !compiled.fired_paths(&[path.to_owned()]).is_empty()
        };
        assert!(fires(&["src/**", "!src/keep.rs"], "src/a.rs"));
        assert!(!fires(&["src/**", "!src/keep.rs"], "src/keep.rs"));
        assert!(fires(&["src/**", "!src/keep.rs"], "src/deep/keep.rs"));
        assert!(fires(&["*.rs", "!keep.rs"], "root.rs"));
        assert!(!fires(&["*.rs", "!keep.rs"], "nested/keep.rs"));
        assert!(fires(&["*.rs", "!/keep.rs"], "nested/keep.rs"));
        assert!(!fires(&["*.rs", "!/keep.rs"], "keep.rs"));
        assert!(fires(&["src/", "!src/a.rs"], "src/other.rs"));
        assert!(!fires(&["src/", "!src/keep.rs"], "src/keep.rs"));
        assert!(fires(&["!src/keep.rs", "src/**"], "src/keep.rs"));
        assert!(!fires(&["docs/**", "!docs/a.md"], "docs/a.md"));
        assert!(!fires(&["docs/", "!docs/a.md"], "docs/a.md"));
        assert!(fires(&["docs/", "!docs/a.md"], "docs/other.md"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn brace_alternatives_work_without_crossing_slashes() {
        let tmp = std::env::temp_dir().join(format!("fp-guidance-braces-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let compiled = rules(
            vec![blk("braces", &["src/*.{ts,tsx}"], false)],
            Vec::new(),
            &tmp,
        );
        let fires = |path: &str| !compiled.fired_paths(&[path.to_owned()]).is_empty();
        assert!(fires("src/a.ts"));
        assert!(fires("src/a.tsx"));
        assert!(!fires("src/a.js"));
        assert!(!fires("src/deep/a.ts"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn directory_wildcards_do_not_match_root_level_files() {
        let tmp =
            std::env::temp_dir().join(format!("fp-guidance-wildcard-dir-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let compiled = rules(
            vec![
                blk("star-dir", &["*/"], false),
                blk("rooted-star-dir", &["/*/"], false),
                blk("deep-dir", &["**/"], false),
                blk("rooted-deep-dir", &["/**/"], false),
            ],
            Vec::new(),
            &tmp,
        );
        assert!(compiled.fired_paths(&["a.rs".to_owned()]).is_empty());
        let nested = compiled.fired_paths(&["src/a.rs".to_owned()]);
        let titles: Vec<&str> = nested.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(
            titles,
            ["star-dir", "rooted-star-dir", "deep-dir", "rooted-deep-dir"]
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn blocks_without_a_positive_path_glob_are_no_trigger_errors() {
        let tmp =
            std::env::temp_dir().join(format!("fp-guidance-empty-paths-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let cases: [&[&str]; 8] = [
            &["# comment"],
            &[""],
            &["   "],
            &["!src/keep.rs"],
            &["!*/"],
            &["!/*/"],
            &["!**/"],
            &["!/**/"],
        ];
        for paths in cases {
            let err = Rules::load(
                &crate::config::Guidance {
                    files: Vec::new(),
                    blocks: vec![blk("Empty path trigger", paths, false)],
                },
                &tmp,
            )
            .err()
            .unwrap()
            .to_string();
            assert!(err.contains("Empty path trigger"), "{err}");
            assert!(err.contains("no trigger"), "{err}");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn negated_globs_outside_the_repository_are_skipped() {
        let tmp = std::env::temp_dir().join(format!(
            "fp-guidance-confine-negated-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let compiled = rules(
            vec![
                blk("escape", &["!../x"], false),
                blk("rooted escape", &["!/../x"], false),
                blk("dot escape", &["!./../x"], false),
                blk("mixed", &["src/**", "!../x", "!src/keep.rs"], false),
            ],
            Vec::new(),
            &tmp,
        );
        let titles: Vec<String> = compiled
            .titles()
            .into_iter()
            .map(|(title, _)| title)
            .collect();
        assert_eq!(titles, ["mixed"]);
        assert!(compiled.fired_paths(&["src/a.rs".to_owned()]).len() == 1);
        assert!(compiled.fired_paths(&["src/keep.rs".to_owned()]).is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hint_lists_only_change_triggered_titles() {
        let fired = vec![
            Fired {
                title: "Paths".into(),
                text: "full".into(),
                always: false,
            },
            Fired {
                title: "Always".into(),
                text: "full".into(),
                always: true,
            },
        ];
        let hint = hint_text(&fired, "fp review --staged");
        assert!(hint.contains("Paths"), "{hint}");
        assert!(!hint.contains("Always"), "{hint}");
        assert!(hint.contains("fp review --staged"), "{hint}");
        assert!(hint_text(&fired[1..], "fp review --staged").is_empty());
    }
}

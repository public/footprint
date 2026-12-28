//! Duplicated functions: a renamed copy and a gapped copy are found, a near miss is not, in
//! each language fp reads.

use std::path::PathBuf;

use footprint::clones::{self, Params};
use footprint::walk::measure_all;

struct Case {
    ext: &'static str,
    original: &'static str,
    renamed: &'static str,
    gapped: &'static str,
    near_miss: &'static str,
}

const CASES: &[Case] = &[
    Case {
        ext: "py",
        original: r#"
def total(items, rate):
    result = 0
    for item in items:
        if item.price > 0 and item.qty > 0:
            line = item.price * item.qty
            result = result + line
        else:
            log.warn("bad item", item.name)
    if rate > 0:
        result = result + result * rate
    audit.record("total", result, len(items))
    return result
"#,
        renamed: r#"
def grand(rows, factor):
    acc = 1
    for row in rows:
        if row.price > 1 and row.qty > 2:
            part = row.price * row.qty
            acc = acc + part
        else:
            log.warn("skipped", row.name)
    if factor > 3:
        acc = acc + acc * factor
    audit.record("grand", acc, len(rows))
    return acc
"#,
        gapped: r#"
def total_plus(items, rate):
    result = 0
    for item in items:
        if item.price > 0 and item.qty > 0:
            line = item.price * item.qty
            cache.touch(item.sku)
            result = result + line
        else:
            log.warn("bad item", item.name)
    if rate > 0:
        result = result + result * rate
        metrics.count("rated")
    audit.record("total", result, len(items))
    return result
"#,
        near_miss: r#"
def names(users, limit):
    out = []
    for user in users:
        if user.active:
            out.append(user.name.strip().lower())
    seen = set(out)
    while len(seen) > limit:
        seen.pop()
    mailer.send("names", sorted(seen), limit, users.count())
    return out
"#,
    },
    Case {
        ext: "rs",
        original: r#"
fn total(items: &[Item], rate: f64) -> f64 {
    let mut result = 0.0;
    for item in items {
        if item.price > 0.0 && item.qty > 0 {
            let line = item.price * item.qty as f64;
            result += line;
        } else {
            log::warn!("bad item {}", item.name);
        }
    }
    if rate > 0.0 {
        result += result * rate;
    }
    audit::record("total", result, items.len());
    result
}
"#,
        renamed: r#"
fn grand(rows: &[Item], factor: f64) -> f64 {
    let mut acc = 1.0;
    for row in rows {
        if row.price > 1.0 && row.qty > 2 {
            let part = row.price * row.qty as f64;
            acc += part;
        } else {
            log::warn!("skipped {}", row.name);
        }
    }
    if factor > 3.0 {
        acc += acc * factor;
    }
    audit::record("grand", acc, rows.len());
    acc
}
"#,
        gapped: r#"
fn total_plus(items: &[Item], rate: f64) -> f64 {
    let mut result = 0.0;
    for item in items {
        if item.price > 0.0 && item.qty > 0 {
            let line = item.price * item.qty as f64;
            cache::touch(&item.sku);
            result += line;
        } else {
            log::warn!("bad item {}", item.name);
        }
    }
    if rate > 0.0 {
        result += result * rate;
        metrics::count("rated");
    }
    audit::record("total", result, items.len());
    result
}
"#,
        near_miss: r#"
fn names(users: &[User], limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    for user in users {
        if user.active {
            out.push(user.name.trim().to_lowercase());
        }
    }
    let mut seen: BTreeSet<String> = out.iter().cloned().collect();
    while seen.len() > limit {
        seen.pop_last();
    }
    mailer::send("names", &seen, limit, users.len());
    out
}
"#,
    },
    Case {
        ext: "ts",
        original: r#"
export function total(items: Item[], rate: number): number {
  let result = 0;
  for (const item of items) {
    if (item.price > 0 && item.qty > 0) {
      const line = item.price * item.qty;
      result = result + line;
    } else {
      log.warn("bad item", item.name);
    }
  }
  if (rate > 0) {
    result = result + result * rate;
  }
  audit.record("total", result, items.length);
  return result;
}
"#,
        renamed: r#"
export function grand(rows: Item[], factor: number): number {
  let acc = 1;
  for (const row of rows) {
    if (row.price > 1 && row.qty > 2) {
      const part = row.price * row.qty;
      acc = acc + part;
    } else {
      log.warn("skipped", row.name);
    }
  }
  if (factor > 3) {
    acc = acc + acc * factor;
  }
  audit.record("grand", acc, rows.length);
  return acc;
}
"#,
        gapped: r#"
export function totalPlus(items: Item[], rate: number): number {
  let result = 0;
  for (const item of items) {
    if (item.price > 0 && item.qty > 0) {
      const line = item.price * item.qty;
      cache.touch(item.sku);
      result = result + line;
    } else {
      log.warn("bad item", item.name);
    }
  }
  if (rate > 0) {
    result = result + result * rate;
    metrics.count("rated");
  }
  audit.record("total", result, items.length);
  return result;
}
"#,
        near_miss: r#"
export function names(users: User[], limit: number): string[] {
  const out: string[] = [];
  for (const user of users) {
    if (user.active) {
      out.push(user.name.trim().toLowerCase());
    }
  }
  const seen = new Set(out);
  while (seen.size > limit) {
    seen.delete(seen.values().next().value);
  }
  mailer.send("names", [...seen].sort(), limit, users.length);
  return out;
}
"#,
    },
    Case {
        ext: "js",
        original: r#"
function total(items, rate) {
  let result = 0;
  for (const item of items) {
    if (item.price > 0 && item.qty > 0) {
      const line = item.price * item.qty;
      result = result + line;
    } else {
      log.warn("bad item", item.name);
    }
  }
  if (rate > 0) {
    result = result + result * rate;
  }
  audit.record("total", result, items.length);
  return result;
}
"#,
        renamed: r#"
function grand(rows, factor) {
  let acc = 1;
  for (const row of rows) {
    if (row.price > 1 && row.qty > 2) {
      const part = row.price * row.qty;
      acc = acc + part;
    } else {
      log.warn("skipped", row.name);
    }
  }
  if (factor > 3) {
    acc = acc + acc * factor;
  }
  audit.record("grand", acc, rows.length);
  return acc;
}
"#,
        gapped: r#"
function totalPlus(items, rate) {
  let result = 0;
  for (const item of items) {
    if (item.price > 0 && item.qty > 0) {
      const line = item.price * item.qty;
      cache.touch(item.sku);
      result = result + line;
    } else {
      log.warn("bad item", item.name);
    }
  }
  if (rate > 0) {
    result = result + result * rate;
    metrics.count("rated");
  }
  audit.record("total", result, items.length);
  return result;
}
"#,
        near_miss: r#"
function names(users, limit) {
  const out = [];
  for (const user of users) {
    if (user.active) {
      out.push(user.name.trim().toLowerCase());
    }
  }
  const seen = new Set(out);
  while (seen.size > limit) {
    seen.delete(seen.values().next().value);
  }
  mailer.send("names", [...seen].sort(), limit, users.length);
  return out;
}
"#,
    },
    Case {
        ext: "go",
        original: r#"package p

func total(items []Item, rate float64) float64 {
	result := 0.0
	for _, item := range items {
		if item.Price > 0 && item.Qty > 0 {
			line := item.Price * float64(item.Qty)
			result = result + line
		} else {
			log.Warn("bad item", item.Name)
		}
	}
	if rate > 0 {
		result = result + result*rate
	}
	audit.Record("total", result, len(items))
	return result
}
"#,
        renamed: r#"package p

func grand(rows []Item, factor float64) float64 {
	acc := 1.0
	for _, row := range rows {
		if row.Price > 1 && row.Qty > 2 {
			part := row.Price * float64(row.Qty)
			acc = acc + part
		} else {
			log.Warn("skipped", row.Name)
		}
	}
	if factor > 3 {
		acc = acc + acc*factor
	}
	audit.Record("grand", acc, len(rows))
	return acc
}
"#,
        gapped: r#"package p

func totalPlus(items []Item, rate float64) float64 {
	result := 0.0
	for _, item := range items {
		if item.Price > 0 && item.Qty > 0 {
			line := item.Price * float64(item.Qty)
			cache.Touch(item.Sku)
			result = result + line
		} else {
			log.Warn("bad item", item.Name)
		}
	}
	if rate > 0 {
		result = result + result*rate
		metrics.Count("rated")
	}
	audit.Record("total", result, len(items))
	return result
}
"#,
        near_miss: r#"package p

func names(users []User, limit int) []string {
	var out []string
	for _, user := range users {
		if user.Active {
			out = append(out, strings.ToLower(strings.TrimSpace(user.Name)))
		}
	}
	seen := toSet(out)
	for len(seen) > limit {
		dropAny(seen)
	}
	mailer.Send("names", sortedKeys(seen), limit, users.Count())
	return out
}
"#,
    },
];

fn found(case: &Case) -> Vec<(String, Vec<String>)> {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("fp-clones-{}-{}", case.ext, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in [
        ("original", case.original),
        ("renamed", case.renamed),
        ("gapped", case.gapped),
        ("near", case.near_miss),
    ] {
        std::fs::write(dir.join(format!("{name}.{}", case.ext)), text).unwrap();
    }
    let (mut files, skipped) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    clones::find(&mut files, &Params::default());
    let _ = std::fs::remove_dir_all(&dir);
    let mut out = Vec::new();
    for f in &files {
        assert_eq!(f.parse_error, None, "{}", f.path);
        let stem = std::path::Path::new(&f.path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let mut with = Vec::new();
        for func in &f.functions {
            for c in &func.copies {
                with.push(
                    std::path::Path::new(&c.path)
                        .file_stem()
                        .unwrap()
                        .to_string_lossy()
                        .to_string(),
                );
            }
        }
        out.push((stem, with));
    }
    out
}

#[test]
fn renamed_and_gapped_copies_are_found_and_near_misses_are_not() {
    for case in CASES {
        let by = found(case);
        let copies = |n: &str| by.iter().find(|(s, _)| s == n).unwrap().1.clone();
        let original = copies("original");
        assert!(
            original.contains(&"renamed".to_string()),
            "{}: {original:?}",
            case.ext
        );
        assert!(
            original.contains(&"gapped".to_string()),
            "{}: {original:?}",
            case.ext
        );
        assert!(
            !original.contains(&"near".to_string()),
            "{}: {original:?}",
            case.ext
        );
        assert!(
            copies("near").is_empty(),
            "{}: {:?}",
            case.ext,
            copies("near")
        );
    }
}

#[test]
fn a_function_pasted_into_many_places_is_found_everywhere_in_one_group() {
    let dir: PathBuf = std::env::temp_dir().join(format!("fp-clones-many-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let py = &CASES[0];
    for i in 0..12 {
        let text = if i % 3 == 0 { py.renamed } else { py.original };
        let text = text.replace("def ", &format!("def f{i}_"));
        std::fs::write(dir.join(format!("copy{i}.py")), text).unwrap();
    }
    let (mut files, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let found = clones::find(&mut files, &Params::default());
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(found.groups.len(), 1);
    assert_eq!(found.groups[0].len(), 12);
    for f in &files {
        assert!(f.functions.iter().all(|g| g.copy_count == 11), "{}", f.path);
    }
}

const WIDE: &str = r#"def total(items, rate):
    result = 0
    for item in items:
        if item.price > 0 and item.qty > 0:
            line = item.price * item.qty
            result = result + line
            ledger.post(item.sku, line)
        else:
            log.warn("bad item", item.name)
            stats.skip(item.sku)
    if rate > 0:
        result = result + result * rate
        taxes.apply(result, rate)
    audit.record("total", result, len(items))
    notify.send(result, items)
    return result
"#;

const SHORT: &str = r#"def total(items):
    out = 0
    for item in items:
        if item.ok:
            out = out + item.price
            ledger.post(item.sku, out)
        else:
            log.warn("bad", item.name)
    audit.record("done", out, len(items))
    return out
"#;

/// Places where a copy may be edited: the identifier there gets the copy's number appended, so
/// no two copies share an edit.
const SITES: &[&str] = &[
    "log.warn",
    "taxes.apply",
    "audit.record",
    "stats.skip",
    "notify.send",
    "ledger.post",
    "item.name",
    "len",
    "item.sku",
];

/// `n` copies of `source`, each with `k` token edits of its own at places that differ from
/// copy to copy, and how many of the copies' `n * (n - 1)` copy entries `fp` lists and how many
/// groups it makes.
fn edited_copies(source: &str, n: usize, k: usize) -> (usize, usize, usize) {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("fp-clones-edited-{n}-{k}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..n {
        let mut text = source.replace("def total", &format!("def total{i}"));
        // k distinct sites, picked by a small generator seeded with the copy's number.
        let mut state = (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut left: Vec<&str> = SITES
            .iter()
            .copied()
            .filter(|s| source.contains(s))
            .collect();
        for _ in 0..k {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let site = left.remove((state % left.len() as u64) as usize);
            text = text.replacen(site, &format!("{site}{i}"), 1);
        }
        std::fs::write(dir.join(format!("c{i}.py")), text).unwrap();
    }
    for i in 0..30 {
        let text = format!(
            "def g{i}(a):\n    x = a.m{i}()\n    y = x.n{i}(a)\n    return y.o{i}(x, a, x.p{i})\n"
        );
        std::fs::write(dir.join(format!("f{i}.py")), text).unwrap();
    }
    let (mut files, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let found = clones::find(&mut files, &Params::default());
    let _ = std::fs::remove_dir_all(&dir);
    let mut copies = 0;
    for f in files
        .iter()
        .filter(|f| f.path.rsplit('/').next().unwrap().starts_with('c'))
    {
        assert_eq!(f.parse_error, None, "{}", f.path);
        copies += f.functions.iter().map(|g| g.copy_count).sum::<usize>();
    }
    (copies, n * (n - 1), found.groups.len())
}

#[test]
fn edited_copies_in_up_to_eight_places_are_found() {
    for (n, k) in [(6, 3), (8, 3)] {
        let (found, all, groups) = edited_copies(WIDE, n, k);
        assert_eq!((found, groups), (all, 1), "{n} copies, {k} edits each");
    }
}

/// The limit written on `Params::strong_share`: in more than 8 places the n-grams around an edit
/// are no longer rare, and what is shared depends on the length. The figures there are these.
#[test]
fn edited_copies_in_many_places_are_found_as_far_as_the_limit_allows() {
    // (source, copies, edits each, entries of the copies' n * (n - 1) found): the edits are
    // fixed, so the figures are exact; recall lost or gained shows here.
    for (source, n, k, found) in [
        (WIDE, 12, 1, 132),
        (WIDE, 12, 2, 112),
        (WIDE, 20, 1, 380),
        (WIDE, 20, 2, 4),
        (SHORT, 12, 1, 100),
    ] {
        let (got, all, _) = edited_copies(source, n, k);
        assert_eq!(got, found, "{n} copies, {k} edits: {got} of {all}");
    }
}

/// A measurement made without tokens for duplication is not served to a load that wants them.
#[test]
fn a_cache_filled_without_tokens_does_not_serve_a_load_with_clones() {
    use footprint::project::{Options, Project};
    use std::sync::Arc;
    let dir: PathBuf = std::env::temp_dir().join(format!("fp-clones-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.py"), CASES[0].original).unwrap();
    std::fs::write(dir.join("b.py"), CASES[0].renamed).unwrap();
    let cache = Arc::new(footprint::walk::Cache::default());
    let load = |clones: bool| {
        Project::load(
            std::slice::from_ref(&dir),
            &Options {
                history: false,
                agents_db: None,
                splits: false,
                clones,
                cache: Some(cache.clone()),
                ..Options::default()
            },
        )
        .unwrap()
    };
    let without = load(false);
    assert!(without.files.iter().all(|f| f.clone_tokens.is_empty()));
    assert!(without.files.iter().all(|f| !f.clones_run));
    let with = load(true);
    let again = load(false);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        with.files
            .iter()
            .all(|f| !f.clone_tokens.is_empty() && f.clones_run)
    );
    assert!(with.files.iter().any(|f| f.duplicated_lines > 0));
    assert!(again.files.iter().all(|f| f.clone_tokens.is_empty()));
}

/// Two copies of `body` in files with extension `ext`: the function with the most tokens in
/// each is the one listed as a copy (a nested function on the same rows doesn't take its place),
/// and it has all of the tokens of the outer one (`outer_at_least`).
fn same_rows(ext: &str, body: &str, outer_at_least: usize) {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("fp-clones-rows-{ext}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("a.{ext}")), body).unwrap();
    std::fs::write(
        dir.join(format!("b.{ext}")),
        body.replace("outer", "outer2"),
    )
    .unwrap();
    let (mut files, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    clones::find(&mut files, &Params::default());
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(files.len(), 2, "both files are measured");
    for f in &files {
        assert_eq!(f.parse_error, None, "{}", f.path);
        let outer = f
            .functions
            .iter()
            .find(|g| g.name.starts_with("outer") && g.compared_tokens > 0);
        let outer = outer.unwrap_or_else(|| panic!("{}: {:?}", f.path, f.functions));
        assert!(
            outer.compared_tokens >= outer_at_least,
            "{}: {} tokens",
            f.path,
            outer.compared_tokens
        );
        assert!(
            outer
                .copies
                .iter()
                .any(|c| c.function.starts_with("outer") && c.similarity > 0.99),
            "{}: {:?}",
            f.path,
            outer.copies
        );
    }
}

#[test]
fn functions_on_the_same_rows_keep_their_own_tokens() {
    // A one-line Python def holding a lambda (which has no function of its own).
    same_rows(
        "py",
        "def outer(xs): return sorted(xs, key=lambda v: (v.a.b(v.c) + v.d.e(v.f) * v.g.h(v.i) - v.j.k(v.l) + v.m.n(v.o) * v.p.q(v.r) - v.s.t(v.u), v.w.x(v.y) + v.z.aa(v.bb)))\n",
        60,
    );
    // A one-line Rust function with a large closure.
    same_rows(
        "rs",
        "fn outer(x: u64) -> u64 { let g = |v: u64| { let a = v.pow(2).min(9).max(1); let b = a.rotate_left(3).wrapping_add(v).saturating_sub(a); let c = b.leading_zeros().checked_add(a.trailing_zeros()).unwrap_or(0); a + b + u64::from(c) }; g(x) + g(x + 1) }\n",
        60,
    );
    // A curried arrow over several lines: both arrows start and end on the same rows.
    same_rows(
        "ts",
        "export const outer = (x: number) => (y: number) => {\n  const a = x.toFixed(2).padStart(9).trim();\n  const b = y.toFixed(3).padEnd(9).trim();\n  if (a.length > b.length && x > y) {\n    log.warn(a, b, x.toString(), y.toString());\n    return a.concat(b).toUpperCase().split(a).join(b);\n  }\n  audit.record(a, b, x + y, x - y, x * y);\n  return b.concat(a).toLowerCase().split(b).join(a);\n};\n",
        60,
    );
}

/// Functions side by side on one row each keep their own tokens: the same file twice (after a
/// comment line, so that it isn't read as minified). In each file `listed` are the functions that
/// have tokens, in order of their tokens' length, shortest first, each with a copy of its own
/// name in the other file; the rest have none.
fn siblings_in(ext: &str, body: &str, listed: &[&str], unlisted: &[&str]) {
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "fp-clones-siblings-{ext}-{}-{}",
        std::process::id(),
        listed.join("-")
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!("// siblings\n{body}");
    std::fs::write(dir.join(format!("a.{ext}")), &text).unwrap();
    std::fs::write(dir.join(format!("b.{ext}")), &text).unwrap();
    let (mut files, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    clones::find(&mut files, &Params::default());
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(files.len(), 2, "both files are measured");
    for f in &files {
        assert_eq!(f.parse_error, None, "{}", f.path);
        let mut sizes = Vec::new();
        for name in listed {
            let g = f.functions.iter().find(|g| g.name.ends_with(name)).unwrap();
            let own: Vec<&str> = g.copies.iter().map(|c| c.function.as_str()).collect();
            assert_eq!(own.len(), 1, "{name} in {}: {own:?}", f.path);
            assert!(own[0].ends_with(name), "{name} in {}: {own:?}", f.path);
            sizes.push(g.compared_tokens);
        }
        // Each function's own tokens: the later ones are the longer, so a swap shows.
        assert!(sizes.iter().all(|&n| n >= 50), "{sizes:?}");
        assert!(sizes.windows(2).all(|w| w[0] < w[1]), "{sizes:?}");
        for name in unlisted {
            let g = f.functions.iter().find(|g| g.name.ends_with(name)).unwrap();
            assert_eq!(g.compared_tokens, 0, "{name} in {}", f.path);
        }
    }
}

fn siblings(body: &str, listed: &[&str], unlisted: &[&str]) {
    siblings_in("rs", body, listed, unlisted);
}

#[test]
fn a_small_and_a_big_function_on_one_row_keep_their_own_tokens() {
    // `small` is under the floor, `big` over it; `big` has no copy of `small`'s tokens.
    siblings(
        "fn small(x: u64) -> u64 { x + 1 } fn big(v: &[u64]) -> u64 { let mut t = 0; for a in v.iter() { if a.is_power_of_two() && a.count_ones() > 0 { t += a.pow(2).min(9).max(1); } else { t = t.saturating_sub(a.rotate_left(3)).wrapping_add(a.leading_zeros() as u64); } } audit::record(\"total\", t, v.len()); t }\n",
        &["big"],
        &["small"],
    );
}

#[test]
fn two_big_functions_on_one_row_the_second_longer_keep_their_own_tokens() {
    siblings(
        "fn first(v: &[u64]) -> u64 { let mut t = 0; for a in v.iter() { if a.is_power_of_two() && a.count_ones() > 0 { t += a.pow(2).min(9).max(1); } else { t = t.saturating_sub(a.rotate_left(3)); } } audit::record(\"first\", t, v.len()); t } fn second(w: &[String]) -> usize { let mut n = 0; for s in w.iter() { if s.starts_with(\"x\") && s.len() > 3 { n += s.trim().to_lowercase().split(',').count(); } else { n = n.saturating_add(s.chars().filter(|c| c.is_ascii()).count()); } if n > 1000 { log::warn!(\"big {}\", n); break; } } stats::record(\"second\", n, w.len(), w.is_empty()); n }\n",
        &["first", "second"],
        &[],
    );
}

#[test]
fn one_line_js_function_siblings_keep_their_own_tokens() {
    let body = "function first(v) { let t = 0; for (const a of v) { if (a.ok && a.n > 3) { t += a.n.toFixed(2).length; } else { t = Math.max(t, a.m.toString().length); } } audit.record(\"first\", t, v.length); return t; } function second(w) { let n = 0; for (const s of w) { if (s.startsWith(\"x\") && s.length > 3) { n += s.trim().toLowerCase().split(\",\").length; } else { n = Math.min(n, s.codePointAt(0)); } if (n > 1000) { log.warn(\"big\", n); break; } } stats.record(\"second\", n, w.length, w.isEmpty); return n; }\n";
    siblings_in("js", body, &["first", "second"], &[]);
}

/// A one-line class with a static block and a method: the tokeniser's entries and the
/// functions fp lists agree, so each keeps its own tokens (the method is the longer).
#[test]
fn a_class_static_block_and_a_method_on_one_row_keep_their_own_tokens() {
    let body = "class K { static { let t = 0; for (const a of init()) { if (a.ok && a.n > 3) { t += a.n.toFixed(2).length; } else { t = Math.max(t, a.m.toString().length); } } audit.record(\"init\", t, a.length); K.total = t; } run(w) { let n = 0; for (const s of w) { if (s.startsWith(\"x\") && s.length > 3) { n += s.trim().toLowerCase().split(\",\").length; } else { n = Math.min(n, s.codePointAt(0)); } if (n > 1000) { log.warn(\"big\", n); break; } } stats.record(\"run\", n, w.length, w.isEmpty); return n; } }\n";
    siblings_in("js", body, &["static-init>", "run"], &[]);
}

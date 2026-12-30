//! Small repeated rules: an expression written in two functions is found in each language fp
//! reads, whatever the names of its locals and the route to its fields; what isn't a rule
//! (statements, bare calls, locals only, short expressions) is not found.

use std::path::PathBuf;

use footprint::measure::FileMetrics;
use footprint::repeats::{self, Params, Repeats};
use footprint::walk::measure_all;

/// Measures the files (name, text) in a fresh directory and looks for repeated rules. Asserts
/// that every file was measured and parsed: a one-line fixture may be skipped as machine-written.
fn run(tag: &str, files: &[(&str, &str)]) -> (Vec<FileMetrics>, Repeats) {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("fp-repeats-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let (mut measured, skipped) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(measured.len(), files.len(), "every file is measured");
    for f in &measured {
        assert_eq!(f.parse_error, None, "{}", f.path);
    }
    let found = repeats::find(&mut measured, &Params::default());
    (measured, found)
}

/// The functions of the group that holds `text`'s line `needle` in some file: sorted names.
fn names(files: &[FileMetrics], found: &Repeats) -> Vec<Vec<String>> {
    found
        .groups
        .iter()
        .map(|g| {
            let mut v: Vec<String> = g
                .occurrences
                .iter()
                .map(|o| {
                    files[o.file as usize].functions[o.function as usize]
                        .name
                        .clone()
                })
                .collect();
            v.sort();
            v.dedup();
            v
        })
        .collect()
}

/// One rule, written in two functions of two files with other local names and another route to
/// the same fields; and a third function that has none of it.
struct Case {
    ext: &'static str,
    a: &'static str,
    b: &'static str,
}

const CASES: &[Case] = &[
    Case {
        ext: "py",
        a: "def line_total(self):\n    return rnd(self.unit_price * self.quantity)\n",
        b: "def invoice_sum(items):\n    s = 0\n    for li in items:\n        s += rnd(li.item.unit_price * li.quantity)\n    return s\n",
    },
    Case {
        ext: "rs",
        a: "fn line_total(&self) -> i64 {\n    round(self.unit_price * self.quantity)\n}\n",
        b: "fn invoice_sum(items: &[Line]) -> i64 {\n    let mut s = 0;\n    for li in items {\n        s += round(li.item.unit_price * li.quantity);\n    }\n    s\n}\n",
    },
    Case {
        ext: "ts",
        a: "function lineTotal(): number {\n  return round(this.unitPrice * this.quantity);\n}\n",
        b: "function invoiceSum(items: Line[]): number {\n  let s = 0;\n  for (const li of items) {\n    s += round(li.item.unitPrice * li.quantity);\n  }\n  return s;\n}\n",
    },
    Case {
        ext: "js",
        a: "function lineTotal() {\n  return round(this.unitPrice * this.quantity);\n}\n",
        b: "function invoiceSum(items) {\n  let s = 0;\n  for (const li of items) {\n    s += round(li.item.unitPrice * li.quantity);\n  }\n  return s;\n}\n",
    },
    Case {
        ext: "go",
        a: "package a\n\nfunc lineTotal(l Line) int {\n\treturn round(l.UnitPrice * l.Quantity)\n}\n",
        b: "package b\n\nfunc invoiceSum(items []Line) int {\n\ts := 0\n\tfor _, li := range items {\n\t\ts += round(li.Item.UnitPrice * li.Quantity)\n\t}\n\treturn s\n}\n",
    },
];

#[test]
fn a_rule_written_twice_is_found_in_each_language() {
    for c in CASES {
        let (files, found) = run(
            c.ext,
            &[
                (&format!("a.{}", c.ext), c.a),
                (&format!("b.{}", c.ext), c.b),
            ],
        );
        assert_eq!(found.groups.len(), 1, "{}: {:?}", c.ext, found.groups);
        let g = &found.groups[0];
        assert_eq!(g.functions, 2, "{}", c.ext);
        assert_eq!(names(&files, &found)[0].len(), 2, "{}", c.ext);
        // Each file reports its own place, with the rule's lines.
        for f in &files {
            assert_eq!(f.repeated_rules, Some(1), "{}: {}", c.ext, f.path);
            assert_eq!(f.repeats.len(), 1, "{}", f.path);
            assert!(f.repeats_run && f.rule_lines >= Some(1));
        }
    }
}

/// Code in two languages can't share one function, so it is not one repeated rule. TypeScript
/// and JavaScript can, and count as one language.
#[test]
fn a_rule_is_repeated_only_within_one_language() {
    let py = "def total(self):\n    return round(self.price * self.quantity)\n";
    let py2 = "def other(line):\n    return round(line.price * line.quantity)\n";
    let rs = "fn total(&self) -> i64 {\n    round(self.price * self.quantity)\n}\n";
    let rs2 = "fn other(line: &Line) -> i64 {\n    round(line.price * line.quantity)\n}\n";

    let (files, found) = run("cross", &[("a.py", py), ("b.rs", rs)]);
    assert!(found.groups.is_empty(), "{:?}", found.groups);
    assert!(files.iter().all(|f| f.repeated_rules == Some(0)));

    // One group in each language, with the same pattern.
    let (_, found) = run(
        "both",
        &[("a.py", py), ("b.py", py2), ("c.rs", rs), ("d.rs", rs2)],
    );
    assert_eq!(found.groups.len(), 2, "{:?}", found.groups);
    assert!(found.groups.iter().all(|g| g.functions == 2));
    assert_eq!(found.groups[0].pattern, found.groups[1].pattern);

    let ts = "function total(): number {\n  return round(this.price * this.quantity);\n}\n";
    let js = "function other(line) {\n  return round(line.price * line.quantity);\n}\n";
    let (_, found) = run("scripts", &[("a.ts", ts), ("b.js", js)]);
    assert_eq!(found.groups.len(), 1, "{:?}", found.groups);
    assert_eq!(found.groups[0].functions, 2);
}

#[test]
fn what_is_not_a_rule_is_not_found() {
    let cases: &[(&str, &str, &str)] = &[
        // Validation boilerplate: a statement, not an expression.
        (
            "boiler",
            "def a(x):\n    if not x.name:\n        raise ValueError('name is empty')\n    return x\n",
            "def b(y):\n    if not y.name:\n        raise ValueError('name is empty')\n    return y\n",
        ),
        // A chain of calls: no operator.
        (
            "chain",
            "def a(s):\n    return s.strip().upper().replace('a', 'b')\n",
            "def b(t):\n    return t.strip().upper().replace('a', 'b')\n",
        ),
        // Locals and literals only: nothing named in it.
        (
            "locals",
            "def a(x, y, z):\n    return (x * y + z) * (x - y) + z * 2\n",
            "def b(p, q, r):\n    return (p * q + r) * (p - q) + r * 2\n",
        ),
        // Called names differ: another rule.
        (
            "names",
            "def a(self):\n    return floor(self.price) + self.tax\n",
            "def b(self):\n    return ceil(self.price) + self.tax\n",
        ),
        // Too short: a name and a constant (3 nodes).
        (
            "short",
            "def a(x):\n    return x > LIMIT\n",
            "def b(y):\n    return y > LIMIT\n",
        ),
    ];
    for (tag, a, b) in cases {
        let (_, found) = run(tag, &[("a.py", a), ("b.py", b)]);
        assert!(found.groups.is_empty(), "{tag}: {:?}", found.groups);
    }
}

#[test]
fn a_rule_in_one_function_twice_is_not_repeated() {
    let (_, found) = run(
        "once",
        &[(
            "a.py",
            "def a(self):\n    x = rnd(self.price * self.qty)\n    y = rnd(self.price * self.qty)\n    return x + y\n",
        )],
    );
    assert!(found.groups.is_empty());
}

#[test]
fn another_route_to_the_same_field_and_a_private_hop_is_the_same_rule() {
    // `self._cp.percent_off` and `self.percent_off` are the same value reached two ways.
    let (_, found) = run(
        "route",
        &[
            (
                "a.py",
                "def a(self, amt):\n    return rnd(amt * self._cp.percent_off / HUNDRED)\n",
            ),
            (
                "b.py",
                "def b(self, amount):\n    return rnd(amount * self.percent_off / HUNDRED)\n",
            ),
            // A different field is another rule.
            (
                "c.py",
                "def c(self, amount):\n    return rnd(amount * self.amount_off / HUNDRED)\n",
            ),
        ],
    );
    assert_eq!(found.groups.len(), 1, "{:?}", found.groups);
    assert_eq!(found.groups[0].functions, 2);
}

#[test]
fn a_rule_inside_a_larger_repeated_rule_is_reported_only_where_it_stands_alone() {
    let both = "def a(x):\n    return rnd(x.price * x.qty) + fee(x.kind, MIN_FEE)\n";
    let both2 = "def b(y):\n    return rnd(y.price * y.qty) + fee(y.kind, MIN_FEE)\n";
    let inner = "def c(z):\n    return rnd(z.price * z.qty)\n";
    // Two functions hold the larger rule, and the smaller only inside it: one group.
    let (_, found) = run("covered", &[("a.py", both), ("b.py", both2)]);
    assert_eq!(found.groups.len(), 1, "{:?}", found.groups);
    assert!(found.groups[0].nodes > 9);
    // A third function holds the smaller rule alone: both are groups, the smaller in 3.
    let (_, found) = run("alone", &[("a.py", both), ("b.py", both2), ("c.py", inner)]);
    let mut functions: Vec<usize> = found.groups.iter().map(|g| g.functions).collect();
    functions.sort_unstable();
    assert_eq!(functions, vec![2, 3], "{:?}", found.groups);
}

#[test]
fn a_rule_in_two_different_larger_rules_stays() {
    // The same smaller rule inside P (in a and b) and inside Q (in c and d): one rule in four
    // places, which neither P nor Q shows.
    let p1 = "def a(x):\n    return rnd(x.price * x.qty) + fee(x.kind, MIN_FEE)\n";
    let p2 = "def b(y):\n    return rnd(y.price * y.qty) + fee(y.kind, MIN_FEE)\n";
    let q1 = "def c(z):\n    return rnd(z.price * z.qty) - discount(z.kind, MIN_DISCOUNT)\n";
    let q2 = "def d(w):\n    return rnd(w.price * w.qty) - discount(w.kind, MIN_DISCOUNT)\n";
    let (_, found) = run(
        "two-parents",
        &[("a.py", p1), ("b.py", p2), ("c.py", q1), ("d.py", q2)],
    );
    let mut functions: Vec<usize> = found.groups.iter().map(|g| g.functions).collect();
    functions.sort_unstable();
    assert_eq!(functions, vec![2, 2, 4], "{:?}", found.groups);
}

#[test]
fn a_rule_after_a_part_that_is_no_expression_is_found() {
    // The list comes first and is not an expression all the way down (a comprehension holds a
    // statement-like clause); the comparison after it is still a rule, in either order.
    let a = "def a(x, y, z):\n    return f([i for i in x], x.qty * y.PRICE > z.LIMIT)\n";
    let b = "def b(p, y, r):\n    return g([k for k in p], p.qty * y.PRICE > r.LIMIT)\n";
    let (_, found) = run("lost", &[("a.py", a), ("b.py", b)]);
    assert_eq!(found.groups.len(), 1, "{:?}", found.groups);
    assert_eq!(found.groups[0].functions, 2);
}

#[test]
fn a_reference_a_question_mark_and_an_await_are_part_of_the_expression() {
    let a = "fn a(x: &Line) -> Option<i64> {\n    Some(round(&x.unit_price * x.quantity?))\n}\n";
    let b = "fn b(l: &Line) -> Option<i64> {\n    Some(round(&l.unit_price * l.quantity?))\n}\n";
    let (_, found) = run("rustref", &[("a.rs", a), ("b.rs", b)]);
    assert_eq!(found.groups.len(), 1, "{:?}", found.groups);
    let a = "async fn a(x: &Line) -> i64 {\n    round(x.unit_price * x.quantity.await)\n}\n";
    let b = "async fn b(l: &Line) -> i64 {\n    round(l.unit_price * l.quantity.await)\n}\n";
    let (_, found) = run("rustawait", &[("a.rs", a), ("b.rs", b)]);
    assert_eq!(found.groups.len(), 1, "{:?}", found.groups);
}

#[test]
fn a_measured_zero_is_written_and_a_detector_that_did_not_run_is_left_out() {
    // Two files with no rule in common: measured, and 0.
    let (files, found) = run(
        "zero",
        &[
            ("a.py", "def a(x):\n    return x.size + 1\n"),
            ("b.py", "def b(y):\n    return y.length * 2\n"),
        ],
    );
    assert!(found.groups.is_empty());
    for f in &files {
        let json = serde_json::to_value(f).unwrap();
        assert_eq!(json["repeated_rules"], 0, "{}", f.path);
        assert_eq!(json["rule_lines"], 0, "{}", f.path);
    }
    // Not run: the fields are not there.
    let dir: PathBuf =
        std::env::temp_dir().join(format!("fp-repeats-notrun-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.py"), "def a(x):\n    return x.size + 1\n").unwrap();
    let (measured, _) = measure_all(
        std::slice::from_ref(&dir),
        &[],
        &footprint::testcode::TestRules::default(),
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let json = serde_json::to_value(&measured[0]).unwrap();
    assert!(json.get("repeated_rules").is_none() && json.get("rule_lines").is_none());
}

/// A positive control for the idiom tables: `cookie.name == name` is in 5 of the 6 Python projects
/// the table was built from, so a group of it is weighted; the project's own rule
/// (`rnd(N.unit_price * N.quantity)`) is in none. (The weight is of the group's own pattern, the
/// largest that repeats: a larger repeated expression is weighted by its own hash.)
#[test]
fn a_known_idiom_is_weighted_and_a_rule_of_the_project_is_not() {
    let a = "def a(jar, name):\n    for cookie in jar:\n        if cookie.name == name:\n            return cookie\n";
    let b = "def b(items, key):\n    for cookie in items:\n        if cookie.name == key:\n            return 1\n";
    let (_, found) = run("idiom", &[("a.py", a), ("b.py", b)]);
    assert_eq!(found.groups.len(), 1, "{:?}", found.groups);
    assert!(found.groups[0].projects > Some(0), "{:?}", found.groups);
    let (_, own) = run("own", &[("a.py", CASES[0].a), ("b.py", CASES[0].b)]);
    assert_eq!(own.groups[0].projects, Some(0));
}

#[test]
fn two_rules_side_by_side_are_not_parent_and_child() {
    // R and K stand next to each other as arguments, in two functions; the rest of the call
    // differs, so only R and K repeat. Neither is part of the other.
    let a = "def a(x, y):\n    return f(x.price * x.qty, x.weight * x.rate, g(y.kind))\n";
    let b = "def b(p, q):\n    return f(p.price * p.qty, p.weight * p.rate, h(q.kind))\n";
    let (_, found) = run("siblings", &[("a.py", a), ("b.py", b)]);
    let mut functions: Vec<usize> = found.groups.iter().map(|g| g.functions).collect();
    functions.sort_unstable();
    assert_eq!(functions, vec![2, 2], "{:?}", found.groups);
    // The same with a part that is no expression between them.
    let a = "def a(x, y):\n    return f(x.price * x.qty, [i for i in y], x.weight * x.rate, g(y.kind))\n";
    let b = "def b(p, q):\n    return f(p.price * p.qty, [i for i in q], p.weight * p.rate, h(q.kind))\n";
    let (_, found) = run("siblings-failed", &[("a.py", a), ("b.py", b)]);
    let mut functions: Vec<usize> = found.groups.iter().map(|g| g.functions).collect();
    functions.sort_unstable();
    assert_eq!(functions, vec![2, 2], "{:?}", found.groups);
}

#[test]
fn test_code_is_left_out() {
    let a = "def a(self):\n    return rnd(self.unit_price * self.quantity)\n";
    let (_, found) = run("tests", &[("test_a.py", a), ("test_b.py", a)]);
    assert!(found.groups.is_empty());
}

/// A load that doesn't read the result finds nothing, and neither does one from a cache that
/// was filled without looking.
#[test]
fn it_is_off_where_the_clones_are_and_a_cache_filled_without_does_not_serve_it() {
    use footprint::project::{Options, Project};
    use std::sync::Arc;
    let dir: PathBuf =
        std::env::temp_dir().join(format!("fp-repeats-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.py"), CASES[0].a).unwrap();
    std::fs::write(dir.join("b.py"), CASES[0].b).unwrap();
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
    let with = load(true);
    let again = load(false);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(without.files.len(), 2);
    assert!(without.repeats.groups.is_empty());
    assert!(
        without
            .files
            .iter()
            .all(|f| !f.repeats_run && f.repeats.is_empty())
    );
    assert!(without.overview().overall.repeat_groups.is_none());
    assert_eq!(with.repeats.groups.len(), 1);
    assert_eq!(with.overview().overall.repeat_groups, Some(1));
    assert!(
        with.files
            .iter()
            .all(|f| f.repeats_run && f.repeated_rules == Some(1))
    );
    assert!(again.repeats.groups.is_empty());
    assert!(again.files.iter().all(|f| f.clone_tokens.is_empty()));
}

/// The patterns of the idiom tables are stable: the same rule hashes the same in another
/// project, and the table's version is the code's.
#[test]
fn a_pattern_is_the_same_in_another_project_and_tables_match_the_hash_version() {
    let (_, one) = run("p1", &[("a.py", CASES[0].a), ("b.py", CASES[0].b)]);
    let other = "def other(rows):\n    return [rnd(r.unit_price * r.quantity) for r in rows]\n";
    let (_, two) = run("p2", &[("a.py", other), ("b.py", CASES[0].a)]);
    assert_eq!(one.groups[0].pattern, two.groups[0].pattern);
    for language in ["python", "rust", "typescript", "go"] {
        let path = format!(
            "{}/src/repeats/idioms/{language}.txt",
            env!("CARGO_MANIFEST_DIR")
        );
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let header = text.lines().next().unwrap();
        assert!(
            header.starts_with(&format!("# version {} ", repeats::HASH_VERSION)),
            "{path}: {header}: build it again with scripts/repeats/idioms"
        );
    }
}

/// `x?.price` is the same rule as `x.price`, allowing for a missing value (TypeScript).
#[test]
fn an_optional_chain_is_the_same_rule_as_the_plain_access() {
    let a = "function a(x: Line, y: Cap) {\n  return round(x.price * x.qty) > y.limit;\n}\n";
    let b = "function b(p: Line, q: Cap) {\n  return round(p?.price * p?.qty) > q?.limit;\n}\n";
    let (_, found) = run("tsopt", &[("a.ts", a), ("b.ts", b)]);
    assert_eq!(found.groups.len(), 1, "{:?}", found.groups);
}

/// One hash can carry different raw node counts (a local is 1 node, a collapsed private path 3):
/// the group keeps the smallest whatever the order of the files.
#[test]
fn a_group_keeps_the_smallest_node_count_whatever_the_file_order() {
    let a = "def a(x, y):\n    return x.size > y.limit and y.ok\n";
    let b = "def b(p, q):\n    return p._hidden.size > q.limit and q.ok\n";
    let (_, ab) = run("nodes-ab", &[("a.py", a), ("b.py", b)]);
    let (_, ba) = run("nodes-ba", &[("a.py", b), ("b.py", a)]);
    assert_eq!(ab.groups.len(), 1, "{:?}", ab.groups);
    assert_eq!(ba.groups.len(), 1, "{:?}", ba.groups);
    assert_eq!(ab.groups[0].nodes, ba.groups[0].nodes);
    let pure = run(
        "nodes-aa",
        &[("a.py", a), ("b.py", a.replace("def a", "def c").as_str())],
    )
    .1;
    assert_eq!(ab.groups[0].nodes, pure.groups[0].nodes);
}

/// The detector ran but had no file to look at: 0 groups, not absent.
#[test]
fn a_detector_that_ran_on_no_file_gives_zero_overall() {
    use footprint::project::{Options, Project};
    let dir: PathBuf =
        std::env::temp_dir().join(format!("fp-repeats-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let load = |clones: bool| {
        Project::load(
            std::slice::from_ref(&dir),
            &Options {
                history: false,
                agents_db: None,
                splits: false,
                clones,
                ..Options::default()
            },
        )
        .unwrap()
    };
    let ran = load(true).overview().overall;
    let not = load(false).overview().overall;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(ran.repeat_groups, Some(0));
    assert_eq!(ran.rule_lines, Some(0));
    assert_eq!(not.repeat_groups, None);
    assert_eq!(not.rule_lines, None);
}

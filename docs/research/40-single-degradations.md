# Single-degradation comparison

Source: `clean-vs-messy` 2026-12-17, upstream revision `a06816e54741f525870b068db22b4e3ee1e3ea80`
(Apache-2.0). Each constructed tree starts separately from the
manifest-verified large clean invoicing app. The original messy tree is the
untouched pinned upstream tree. `scripts/single-degradations/` contains the
five text-only generators and their synthetic guard tests; they require an
unpacked source package and refuse an input that does not match the manifest in
that package, or an existing output. The generators do not independently pin
that manifest's hash: changing both source and manifest can pass their guard.
The five synthetic guard tests are not run by CI. The measurements below
describe this dataset, not general detector accuracy.
The source trees and checks are untrusted and were executed only in isolated
no-network, no-credentials, no-volume children; static measurement does not
execute them. No agent runs were performed.

| tree | largest file tokens | functions cyclomatic >=10 | weighted short-name uses | function clones lines/groups/functions | expression groups/lines/functions | dead items | cycles |
|---|---:|---:|---:|---:|---:|---:|---:|
| clean | 4,557 | 13 | 311/20,375 | 403/16/39 | 81/210/167 | 0 | 2 |
| dead | 4,557 | 13 | 311/20,400 | 403/16/39 | 81/210/167 | 3 | 2 |
| flat | 25,808 | 13 | 311/20,438 | 403/16/39 | 81/210/167 | 0 | 1 |
| god | 4,557 | 16 | 311/20,526 | 361/14/35 | 79/206/166 | 0 | 2 |
| bad names | 4,557 | 13 | 2,024/20,375 | 403/16/39 | 81/210/167 | 0 | 2 |
| duplication | 4,557 | 13 | 311/20,530 | 398/16/40 | 81/210/167 | 0 | 2 |
| messy original | 25,116 | 21 | 790/21,149 | 630/15/39 | 101/304/190 | 10 | 1 |

The `>=10` column is the check script's cyclomatic-complexity threshold,
not a literal count of ten branch statements. The short-name measure is an
exploratory lexical proxy, not a finding. The dead
variant's three added helpers were all high confidence; the original messy
variant had nine high and one medium. The aggregate clone measures obscure
opposing changes: the function detector found all four tax-rule functions,
while other matches disappeared; expression counts tied. See the
[rule-by-rule trace](46-duplication-trace.md) for the other rules and the
limits of this observation. The module move also reduced measured cycles, and the god
transformation reduced measured clones; these are coupled effects, not gains
in quality. Full fp output appears in `evidence/*-fp-check.txt` of the pinned package.
Each pair was measured by `scripts/clean-messy/check CLEAN VARIANT --size large
--fp FP` from the version with the scope-weighted name measure; this parses
source only. The dead variant was rechecked with that newer measure, because
its earlier check used the old main-name metric.

The five derived trees retain all 85 visible test files byte-for-byte; isolated
runs passed 1,587 visible tests per tree. API, fuzz and 12-entry probe outputs
matched clean after only documented normalization. Flat relocates class module
paths, so its raw API output differs; comparisons normalize those paths and
process-specific addresses. For the other trees only process-specific addresses
are normalized. Some evidence result fields say `api-raw-identical` for god,
bad names and duplication even though raw output differs in process addresses;
the normalized comparison is the supported claim. Each central R1/R2/R3 mutation affected exactly its four
expected entry-point probes; for duplication, all 12 copies were mutated
individually and each affected only its corresponding probe. Five historical
hidden tasks were red before, green after applying the corresponding correct
patch to a clean copy and regenerating each tree. The packaged evidence retains
regeneration records for four variants, but not the dead variant; it also does
not retain the five variant-specific harness programs. This limits independent
verification from the package alone. These checks do not establish equivalence
of all behavior or of future patches.

The flat tree combines modules (including a renamed private collision), strips
the original module docstrings, moves classes and changes import relationships.
The duplication generator deletes docstrings saying each rule lives in one
place. These text changes matter for later agent studies. The god tree moves uniquely called
helpers into workflows and uses dispatchers and lazy imports; internal
call/dependency and monkeypatch semantics change. The bad-name tree renames 519
selected locals in 55 modules, without renaming parameters or public names.
The dead variant adds three helpers; one repeats positive validation. The
duplication tree makes four independently mutable copies of each of three
rules, but retains the original generic rule as the first copy for other public
callers and factors shared behavior through private helpers. Regenerating after
a clean patch propagates patched expressions to the extra copies; applying the
clean patch directly to the already-generated duplication tree is not
necessarily equivalent. Both details qualify the hidden-test result. After the
recorded checks, an attribution cleanup removed an optional docstring rewrite
that was inactive on the pristine input; regenerating that input remained
byte-identical to the measured duplication tree. On a patched input containing
the alternative docstring, the current generator leaves that prose intact; the
historical hidden-task checks were not rerun after this cleanup.

The pristine original messy tree cannot import on Python 3.11: `Catalog.add_bundle`
references `Bundle` before its definition in an evaluated annotation. Static
metrics above are from that untouched original. A first compatibility copy,
quoting only that annotation, **also failed to import** at the next `Bundle`
annotation. A separate second patch quotes ten annotations (three in models,
seven in orders); an AST comparison found no other syntax-tree change. It is
not applied to the pristine tree, the five constructed variants or the static
measurements. Quoting changes annotation introspection, including some exported
signature strings; a read-only audit found no affected dataclass fields or
annotation readers in the tests and tasks.

In isolated checks of the ten-annotation compatibility copy, both clean and
compatibility trees passed 1,587 visible tests; fuzz and probe outputs matched;
all 12 mutation cases printed OK and the five historical hidden tasks were red
before, green after their pinned patches. Two checks remained marked failed in
the original results: the mutation-count checker expected two spaces but the
mutation tool printed three (the raw output contains 12 OK, no FAIL and ALL
OK), and raw API equality found three real differences. `overdue_renewals`,
`renewal_invoices` and `suspend_overdue` annotate the `ledger` parameter as
`object` in the original messy source and as `'Ledger'` in clean; those
pre-existing differences are not caused by the compatibility patch. Thus this
is accepted for the measured behavioral checks, **not** identical API
introspection or a claim that the untouched original executes.

The package retains both runs' reported results, the separate ten-annotation
patch, the annotation audit and output hashes; the ten-annotation patch has
SHA-256 `dbc266ca17b0b59293e61a9914afdab9def877752c5cd59a75a3aa3d2c48b8ab`
and the small evidence bundle `evidence/single-messy-compat-check.tar.xz` has
SHA-256 `c3b0a324e78d7817f8bcc98af157cae4338c0b8ce150c6dd2aa2f4ff77034f27`.
The complete raw evidence is pinned separately as `single-degradations-evidence`
2026-12-29, SHA-256
`c62e9efd8a03542b9c19e769983b9cb64ebab953a96eb9a2ca736b612ca03808`.
The `single-degradations` 2026-12-29 package archive has SHA-256
`a3de60dfb09596f01a1e19b3b3f071b0a48c44a1761956b39cf0bb911a59ed7a`.

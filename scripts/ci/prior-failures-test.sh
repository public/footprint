#!/bin/sh
# CI test step: run the tests earlier runs of this job failed first, then the rest.
#   MF_PRIOR_FAILURES  JSON Lines file of earlier failures (unset or empty: plain suite)
#   MF_BISECT=1        stop after the named tests if any still fail (else run the rest)
#   CARGO              cargo to run (tests substitute a fake)
set -u
CARGO=${CARGO:-cargo}
FLAGS=${CARGO_FLAGS:---offline --locked}

# One JSON line on stdin -> the failed test's name: microforge's "name" field (the JUnit
# testcase name, e.g. "ci::tests::a_test"). "classname", "file" and "line" are ignored: libtest's
# --exact finds the name in any test binary.
parse_line() {
  sed -n 's/.*"name" *: *"\([^"]*\)".*/\1/p' | head -n 1
}

# A test name -> the cargo test arguments that select exactly it, in any binary.
# (`cargo test -- --exact NAME` matches the full module path libtest prints.)
filter_args() {
  printf '%s\n' "$1"
}

names=
if [ -n "${MF_PRIOR_FAILURES:-}" ] && [ -s "$MF_PRIOR_FAILURES" ]; then
  names=$(while IFS= read -r line || [ -n "$line" ]; do
    printf '%s\n' "$line" | parse_line
  done <"$MF_PRIOR_FAILURES" | sort -u)
fi

if [ -z "$names" ]; then
  exec $CARGO test $FLAGS --no-fail-fast
fi

status=0
first=
skip=
for n in $names; do
  first="$first $(filter_args "$n")"
  skip="$skip --skip $(filter_args "$n")"
done

echo "prior failures first:$first"
# shellcheck disable=SC2086
$CARGO test $FLAGS --no-fail-fast -- --exact $first || status=1

# A bisect retest whose named tests still fail stops here, failing; if they all passed it runs
# the full suite. Any other run goes on to the rest and reports every failure.
if [ "${MF_BISECT:-}" = 1 ] && [ "$status" -ne 0 ]; then
  echo "MF_BISECT=1: earlier-failed tests still fail; skipping the rest of the suite"
  exit "$status"
fi

# shellcheck disable=SC2086
$CARGO test $FLAGS --no-fail-fast -- $skip --exact || status=1
exit "$status"

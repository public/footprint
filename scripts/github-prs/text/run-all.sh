#!/bin/sh
# Fetch every repository's text, one wicket box each, on the local node; copy each run's files out.
P=${P:-$(cd "$(dirname "$0")/.." && pwd)}; OUT=${OUT:-$HOME/scratch/fp-text}; LOG=$OUT/run-all.log
while read -r repo mode; do
  [ -z "$repo" ] && continue
  d=$(echo "$repo" | tr / _ | sed 's/_/__/')
  for attempt in 1 2; do
    if [ -f "$OUT/$d/.complete" ]; then break; fi
    echo "$repo" > $P/text/repos.txt
    sed "s#/workspace/repos.txt, reviews\]#/workspace/repos.txt, \"$mode\"]#" $P/text.yaml > $P/.text-run.yaml
    echo "$(date -u +%FT%TZ) start $repo $mode attempt $attempt" >> $LOG
    sg wicket-operators -c "wicket run --node local $P/.text-run.yaml" > $OUT/$d.live.txt 2>&1
    rc=$?
    run=$(grep -o 'run_[a-z0-9]*' $OUT/$d.live.txt | head -1)
    mkdir -p $OUT/$d
    sudo cp -r /var/lib/wicket/runs/$run/workspace/out/$d/. $OUT/$d/ 2>>$LOG && sudo chown -R agent: $OUT/$d
    n=$(ls $OUT/$d/*.jsonl.gz 2>/dev/null | wc -l)
    echo "$(date -u +%FT%TZ) end $repo run $run exit $rc files $n" >> $LOG
    if [ $rc -eq 0 ] && [ $n -eq 5 ]; then touch $OUT/$d/.complete; fi
  done
done <<LIST
gastownhall/beads reviews
storytold/photocraft reviews
storytold/filmcraft reviews
storytold/lightcraft reviews
storytold/vectorcraft reviews
tangency-labs/solidcraft reviews
PrefectHQ/prefect reviews
mlflow/mlflow reviews
oven-sh/bun reviews
microsoft/vscode reviews=5000
LIST
echo "$(date -u +%FT%TZ) all done" >> $LOG

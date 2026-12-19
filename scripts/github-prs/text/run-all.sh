#!/bin/sh
# Fetch every repository's text, one wicket box each, on the local node; copy each run's files out.
# A repository already complete in $OUT is skipped, so adding one to the list fetches only it.
# Then store each as a package: scripts/datasets/pin NAME-text DATE ... $OUT/OWNER__NAME *.jsonl.gz
P=${P:-$(cd "$(dirname "$0")/.." && pwd)}; OUT=${OUT:-$HOME/scratch/fp-text}; LOG=$OUT/run-all.log
while read -r repo mode; do
  [ -z "$repo" ] && continue
  d=$(echo "$repo" | tr / _ | sed 's/_/__/')
  attempt=0; fails=0
  while [ $fails -lt 2 ] && [ $attempt -lt 60 ]; do
    attempt=$((attempt+1))
    if [ -f "$OUT/$d/.complete" ]; then break; fi
    echo "$repo" > $P/text/repos.txt
    sed "s#/workspace/repos.txt, reviews\]#/workspace/repos.txt, \"$mode\"]#" $P/text.yaml > $P/.text-run.yaml
    echo "$(date -u +%FT%TZ) start $repo $mode attempt $attempt" >> $LOG
    sg wicket-operators -c "wicket run --node local $P/.text-run.yaml" > $OUT/$d.live.txt 2>&1
    rc=$?
    # A node busy with other boxes refuses the run: wait for room rather than count it a failure.
    if grep -q "no room on this node" $OUT/$d.live.txt; then
      echo "$(date -u +%FT%TZ) no room for $repo, waiting" >> $LOG; sleep 600; continue
    fi
    fails=$((fails+1))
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
stablyai/orca reviews
apmantza/pi-lens reviews
LIST
echo "$(date -u +%FT%TZ) all done" >> $LOG

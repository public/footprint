# scripts/validate

Walk-forward validation of fp's findings on whole projects (research note 23), and the size
controls on its results. The reports are the `validation-results` package.

```sh
# 1. fp validate on each full clone, one at a time, low priority (hours per project):
FP=target/release/fp scripts/validate/run OUT ~/src/third-party/beads ~/src/third-party/storytold-filmcraft

# 2. Flagged vs fine changes' later-fix rates within size quartiles, and the Mantel-Haenszel
#    risk ratio over project x size-quartile strata:
scripts/validate/by-size beads=OUT/beads.json:~/src/third-party/beads ...

# 3. The same per finding kind, pooled and per project:
scripts/validate/finding-size beads=OUT/beads.json:~/src/third-party/beads ...
```

`run` samples 25 changes a week (`FP_ARGS`), so projects with hundreds of changes a week finish.
Even sampled, VS Code takes days. `by-size` and `finding-size` measure change size as lines added
plus deleted (`git show --numstat`, first parent).

`fp review --base origin/main` diffs the working tree against main's moving tip, so it blames a branch for changes main made after the branch forked. Make it resolve the base to `git merge-base <base> HEAD` before diffing, for everything it reads: the pre-change contents, the guidance and the numstat. Update the README where it describes `--base`.

Example: a branch adds a discarded error in one file while main, later, fixes a different file; `fp review --base main` must report only the branch's file.

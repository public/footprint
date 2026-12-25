`verdicts.txt`: the verdicts on the 50 random groups per repository read for note 33: for each
group number in a sample file (`## N.`), R (one rule that should live in one place), C
(coincidence or common idiom) or U (unclear). They are one reader's: check some.

The sample files (the code at the first 12 places of each group, about 1,400 lines of other repositories'
code) are not in main. They are on the branch `agent/data-fp-78w.10-reading`, never merged, as
`docs/research/33-reading/{footprint,microforge,wicket}.txt`. To make them again:

```sh
git checkout d7c1df2   # fp that drew them (branch agent/fp-78w.10-repeated-rules)
cargo build --release --locked
# footprint at e8688f0, microforge at 5c3f49629ccf, wicket at 78ffef1f (checkouts of those commits)
python3 -I scripts/repeats/sample --fp target/release/fp --repo DIR --out FILE   # seed 20261224, 50 groups
```

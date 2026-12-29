# Why turns

fp adds up what a finding's outcomes cost in one unit, an agent's turns. How verdicts are
reached is in [the decision model](decision-model.md).

Outcomes add up once
each is in agent turns: a later fix costs the fixing change's turns, a send-back an extra
round's, a CI failure the turns until the branch passed. `priors.toml`'s `[[cost]]` holds each
with its judged range, base rate and source, and `fp calibrate` copies them into the calibration
file with the later-fix base rate measured in the repository. A finding's expected cost is the
sum over outcomes of strength x base rate x turns, its uncertainty
from the strengths' intervals and the costs' ranges. Where records are thin the turns are proxies with
wide intervals, and say so (docs/research/27). Verdicts are unchanged.

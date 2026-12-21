"""Mantel-Haenszel risk ratio and Benjamini-Hochberg q, shared by the comment and lint-rule
analyses (Python 3 standard library only)."""

import math


def mantel_haenszel(strata):
    """Pooled risk ratio and Greenland-Robins 95% interval over `strata`.

    Each stratum is (a, n1, c, n0): a cases among n1 exposed changes, c cases among n0
    unexposed changes. Returns a dict with rr, lo, hi, se, p (two-sided normal), the summed
    exposed and unexposed changes in usable strata (both groups non-empty), and stratum count.
    """
    num = den = var_sum = 0.0
    exposed = unexposed = used = 0
    for a, n1, c, n0 in strata:
        if not (n1 and n0):
            continue
        n = n1 + n0
        num += a * n0 / n
        den += c * n1 / n
        var_sum += (n1 * n0 * (a + c) - a * c * n) / (n * n)
        exposed += n1
        unexposed += n0
        used += 1
    rr = num / den if den else float("nan")
    if num and den:
        se = math.sqrt(max(0.0, var_sum) / (num * den))
    else:
        se = float("nan")
    if math.isfinite(rr) and math.isfinite(se):
        lo = rr * math.exp(-1.96 * se)
        hi = rr * math.exp(1.96 * se)
        if se > 0 and rr > 0:
            p = math.erfc(abs(math.log(rr)) / se / math.sqrt(2.0))
        elif rr == 1.0:
            p = 1.0
        else:
            p = 0.0
    else:
        lo = hi = p = float("nan")
    return {"rr": rr, "lo": lo, "hi": hi, "se": se, "p": p,
            "exposed": exposed, "unexposed": unexposed, "strata": used}


def benjamini_hochberg(pvalues):
    """Benjamini-Hochberg adjusted q values in the input order."""
    m = len(pvalues)
    if m == 0:
        return []
    order = sorted(range(m), key=lambda i: pvalues[i])
    q = [0.0] * m
    running = 1.0
    for rank in range(m, 0, -1):
        idx = order[rank - 1]
        value = min(running, pvalues[idx] * m / rank)
        value = min(1.0, max(0.0, value))
        running = value
        q[idx] = value
    return q

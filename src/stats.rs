//! The little statistics the reports need: ranks, Spearman correlation, and partial
//! correlation with controls regressed out.

/// Ranks from 1, ties sharing their mean rank.
pub fn ranks(xs: &[f64]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..xs.len()).collect();
    order.sort_by(|&a, &b| xs[a].total_cmp(&xs[b]));
    let mut out = vec![0.0; xs.len()];
    let mut i = 0;
    while i < order.len() {
        let mut j = i;
        while j + 1 < order.len() && xs[order[j + 1]] == xs[order[i]] {
            j += 1;
        }
        let rank = (i + j) as f64 / 2.0 + 1.0;
        for &k in &order[i..=j] {
            out[k] = rank;
        }
        i = j + 1;
    }
    out
}

/// Pearson correlation; `None` when either side doesn't vary.
pub fn pearson(xs: &[f64], ys: &[f64]) -> Option<f64> {
    let n = xs.len() as f64;
    if xs.len() < 3 || xs.len() != ys.len() {
        return None;
    }
    let mx = xs.iter().sum::<f64>() / n;
    let my = ys.iter().sum::<f64>() / n;
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in xs.iter().zip(ys) {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx) * (x - mx);
        syy += (y - my) * (y - my);
    }
    (sxx > 0.0 && syy > 0.0).then(|| sxy / (sxx * syy).sqrt())
}

/// Spearman's rank correlation.
pub fn spearman(xs: &[f64], ys: &[f64]) -> Option<f64> {
    pearson(&ranks(xs), &ranks(ys))
}

/// Spearman correlation of `xs` and `ys` with the ranks of `controls` regressed out of both.
pub fn partial_spearman(xs: &[f64], ys: &[f64], controls: &[&[f64]]) -> Option<f64> {
    let cs: Vec<Vec<f64>> = controls.iter().map(|c| ranks(c)).collect();
    let rx = residuals(&ranks(xs), &cs)?;
    let ry = residuals(&ranks(ys), &cs)?;
    pearson(&rx, &ry)
}

/// What is left of `y` after an ordinary least-squares fit on `xs` (with an intercept).
// Matrix code reads better with indices.
#[allow(clippy::needless_range_loop)]
fn residuals(y: &[f64], xs: &[Vec<f64>]) -> Option<Vec<f64>> {
    let n = y.len();
    let k = xs.len() + 1;
    // Normal equations: (XᵀX) b = Xᵀy, with column 0 the intercept.
    let col = |j: usize, i: usize| if j == 0 { 1.0 } else { xs[j - 1][i] };
    let mut a = vec![vec![0.0; k + 1]; k];
    for (r, row) in a.iter_mut().enumerate() {
        for c in 0..k {
            row[c] = (0..n).map(|i| col(r, i) * col(c, i)).sum();
        }
        row[k] = (0..n).map(|i| col(r, i) * y[i]).sum();
    }
    // Gaussian elimination with partial pivoting.
    for p in 0..k {
        let pivot = (p..k).max_by(|&i, &j| a[i][p].abs().total_cmp(&a[j][p].abs()))?;
        if a[pivot][p].abs() < 1e-12 {
            return None;
        }
        a.swap(p, pivot);
        for r in 0..k {
            if r != p {
                let f = a[r][p] / a[p][p];
                for c in p..=k {
                    a[r][c] -= f * a[p][c];
                }
            }
        }
    }
    let b: Vec<f64> = (0..k).map(|j| a[j][k] / a[j][j]).collect();
    Some(
        (0..n)
            .map(|i| y[i] - (0..k).map(|j| b[j] * col(j, i)).sum::<f64>())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_share_ties() {
        assert_eq!(ranks(&[10.0, 20.0, 20.0, 5.0]), [2.0, 3.5, 3.5, 1.0]);
    }

    #[test]
    fn spearman_is_rank_based() {
        let x = [1.0, 2.0, 3.0, 4.0, 5.0];
        let y = [1.0, 4.0, 9.0, 16.0, 100.0];
        assert!((spearman(&x, &y).unwrap() - 1.0).abs() < 1e-12);
        let z = [5.0, 4.0, 3.0, 2.0, 1.0];
        assert!((spearman(&x, &z).unwrap() + 1.0).abs() < 1e-12);
        assert_eq!(spearman(&x, &[1.0; 5]), None);
    }

    #[test]
    fn partial_removes_a_shared_cause() {
        // x and y both follow c, plus independent noise: correlated, but not beyond c.
        let c: Vec<f64> = (0..200).map(f64::from).collect();
        let noise = |seed: u64| -> Vec<f64> {
            let mut s = seed;
            (0..200)
                .map(|_| {
                    s = s
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((s >> 33) % 1000) as f64 / 10.0
                })
                .collect()
        };
        let (nx, ny) = (noise(1), noise(2));
        let x: Vec<f64> = c.iter().zip(&nx).map(|(c, n)| c + n).collect();
        let y: Vec<f64> = c.iter().zip(&ny).map(|(c, n)| c + n).collect();
        assert!(spearman(&x, &y).unwrap() > 0.5);
        assert!(partial_spearman(&x, &y, &[&c]).unwrap().abs() < 0.2);
    }
}

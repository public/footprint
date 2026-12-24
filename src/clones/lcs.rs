//! The longest common subsequence of two token sequences, bit-parallel (Hyyrö 2004): one
//! machine word compares 64 positions of the shorter sequence against a token of the longer.

use std::collections::HashMap;

/// The positions of each token of a sequence, as bit sets: the shorter sequence of a
/// comparison, built once for all the sequences it is compared with.
pub struct Masks {
    len: usize,
    words: usize,
    by_token: HashMap<u32, Vec<u64>>,
}

impl Masks {
    pub fn new(a: &[u32]) -> Masks {
        let words = a.len().div_ceil(64).max(1);
        let mut by_token: HashMap<u32, Vec<u64>> = HashMap::new();
        for (i, t) in a.iter().enumerate() {
            by_token.entry(*t).or_insert_with(|| vec![0; words])[i / 64] |= 1 << (i % 64);
        }
        Masks {
            len: a.len(),
            words,
            by_token,
        }
    }

    /// One step: the state after reading token `t` of the other sequence.
    fn step(&self, v: &mut [u64], t: u32) {
        let Some(m) = self.by_token.get(&t) else {
            return;
        };
        let mut carry = 0u64;
        for w in 0..self.words {
            let u = v[w] & m[w];
            let (s1, c1) = v[w].overflowing_add(u);
            let (s2, c2) = s1.overflowing_add(carry);
            carry = u64::from(c1 | c2);
            v[w] = s2 | (v[w] & !u);
        }
    }

    fn start(&self) -> Vec<u64> {
        // Bits past the sequence stay set, and are never counted.
        vec![u64::MAX; self.words]
    }

    fn zeros(&self, v: &[u64], upto: usize) -> usize {
        let mut n = 0;
        for (w, word) in v.iter().enumerate() {
            let lo = w * 64;
            if lo >= upto {
                break;
            }
            let bits = (upto - lo).min(64);
            let mask = if bits == 64 {
                u64::MAX
            } else {
                (1u64 << bits) - 1
            };
            n += (!word & mask).count_ones() as usize;
        }
        n
    }

    /// The length of the longest common subsequence of the sequence these masks were built
    /// from and `b`.
    pub fn lcs(&self, b: &[u32]) -> usize {
        let mut v = self.start();
        for &t in b {
            self.step(&mut v, t);
        }
        self.zeros(&v, self.len)
    }

    /// A longest common subsequence as runs `(start in a, start in b, length)`, in order; `None`
    /// when remembering every step would take over [`MAX_STATE_BYTES`].
    pub fn align(&self, a: &[u32], b: &[u32]) -> Option<Vec<(u32, u32, u32)>> {
        if (b.len() + 1) * self.words * 8 > MAX_STATE_BYTES {
            return None;
        }
        let mut rows: Vec<Vec<u64>> = Vec::with_capacity(b.len() + 1);
        let mut v = self.start();
        rows.push(v.clone());
        for &t in b {
            self.step(&mut v, t);
            rows.push(v.clone());
        }
        let rank = |j: usize, i: usize| self.zeros(&rows[j], i);
        let (mut i, mut j) = (a.len(), b.len());
        let mut matched: Vec<(u32, u32)> = Vec::new();
        while i > 0 && j > 0 {
            if a[i - 1] == b[j - 1] && rank(j, i) == rank(j - 1, i - 1) + 1 {
                matched.push((i as u32 - 1, j as u32 - 1));
                i -= 1;
                j -= 1;
            } else if rank(j - 1, i) == rank(j, i) {
                j -= 1;
            } else {
                i -= 1;
            }
        }
        matched.reverse();
        let mut runs: Vec<(u32, u32, u32)> = Vec::new();
        for (x, y) in matched {
            match runs.last_mut() {
                Some((a0, b0, n)) if *a0 + *n == x && *b0 + *n == y => *n += 1,
                _ => runs.push((x, y, 1)),
            }
        }
        Some(runs)
    }
}

/// The most memory `align` spends on one pair.
pub const MAX_STATE_BYTES: usize = 32 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(a: &[u32], b: &[u32]) -> usize {
        let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for i in 1..=a.len() {
            for j in 1..=b.len() {
                dp[i][j] = if a[i - 1] == b[j - 1] {
                    dp[i - 1][j - 1] + 1
                } else {
                    dp[i - 1][j].max(dp[i][j - 1])
                };
            }
        }
        dp[a.len()][b.len()]
    }

    fn seq(seed: u64, len: usize, alphabet: u64) -> Vec<u32> {
        let mut x = seed;
        (0..len)
            .map(|_| {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((x >> 33) % alphabet) as u32 + 16
            })
            .collect()
    }

    #[test]
    fn agrees_with_the_textbook_table() {
        for (sa, la, sb, lb, k) in [
            (1, 10, 2, 12, 3),
            (3, 70, 4, 90, 5),
            (5, 130, 6, 100, 8),
            (7, 64, 8, 64, 2),
            (9, 1, 10, 5, 2),
        ] {
            let (a, b) = (seq(sa, la, k), seq(sb, lb, k));
            let m = Masks::new(&a);
            assert_eq!(m.lcs(&b), naive(&a, &b), "{la} {lb}");
        }
    }

    #[test]
    fn the_alignment_is_a_common_subsequence_of_that_length() {
        let a = seq(11, 150, 6);
        let b = seq(12, 120, 6);
        let m = Masks::new(&a);
        let runs = m.align(&a, &b).unwrap();
        let mut n = 0;
        for (x, y, len) in runs {
            for k in 0..len {
                assert_eq!(a[(x + k) as usize], b[(y + k) as usize]);
            }
            n += len as usize;
        }
        assert_eq!(n, naive(&a, &b));
    }
}

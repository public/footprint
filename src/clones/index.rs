//! The inverted index of token n-grams that proposes which functions to compare.
//!
//! It knows nothing of comparing: it holds, for each n-gram, the functions that contain it,
//! and answers which functions share enough of their n-grams with a given one. It can take a
//! function in or out on its own, so that an index kept between runs can follow one changed
//! file at a time.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// The index's keys are hashes already.
#[derive(Default)]
pub struct Passthrough(u64);

impl Hasher for Passthrough {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 << 8) | u64::from(b);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
    fn write_u32(&mut self, n: u32) {
        self.0 = u64::from(n);
    }
}

type Map<K, V> = HashMap<K, V, BuildHasherDefault<Passthrough>>;

/// The distinct n-grams of `ids`, each hashed to one number.
pub fn grams(ids: &[u32], n: usize) -> Vec<u64> {
    if ids.len() < n {
        return Vec::new();
    }
    let mut out: Vec<u64> = ids
        .windows(n)
        .map(|w| {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for &t in w {
                h ^= u64::from(t);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
                h ^= h >> 29;
            }
            h
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[derive(Default)]
pub struct Index {
    postings: Map<u64, Vec<u32>>,
    /// How many distinct n-grams each indexed function has; 0 for one not in the index.
    sizes: Vec<u32>,
}

/// An n-gram held by more functions than this tells nothing about any of them (`I = I ( I )`),
/// and counting it would cost a step for every pair of its functions. A function pasted into
/// more places than this (501 copies) is missed for the same reason.
pub const COMMON: usize = 500;

impl Index {
    pub fn new() -> Index {
        Index::default()
    }

    /// Puts function `id` in, with its n-grams (see [`grams`]).
    pub fn insert(&mut self, id: u32, grams: &[u64]) {
        if self.sizes.len() <= id as usize {
            self.sizes.resize(id as usize + 1, 0);
        }
        self.sizes[id as usize] = grams.len() as u32;
        for g in grams {
            self.postings.entry(*g).or_default().push(id);
        }
    }

    /// Takes function `id` out again, given the n-grams it went in with.
    pub fn remove(&mut self, id: u32, grams: &[u64]) {
        for g in grams {
            if let Some(p) = self.postings.get_mut(g) {
                p.retain(|x| *x != id);
                if p.is_empty() {
                    self.postings.remove(g);
                }
            }
        }
        if let Some(s) = self.sizes.get_mut(id as usize) {
            *s = 0;
        }
    }

    /// The functions with a higher id than `id` that share at least `share` of the n-grams of
    /// the one with fewer, with how many they share. Each pair is asked about once, from its
    /// lower id.
    pub fn candidates(
        &self,
        id: u32,
        grams: &[u64],
        share: f64,
        rare: usize,
    ) -> Vec<(u32, u32, u32)> {
        self.candidates_of(id, grams, share, rare, true)
    }

    /// As [`Index::candidates`], from the functions with a lower id as well (the other
    /// functions of the pair `id` is in, whichever has the lower id).
    pub fn neighbours(
        &self,
        id: u32,
        grams: &[u64],
        share: f64,
        rare: usize,
    ) -> Vec<(u32, u32, u32)> {
        self.candidates_of(id, grams, share, rare, false)
    }

    fn candidates_of(
        &self,
        id: u32,
        grams: &[u64],
        share: f64,
        rare: usize,
        higher_only: bool,
    ) -> Vec<(u32, u32, u32)> {
        let mut counts: Map<u32, (u32, u32)> = Map::default();
        for g in grams {
            let Some(p) = self.postings.get(g) else {
                continue;
            };
            if p.len() > COMMON {
                continue;
            }
            let is_rare = p.len() <= rare;
            for &o in p {
                if o > id || (!higher_only && o != id) {
                    let c = counts.entry(o).or_default();
                    c.0 += 1;
                    c.1 += u32::from(is_rare);
                }
            }
        }
        let mine = grams.len() as f64;
        let mut out: Vec<(u32, u32, u32)> = counts
            .into_iter()
            .filter(|&(o, (shared, _))| {
                let smaller = mine.min(f64::from(self.sizes[o as usize]));
                f64::from(shared) >= share * smaller && shared > 0
            })
            .map(|(o, (shared, rare))| (o, shared, rare))
            .collect();
        out.sort_unstable();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_functions_that_share_grams_and_forgets_removed_ones() {
        let a: Vec<u32> = (16..80).collect();
        let mut b = a.clone();
        b[30] = 999;
        let c: Vec<u32> = (200..260).collect();
        let mut index = Index::new();
        let gs: Vec<Vec<u64>> = [&a, &b, &c].iter().map(|x| grams(x, 5)).collect();
        for (i, g) in gs.iter().enumerate() {
            index.insert(i as u32, g);
        }
        let found = index.candidates(0, &gs[0], 0.5, 6);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, 1);
        assert!(found[0].2 > 0);
        index.remove(1, &gs[1]);
        assert!(index.candidates(0, &gs[0], 0.5, 6).is_empty());
    }
}

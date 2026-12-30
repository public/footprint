//! The measurements of files, kept on disk between runs (`fp review`, `check`, `couple` and `plan`),
//! so that a run measures only the files whose bytes it hasn't seen.
//!
//! Where: `files-<build>-<time>-<pid>.seg` in the repository's cache directory (`fp/` in its git
//! directory, shared by its worktrees; `FP_CACHE_DIR` names another, `FP_CACHE_DIR=off` turns the
//! cache off, see `mine::git::cache_dir`). What: for each file measured, its [`FileMetrics`] (and
//! the facts the dependency graph reads from it), under a key of the file's role path, its bytes
//! and everything else that measuring reads ([`MeasureInputs`]). Each entry is compressed
//! (zstd) by itself, with its key in front, so a run unpacks only the entries it asks for.
//!
//! A segment is written by one run, appended to while it measures (so that what a run measured
//! before the hook killed it is there for the next), and never changed after, except that a run
//! may merge old segments into one and delete them. Another build of fp (its id comes from
//! `build.rs` and the running executable) never reads a segment of this one. The cache never
//! prints, fails or changes what the command outputs: any problem is a file measured afresh.
//! Deleting the directory, or any file in it, is always safe.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use sha2::{Digest, Sha256};

use crate::imports::FileFacts;
use crate::measure::FileMetrics;
use crate::testcode::MeasureInputs;
use crate::walk::Skipped;

/// What a measurement is stored as; bump when this layout changes (the build id also changes
/// with every change of fp's source, so this is only for a layout that outlives a build).
const MAGIC: &[u8; 8] = b"FPSEG02\n";
const BUILD_LEN: usize = 16;
const SEG_HEADER: usize = MAGIC.len() + BUILD_LEN;
/// An entry: length (4), key (32), day last used (2), checksum (8), then the compressed bytes.
const ENTRY_HEAD: usize = 4 + 32 + 2 + 8;
/// The most one entry's text may be once unpacked: a measurement of a file is far smaller, so
/// a bigger one is not stored and a stored one that unpacks to more is damage.
const MAX_ENTRY: usize = 8 << 20;
/// The most an entry may take on disk, compressed (its text is under `MAX_ENTRY`).
const MAX_ON_DISK: usize = MAX_ENTRY + MAX_ENTRY / 8;
/// The most a stored frame may declare as its window. The decoder reserves what the header
/// declares before it reads a byte of the data (up to 100 MB or more for a forged header), so a
/// header over this is a miss and is never given to it. fp's own encoder declares 128 KiB.
const MAX_WINDOW: u64 = 1 << 20;
/// What a run buffers before it appends to its segment, and for how long.
const FLUSH_BYTES: usize = 1 << 20;
const FLUSH_EVERY: Duration = Duration::from_millis(500);
/// What the cache keeps on disk, per directory; a merge trims to three quarters of it.
const CAP_BYTES: u64 = 64 << 20;
/// Entries not used for this many days go when segments are merged.
const KEEP_DAYS: u16 = 14;
/// Segments of this build merge when there are more than this many.
const MAX_SEGMENTS: usize = 8;
/// A segment younger than this may still be being written, so merging leaves it.
const SETTLED: Duration = Duration::from_secs(600);
const OTHER_BUILD_DAYS: u64 = 7;

pub type Key = [u8; 32];

/// An entry met in a scan: its key, where it is, its length and its day.
type Found = (Key, u64, usize, u16);

/// What an entry holds: the measurement, and the facts `FileMetrics` doesn't write out.
#[derive(serde::Serialize)]
struct StoredRef<'a> {
    measured: &'a Result<FileMetrics, Skipped>,
    facts: &'a FileFacts,
    tokens: &'a [crate::clones::tokens::FnTokens],
    dead_facts: Option<&'a crate::dead::Facts>,
}

#[derive(serde::Deserialize)]
struct Stored {
    measured: Result<FileMetrics, Skipped>,
    facts: FileFacts,
    tokens: Vec<crate::clones::tokens::FnTokens>,
    dead_facts: Option<Box<crate::dead::Facts>>,
}

struct Seg {
    path: PathBuf,
    file: File,
    size: u64,
    modified: SystemTime,
}

#[derive(Clone, Copy)]
struct Loc {
    seg: usize,
    /// Where the entry's length is.
    off: u64,
    /// Its length: what follows the length field.
    len: usize,
    day: u16,
}

#[derive(Default)]
struct Out {
    buf: Vec<u8>,
    file: Option<File>,
    path: Option<PathBuf>,
    last: Option<Instant>,
    written: u64,
    /// A write failed: stop trying.
    dead: bool,
}

pub struct Store {
    dir: PathBuf,
    build: String,
    segs: Vec<Seg>,
    index: HashMap<Key, Loc>,
    used: Mutex<HashSet<Key>>,
    out: Mutex<Out>,
    today: u16,
    /// What the directory may hold, as the constant says it (a field for the tests).
    cap: u64,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
}

static OPEN: Mutex<Vec<Arc<Store>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn days_now() -> u16 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    u16::try_from(secs / 86_400).unwrap_or(u16::MAX)
}

/// The id of this build of fp: its source and dependencies (`build.rs`) and the executable's
/// length and modification time. `None` when the executable can't be read: no cache then. A
/// build of the same source against other versions of its dependencies is another executable.
pub fn build_id() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let meta = std::fs::metadata(exe).ok()?;
    let nanos = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut h = Sha256::new();
    h.update(env!("FP_BUILD_ID"));
    h.update(meta.len().to_le_bytes());
    h.update(nanos.to_le_bytes());
    Some(hex(&h.finalize()[..BUILD_LEN / 2]))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Opens the cache of the repository at `repo` for this build, to be finished with
/// [`finish_all`] once the command's output is written. `None`: caching is off or impossible.
pub fn open_for(repo: &Path) -> Option<Arc<Store>> {
    let dir = crate::mine::git::cache_dir(repo)?;
    let store = Arc::new(Store::open(dir, &build_id()?));
    lock(&OPEN).push(store.clone());
    Some(store)
}

/// Appends what the opened stores hold unwritten, and tidies their directories (merging old
/// segments, dropping what has aged out or is over the cap). Call it after the output.
pub fn finish_all() {
    let stores = std::mem::take(&mut *lock(&OPEN));
    for s in stores {
        s.finish();
    }
}

/// The platform's read at an offset.
fn read_at(f: &File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(f, buf, off)
    }
    #[cfg(not(unix))]
    {
        let mut done = 0;
        while done < buf.len() {
            let n =
                std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], off + done as u64)?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            done += n;
        }
        Ok(())
    }
}

/// Whether `buf` (an entry without its length) is whole: its key is `key` and its checksum
/// holds.
fn entry_ok(buf: &[u8], key: &Key) -> bool {
    let (head, payload) = buf.split_at(ENTRY_HEAD - 4);
    head[..32] == key[..] && head[34..] == checksum(&head[..32], payload)
}

/// What the decoder would reserve for the zstd frame `payload` begins with, from its header
/// alone: the window it declares, or for a single-segment frame (no window byte) its content
/// size. `None` for what isn't a frame header of the kind fp writes (cut, damaged, skippable,
/// with a dictionary).
fn frame_window(payload: &[u8]) -> Option<u64> {
    if payload.get(..4)? != [0x28, 0xB5, 0x2F, 0xFD] {
        return None;
    }
    let descriptor = *payload.get(4)?;
    // Bit 3 is reserved, and a dictionary is none that fp has.
    if descriptor & 0x08 != 0 || descriptor & 0x03 != 0 {
        return None;
    }
    if descriptor & 0x20 == 0 {
        let window = *payload.get(5)?;
        let base = 1u64 << (10 + u32::from(window >> 3));
        return Some(base + base / 8 * u64::from(window & 7));
    }
    // Single segment: no window byte, the content size (1, 2, 4 or 8 bytes) is the window.
    let size = match descriptor >> 6 {
        0 => 1,
        1 => 2,
        2 => 4,
        _ => 8,
    };
    let mut bytes = [0u8; 8];
    bytes[..size].copy_from_slice(payload.get(5..5 + size)?);
    let n = u64::from_le_bytes(bytes);
    Some(if size == 2 { n + 256 } else { n })
}

/// Whether the frame `payload` begins with declares no more than a stored entry needs: its
/// window within `MAX_WINDOW`, or for a single segment its content within `MAX_ENTRY`.
fn window_fits(payload: &[u8]) -> bool {
    let single = payload.get(4).is_some_and(|d| d & 0x20 != 0);
    let limit = if single { MAX_ENTRY as u64 } else { MAX_WINDOW };
    frame_window(payload).is_some_and(|w| w <= limit)
}

fn checksum(key: &[u8], payload: &[u8]) -> [u8; 8] {
    let mut h = Sha256::new();
    h.update(key);
    h.update(payload);
    let mut out = [0; 8];
    out.copy_from_slice(&h.finalize()[..8]);
    out
}

impl Store {
    /// The segments of `build` in `dir`, indexed by key. Never fails: what can't be read isn't
    /// there.
    pub fn open(dir: PathBuf, build: &str) -> Store {
        let build = hex(&Sha256::digest(build)[..BUILD_LEN / 2]);
        let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with(&format!("files-{build}-")) && n.ends_with(".seg")
                })
            })
            .collect();
        names.sort();
        let scanned: Vec<(Seg, Vec<Found>)> =
            names.par_iter().filter_map(|p| scan(p, &build)).collect();
        let mut segs = Vec::new();
        let mut index = HashMap::new();
        for (seg, entries) in scanned {
            let n = segs.len();
            segs.push(seg);
            for (key, off, len, day) in entries {
                // Segments are in the order of their names, which is their time: the newest
                // copy of a key wins, so that an entry measured again after damage is the one
                // read.
                index.insert(
                    key,
                    Loc {
                        seg: n,
                        off,
                        len,
                        day,
                    },
                );
            }
        }
        Store {
            dir,
            build,
            segs,
            index,
            used: Mutex::default(),
            out: Mutex::default(),
            today: days_now(),
            cap: CAP_BYTES,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    /// What a measurement of `code` (at `role` in its project) under `inputs` is stored by.
    pub fn key(role: &Path, code: &[u8], inputs: &MeasureInputs) -> Key {
        let mut h = Sha256::new();
        let text = inputs.key_text();
        h.update((text.len() as u64).to_le_bytes());
        h.update(text);
        let role = role.as_os_str().as_encoded_bytes();
        h.update((role.len() as u64).to_le_bytes());
        h.update(role);
        h.update((code.len() as u64).to_le_bytes());
        h.update(code);
        h.finalize().into()
    }

    /// The stored measurement under `key`, if there is one and it is whole. Its `path` is
    /// the caller's to set: the entry may have been made from another worktree or directory.
    pub fn get(&self, key: &Key) -> Option<Result<FileMetrics, Skipped>> {
        let found = self.read(key);
        if found.is_some() {
            self.hits.fetch_add(1, Relaxed);
            lock(&self.used).insert(*key);
        } else {
            self.misses.fetch_add(1, Relaxed);
        }
        found
    }

    fn read(&self, key: &Key) -> Option<Result<FileMetrics, Skipped>> {
        let loc = self.index.get(key)?;
        let mut buf = vec![0; loc.len];
        read_at(&self.segs[loc.seg].file, &mut buf, loc.off + 4).ok()?;
        if !entry_ok(&buf, key) {
            return None;
        }
        let payload = &buf[ENTRY_HEAD - 4..];
        if !window_fits(payload) {
            return None;
        }
        let mut json = Vec::new();
        ruzstd::decoding::StreamingDecoder::new(payload)
            .ok()?
            .take(MAX_ENTRY as u64 + 1)
            .read_to_end(&mut json)
            .ok()?;
        if json.len() > MAX_ENTRY {
            return None;
        }
        let Stored {
            measured,
            facts,
            tokens,
            dead_facts,
        } = serde_json::from_slice(&json).ok()?;
        Some(measured.map(|mut m| {
            m.facts = facts;
            m.clone_tokens = tokens;
            m.dead_facts = dead_facts;
            m
        }))
    }

    /// Stores a measurement made by this run, to be appended to this run's segment. A skip is
    /// stored only when its reason has no path or time in it (`walk::names_no_path`): the other
    /// reasons name the path as it was spelled, or what the clock decided.
    pub fn put(&self, key: &Key, measured: &Result<FileMetrics, Skipped>) {
        let no_facts = FileFacts::default();
        let facts = match measured {
            Ok(m) => &m.facts,
            Err(s) if crate::walk::names_no_path(&s.reason) => &no_facts,
            Err(_) => return,
        };
        let tokens = measured
            .as_ref()
            .map_or(&[][..], |m| m.clone_tokens.as_slice());
        let dead_facts = measured.as_ref().ok().and_then(|m| m.dead_facts.as_deref());
        let Ok(json) = serde_json::to_vec(&StoredRef {
            measured,
            facts,
            tokens,
            dead_facts,
        }) else {
            return;
        };
        if json.len() > MAX_ENTRY {
            return;
        }
        let payload = ruzstd::encoding::compress_to_vec(
            &json[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        let len = ENTRY_HEAD - 4 + payload.len();
        let Ok(len32) = u32::try_from(len) else {
            return;
        };
        if len > MAX_ON_DISK {
            return;
        }
        let mut out = lock(&self.out);
        if out.dead {
            return;
        }
        out.buf.extend_from_slice(&len32.to_le_bytes());
        out.buf.extend_from_slice(key);
        out.buf.extend_from_slice(&self.today.to_le_bytes());
        out.buf.extend_from_slice(&checksum(key, &payload));
        out.buf.extend_from_slice(&payload);
        if out.buf.len() >= FLUSH_BYTES || out.last.is_none_or(|t| t.elapsed() >= FLUSH_EVERY) {
            self.flush_into(&mut out);
        }
    }

    /// Appends what is buffered to this run's segment.
    pub fn flush(&self) {
        let mut out = lock(&self.out);
        self.flush_into(&mut out);
    }

    fn flush_into(&self, out: &mut Out) {
        out.last = Some(Instant::now());
        if out.dead || out.buf.is_empty() {
            return;
        }
        if out.file.is_none() && self.create(out).is_none() {
            out.dead = true;
            out.buf.clear();
            return;
        }
        let file = out.file.as_mut().expect("created above");
        let buf = std::mem::take(&mut out.buf);
        if file.write_all(&buf).is_err() {
            out.dead = true;
        } else {
            out.written += buf.len() as u64;
            out.buf = buf;
            out.buf.clear();
        }
    }

    fn create(&self, out: &mut Out) -> Option<()> {
        std::fs::create_dir_all(&self.dir).ok()?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let path = self.dir.join(format!(
            "files-{}-{nanos:024}-{}.seg",
            self.build,
            std::process::id()
        ));
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(&path)
            .ok()?;
        file.write_all(MAGIC).ok()?;
        file.write_all(self.build.as_bytes()).ok()?;
        out.written = SEG_HEADER as u64;
        out.file = Some(file);
        out.path = Some(path);
        Some(())
    }

    /// Writes what is left, then tidies the directory. Prints the run's hits and misses to
    /// stderr only when `FP_CACHE_STATS` is set.
    pub fn finish(&self) {
        self.flush();
        if std::env::var_os("FP_CACHE_STATS").is_some() {
            eprintln!(
                "fp cache: {} hits, {} misses, {} entries stored",
                self.hits.load(Relaxed),
                self.misses.load(Relaxed),
                self.index.len()
            );
        }
        let _ = self.tidy();
    }

    /// What a merge trims the store to: under the cap, so that the next runs, which add a few
    /// entries each, don't take it over the cap again and merge again.
    fn trim(&self) -> u64 {
        self.cap / 4 * 3
    }

    /// Merges the settled segments of this build when there are too many or too much, drops
    /// other builds' old segments and the leavings of killed runs, and keeps the directory
    /// under the cap, the least recently used first.
    fn tidy(&self) -> Option<()> {
        let now = SystemTime::now();
        let age = |m: SystemTime| now.duration_since(m).unwrap_or_default();
        let prefix = format!("files-{}-", self.build);
        let mut foreign = Vec::new();
        for e in std::fs::read_dir(&self.dir).ok()?.flatten() {
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            let Ok(meta) = e.metadata() else { continue };
            let modified = meta.modified().unwrap_or(now);
            if name.ends_with(".tmp")
                && name.starts_with("merge-")
                && age(modified) > Duration::from_secs(3600)
            {
                let _ = std::fs::remove_file(&path);
            } else if name.starts_with("files-")
                && name.ends_with(".seg")
                && !name.starts_with(&prefix)
            {
                if age(modified) > Duration::from_secs(OTHER_BUILD_DAYS * 86_400) {
                    let _ = std::fs::remove_file(&path);
                } else {
                    foreign.push((modified, meta.len(), path));
                }
            }
        }
        let own = lock(&self.out).written;
        let own_total: u64 = self.segs.iter().map(|s| s.size).sum::<u64>() + own;
        let settled: Vec<usize> = (0..self.segs.len())
            .filter(|&i| settled_at(now, self.segs[i].modified))
            .collect();
        let count = self.segs.len() + usize::from(own > 0);
        let mut total = own_total + foreign.iter().map(|f| f.1).sum::<u64>();
        // Over the cap: other builds' segments go first, the oldest first, down to the trim
        // size. This build's entries are only trimmed after that.
        if total > self.cap {
            foreign.sort();
            for (_, size, path) in &foreign {
                if total <= self.trim() {
                    break;
                }
                if std::fs::remove_file(path).is_ok() {
                    total -= size;
                }
            }
        }
        if settled.len() >= 2 && count > MAX_SEGMENTS || !settled.is_empty() && total > self.cap {
            let merging: u64 = settled.iter().map(|&i| self.segs[i].size).sum();
            let budget = self.trim().saturating_sub(total - merging);
            // Nothing would fit: merging would only lose what the settled segments hold.
            if budget > SEG_HEADER as u64 {
                self.merge(&settled, budget)?;
            }
        }
        Some(())
    }

    /// One new segment of the entries of `settled` that were used within `KEEP_DAYS` (those
    /// this run used count as used today), as many of the most recently used as fit in
    /// `budget`; then the merged segments are deleted.
    fn merge(&self, settled: &[usize], budget: u64) -> Option<()> {
        let used = lock(&self.used).clone();
        let in_settled: HashSet<usize> = settled.iter().copied().collect();
        let mut entries: Vec<(u16, Key, Loc)> = self
            .index
            .iter()
            .filter(|(_, l)| in_settled.contains(&l.seg))
            .map(|(k, l)| (if used.contains(k) { self.today } else { l.day }, *k, *l))
            .filter(|(day, _, _)| self.today.saturating_sub(*day) <= KEEP_DAYS)
            .collect();
        entries.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then((a.2.seg, a.2.off).cmp(&(b.2.seg, b.2.off)))
        });
        let mut room = budget.saturating_sub(SEG_HEADER as u64);
        entries.retain(|(_, _, l)| {
            let size = 4 + l.len as u64;
            let fits = size <= room;
            if fits {
                room -= size;
            }
            fits
        });
        entries.sort_by_key(|(_, _, l)| (l.seg, l.off));
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let tmp = self
            .dir
            .join(format!("merge-{}-{nanos}.tmp", std::process::id()));
        let done = self.dir.join(format!(
            "files-{}-{nanos:024}-{}.seg",
            self.build,
            std::process::id()
        ));
        let written = (|| -> Option<()> {
            // Never opens what is already there, a link someone left included.
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .ok()?;
            let mut w = BufWriter::new(file);
            w.write_all(MAGIC).ok()?;
            w.write_all(self.build.as_bytes()).ok()?;
            for (day, key, l) in &entries {
                let mut buf = vec![0; 4 + l.len];
                read_at(&self.segs[l.seg].file, &mut buf, l.off).ok()?;
                if !entry_ok(&buf[4..], key) {
                    continue;
                }
                buf[36..38].copy_from_slice(&day.to_le_bytes());
                w.write_all(&buf).ok()?;
            }
            w.flush().ok()?;
            std::fs::rename(&tmp, &done).ok()
        })();
        if written.is_none() {
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
        for &i in settled {
            let _ = std::fs::remove_file(&self.segs[i].path);
        }
        Some(())
    }
}

/// Whether a segment last written at `modified` is too old to be still written by a run: more
/// than `SETTLED` ago, or (a clock that went back) more than `SETTLED` ahead.
fn settled_at(now: SystemTime, modified: SystemTime) -> bool {
    match now.duration_since(modified) {
        Ok(age) => age > SETTLED,
        Err(ahead) => ahead.duration() > SETTLED,
    }
}

/// A segment's entries as (key, offset, length, day), up to the first damaged one; `None` if
/// it isn't a segment of `build`. Reads in big blocks and skips the compressed bytes.
fn scan(path: &Path, build: &str) -> Option<(Seg, Vec<Found>)> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let size = meta.len();
    let mut r = BufReader::with_capacity(FLUSH_BYTES, file.try_clone().ok()?);
    let mut head = [0; SEG_HEADER];
    r.read_exact(&mut head).ok()?;
    if head[..8] != MAGIC[..] || head[8..] != *build.as_bytes() {
        return None;
    }
    let mut entries = Vec::new();
    let mut off = SEG_HEADER as u64;
    loop {
        let mut h = [0; ENTRY_HEAD];
        if r.read_exact(&mut h).is_err() {
            break;
        }
        let len = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
        if !(ENTRY_HEAD - 4..=MAX_ON_DISK).contains(&len) || off + 4 + len as u64 > size {
            break;
        }
        let mut key = [0; 32];
        key.copy_from_slice(&h[4..36]);
        entries.push((key, off, len, u16::from_le_bytes([h[36], h[37]])));
        if r.seek_relative((len - (ENTRY_HEAD - 4)) as i64).is_err() {
            break;
        }
        off += 4 + len as u64;
    }
    let seg = Seg {
        path: path.to_path_buf(),
        file,
        size,
        modified: meta.modified().ok()?,
    };
    Some((seg, entries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testcode::TestRules;

    fn measure(code: &str) -> Result<FileMetrics, Skipped> {
        let path = Path::new("a.py");
        let (language, grammar) = crate::lang::Language::of(path).unwrap();
        Ok(crate::measure::measure_source(path, language, grammar, code.as_bytes()).unwrap())
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fp-filecache-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn inputs(
        rules: &crate::typing::Rules,
        is_test: bool,
        header: bool,
        tokens: bool,
    ) -> MeasureInputs<'_> {
        MeasureInputs {
            language: crate::lang::Language::of(Path::new("a.py")).unwrap().0,
            grammar: big_code_analysis::LANG::Python,
            is_test,
            header_counts: header,
            typing: rules,
            clone_tokens: tokens,
        }
    }

    fn segments(d: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "seg"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn each_input_of_a_measurement_changes_its_key() {
        let plain = crate::typing::Rules::default();
        let config = crate::config::Typing {
            python: crate::config::TypingLanguage {
                escape_types: Some(vec!["Any".into()]),
                ..Default::default()
            },
            ..Default::default()
        };
        let other = crate::typing::Rules::new(&config).unwrap();
        let (role, code) = (Path::new("a.py"), b"x = 1\n");
        let base = Store::key(role, code, &inputs(&plain, false, true, false));
        let mut rust = inputs(&plain, false, true, false);
        rust.language = crate::lang::Language::of(Path::new("a.rs")).unwrap().0;
        // One language, two grammars: `.ts` and `.tsx`.
        let mut ts = inputs(&plain, false, true, false);
        ts.language = crate::lang::Language::of(Path::new("a.ts")).unwrap().0;
        ts.grammar = big_code_analysis::LANG::Typescript;
        let mut tsx = ts.clone();
        tsx.grammar = big_code_analysis::LANG::Tsx;
        assert_ne!(Store::key(role, code, &ts), Store::key(role, code, &tsx));
        let keys = [
            Store::key(role, code, &rust),
            Store::key(role, code, &inputs(&plain, true, true, false)),
            Store::key(role, code, &inputs(&plain, false, false, false)),
            Store::key(role, code, &inputs(&plain, false, true, true)),
            Store::key(role, code, &inputs(&other, false, true, false)),
            Store::key(Path::new("b.py"), code, &inputs(&plain, false, true, false)),
            Store::key(role, b"x = 2\n", &inputs(&plain, false, true, false)),
        ];
        for (i, k) in keys.iter().enumerate() {
            assert_ne!(*k, base, "input {i} is not in the key");
        }
        assert_eq!(
            base,
            Store::key(
                role,
                code,
                &inputs(&TestRules::default().typing, false, true, false)
            )
        );
    }

    #[test]
    fn a_stored_measurement_comes_back_equal_and_another_build_never_reads_it() {
        let d = dir("roundtrip");
        let rules = crate::typing::Rules::default();
        let key = Store::key(Path::new("a.py"), b"x", &inputs(&rules, false, true, false));
        let m = measure("def f(a):\n    return a\n");
        let s = Store::open(d.clone(), "build-one");
        assert!(s.get(&key).is_none());
        s.put(&key, &m);
        s.flush();
        let back = Store::open(d.clone(), "build-one").get(&key).unwrap();
        assert_eq!(
            serde_json::to_string(&back.unwrap()).unwrap(),
            serde_json::to_string(&m.unwrap()).unwrap()
        );
        assert!(Store::open(d, "build-two").get(&key).is_none());
    }

    #[test]
    fn a_cut_or_flipped_segment_loses_only_what_it_damaged() {
        let d = dir("damage");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        let s = Store::open(d.clone(), "b");
        for n in 0..4 {
            s.put(&key(n), &measure(&format!("def f{n}(a):\n    return a\n")));
        }
        s.flush();
        let seg = segments(&d).remove(0);
        let whole = std::fs::read(&seg).unwrap();
        let hits = |bytes: &[u8]| {
            std::fs::write(&seg, bytes).unwrap();
            let s = Store::open(d.clone(), "b");
            (0..4).filter(|&n| s.get(&key(n)).is_some()).count()
        };
        assert_eq!(hits(&whole), 4);
        assert_eq!(
            hits(&whole[..whole.len() - 10]),
            3,
            "a cut tail drops its entry only"
        );
        let mut flipped = whole.clone();
        let at = flipped.len() - 20;
        flipped[at] ^= 0xff;
        assert_eq!(hits(&flipped), 3, "a flipped byte drops its entry only");
        let mut huge = whole.clone();
        huge[SEG_HEADER..SEG_HEADER + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(hits(&huge), 0, "an absurd length ends the segment");
        assert_eq!(hits(b"junk"), 0);
    }

    #[test]
    fn two_writers_each_leave_a_segment_and_both_are_read() {
        let d = dir("writers");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        let (a, b) = (Store::open(d.clone(), "b"), Store::open(d.clone(), "b"));
        a.put(&key(1), &measure("x = 1\n"));
        b.put(&key(2), &measure("x = 2\n"));
        a.flush();
        b.flush();
        assert_eq!(segments(&d).len(), 2);
        let s = Store::open(d, "b");
        assert!(s.get(&key(1)).is_some() && s.get(&key(2)).is_some());
    }

    #[test]
    fn a_skip_by_the_clock_is_not_stored_and_a_directory_that_cannot_be_made_is_not_an_error() {
        let d = dir("timeout");
        let rules = crate::typing::Rules::default();
        let key = Store::key(Path::new("a.py"), b"x", &inputs(&rules, false, true, false));
        let s = Store::open(d.clone(), "b");
        s.put(
            &key,
            &Err(Skipped {
                path: "a.py".into(),
                reason: "parsing took over 30 s".to_owned(),
            }),
        );
        s.flush();
        assert!(std::fs::read_dir(&d).is_err(), "nothing was written");
        // A file where the directory should be.
        std::fs::create_dir_all(&d).unwrap();
        let blocked = d.join("file");
        std::fs::write(&blocked, "x").unwrap();
        let s = Store::open(blocked.join("sub"), "b");
        s.put(&key, &measure("x = 1\n"));
        s.finish();
        assert!(s.get(&key).is_none());
    }

    fn age(path: &Path, secs: u64) {
        let t = SystemTime::now() - Duration::from_secs(secs);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn merging_keeps_what_was_used_drops_what_aged_and_stays_under_the_budget() {
        let d = dir("merge");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        // Ten days ago: entries 0..3; thirty days ago: entry 9. One segment each.
        for (days_ago, ns) in [(10u16, vec![0u8, 1, 2]), (30, vec![9])] {
            let mut s = Store::open(d.clone(), "b");
            s.today = days_now() - days_ago;
            for n in ns {
                s.put(&key(n), &measure(&format!("x = {n}\n")));
            }
            s.flush();
        }
        for p in segments(&d) {
            age(&p, 3600);
        }
        let s = Store::open(d.clone(), "b");
        assert!(s.get(&key(1)).is_some(), "used by this run: renewed");
        s.merge(&[0, 1], u64::MAX).unwrap();
        let merged = Store::open(d.clone(), "b");
        assert_eq!(segments(&d).len(), 1);
        assert!(merged.get(&key(1)).is_some());
        assert!(merged.get(&key(0)).is_some(), "ten days old is kept");
        assert!(
            merged.get(&key(9)).is_none(),
            "thirty days unused is dropped"
        );
        assert_eq!(merged.index[&key(1)].day, days_now(), "used today");
        assert_eq!(
            merged.index[&key(0)].day,
            days_now() - 10,
            "unused: its day stays"
        );
        // A budget for one entry keeps the most recently used.
        let one = SEG_HEADER as u64 + 4 + merged.index[&key(1)].len as u64;
        merged.merge(&[0], one).unwrap();
        let small = Store::open(d.clone(), "b");
        assert!(
            small.index.len() <= 1 && std::fs::metadata(&segments(&d)[0]).unwrap().len() <= one
        );
    }

    #[test]
    fn an_error_is_stored_only_when_its_text_has_no_path_in_it() {
        let d = dir("errors");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        let skip = |reason: &str| {
            Err(Skipped {
                path: "a.py".into(),
                reason: reason.into(),
            })
        };
        let s = Store::open(d.clone(), "b");
        s.put(&key(1), &skip("parsing /old/worktree/a.py: boom"));
        s.put(
            &key(2),
            &skip("parsing took over 30 s (tree-sitter's error recovery on this file)"),
        );
        s.put(&key(3), &skip("generated: its header says so"));
        s.put(
            &key(4),
            &skip("minified or generated: its lines are too long for a person to have written"),
        );
        s.flush();
        let s = Store::open(d, "b");
        let found: Vec<bool> = (1..=4).map(|n| s.get(&key(n)).is_some()).collect();
        assert_eq!(found, [false, false, true, true]);
    }

    #[test]
    fn a_damaged_entry_is_replaced_by_the_next_run_and_never_merged() {
        let d = dir("heal");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        let s = Store::open(d.clone(), "b");
        s.put(&key(1), &measure("x = 1\n"));
        s.put(&key(2), &measure("x = 2\n"));
        s.flush();
        let seg = segments(&d).remove(0);
        let mut bytes = std::fs::read(&seg).unwrap();
        let n = bytes.len();
        bytes[n - 5] ^= 0xff; // the last entry (key 2)
        std::fs::write(&seg, &bytes).unwrap();
        let s = Store::open(d.clone(), "b");
        assert!(s.get(&key(1)).is_some() && s.get(&key(2)).is_none());
        s.put(&key(2), &measure("x = 2\n")); // the run that missed it measures it again
        s.flush();
        let s = Store::open(d.clone(), "b");
        assert!(s.get(&key(2)).is_some(), "the newest copy wins");
        // Merging a store that still holds a damaged copy does not carry it over.
        let seg = segments(&d).remove(0);
        age(&seg, 3600);
        age(&segments(&d)[1], 3600);
        let s = Store::open(d.clone(), "b");
        s.merge(&[0, 1], u64::MAX).unwrap();
        assert_eq!(segments(&d).len(), 1);
        let s = Store::open(d, "b");
        assert!(s.get(&key(1)).is_some() && s.get(&key(2)).is_some());
        assert_eq!(s.index.len(), 2);
    }

    /// The text of an entry for `measured`, as a store writes it.
    fn text_of(measured: &Result<FileMetrics, Skipped>) -> Vec<u8> {
        let facts = FileFacts::default();
        serde_json::to_vec(&StoredRef {
            measured,
            facts: &facts,
            tokens: &[],
            dead_facts: None,
        })
        .unwrap()
    }

    /// A segment of `build` holding entries made by hand: (key, text, the text the checksum is
    /// of); the entry's bytes are the first text compressed.
    fn forge(d: &Path, build: &str, entries: &[(Key, Vec<u8>, Vec<u8>)]) -> PathBuf {
        let id = hex(&Sha256::digest(build)[..BUILD_LEN / 2]);
        let n = std::fs::read_dir(d).map_or(0, |r| r.count());
        std::fs::create_dir_all(d).unwrap();
        let path = d.join(format!("files-{id}-{n:024}-1.seg"));
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(id.as_bytes());
        for (key, text, summed) in entries {
            let level = ruzstd::encoding::CompressionLevel::Fastest;
            let payload = ruzstd::encoding::compress_to_vec(&text[..], level);
            let summed = ruzstd::encoding::compress_to_vec(&summed[..], level);
            out.extend_from_slice(&((ENTRY_HEAD - 4 + payload.len()) as u32).to_le_bytes());
            out.extend_from_slice(key);
            out.extend_from_slice(&days_now().to_le_bytes());
            out.extend_from_slice(&checksum(key, &summed));
            out.extend_from_slice(&payload);
        }
        std::fs::write(&path, out).unwrap();
        path
    }

    #[test]
    fn an_entry_is_read_only_if_its_checksum_holds_even_when_it_unpacks_to_a_measurement() {
        let d = dir("checksum");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        let (one, two) = (text_of(&measure("x = 1\n")), text_of(&measure("x = 22\n")));
        assert_ne!(one, two);
        // 1: whole; 2: the text of one measurement under the checksum of another.
        let seg = forge(
            &d,
            "b",
            &[(key(1), one.clone(), one.clone()), (key(2), two, one)],
        );
        age(&seg, 3600);
        let s = Store::open(d.clone(), "b");
        assert!(s.get(&key(1)).is_some());
        assert!(s.get(&key(2)).is_none(), "its checksum is another's");
        // A merge leaves it out too.
        s.merge(&[0], u64::MAX).unwrap();
        let merged = Store::open(d, "b");
        assert_eq!(merged.index.len(), 1);
        assert!(merged.get(&key(1)).is_some());
    }

    #[test]
    fn a_measurement_over_the_cap_is_not_stored_and_one_byte_over_in_a_store_is_a_miss() {
        let d = dir("big");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        let sized = |len: usize| {
            let mut m = measure("x = 1\n");
            let have = text_of(&m).len();
            m.as_mut().unwrap().path.push_str(&"x".repeat(len - have));
            assert_eq!(text_of(&m).len(), len);
            m
        };
        // Written by this run: not at all, run after run.
        for _ in 0..2 {
            let s = Store::open(d.clone(), "b");
            s.put(&key(1), &sized(MAX_ENTRY + 1));
            s.flush();
            assert!(!d.exists(), "nothing is written for it");
        }
        // In a store (another build of fp may have a bigger cap): the cap itself still reads.
        let at = text_of(&sized(MAX_ENTRY));
        let over = text_of(&sized(MAX_ENTRY + 1));
        forge(
            &d,
            "b",
            &[(key(2), at.clone(), at), (key(3), over.clone(), over)],
        );
        let s = Store::open(d, "b");
        assert!(s.get(&key(2)).is_some());
        assert!(s.get(&key(3)).is_none());
    }

    /// A segment of `build` holding entries whose compressed bytes are given as they are.
    fn forge_raw(d: &Path, build: &str, entries: &[(Key, Vec<u8>)]) -> PathBuf {
        let id = hex(&Sha256::digest(build)[..BUILD_LEN / 2]);
        let n = std::fs::read_dir(d).map_or(0, |r| r.count());
        std::fs::create_dir_all(d).unwrap();
        let path = d.join(format!("files-{id}-{n:024}-1.seg"));
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(id.as_bytes());
        for (key, payload) in entries {
            out.extend_from_slice(&((ENTRY_HEAD - 4 + payload.len()) as u32).to_le_bytes());
            out.extend_from_slice(key);
            out.extend_from_slice(&days_now().to_le_bytes());
            out.extend_from_slice(&checksum(key, payload));
            out.extend_from_slice(payload);
        }
        std::fs::write(&path, out).unwrap();
        path
    }

    fn frame_of(len: usize) -> Vec<u8> {
        let text: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        ruzstd::encoding::compress_to_vec(&text[..], ruzstd::encoding::CompressionLevel::Fastest)
    }

    #[test]
    fn the_frames_fp_writes_declare_a_window_of_128_kib_and_fit() {
        for len in [0, 1, 100, 1 << 17, (1 << 17) + 1, 1 << 20, MAX_ENTRY] {
            let frame = frame_of(len);
            // magic, descriptor (not a single segment: bit 5 clear), window byte 0x38 = 2^17.
            assert_eq!(
                frame[..6],
                [0x28, 0xB5, 0x2F, 0xFD, frame[4], 0x38],
                "{len}"
            );
            assert_eq!(frame[4] & 0x20, 0, "{len}: the descriptor");
            assert_eq!(frame_window(&frame), Some(128 << 10), "{len}");
            assert!(window_fits(&frame), "{len}");
        }
    }

    #[test]
    fn a_header_that_declares_more_than_an_entry_needs_or_is_not_whole_is_not_given_to_the_decoder()
    {
        let ours = frame_of(1000);
        let with_window = |byte: u8| {
            let mut f = ours.clone();
            f[5] = byte;
            f
        };
        // 2^(10+exp) * (1 + mantissa / 8): 1 MiB (exp 10) fits, a step more does not.
        assert!(window_fits(&with_window(10 << 3)));
        assert_eq!(
            frame_window(&with_window(10 << 3 | 1)),
            Some((1 << 20) + (1 << 17))
        );
        assert!(!window_fits(&with_window(10 << 3 | 1)));
        assert!(!window_fits(&with_window(17 << 3)), "128 MiB");
        assert!(
            !window_fits(&with_window(31 << 3 | 7)),
            "the biggest the byte can say"
        );
        // Single segment: the content size is the window; it must be within an entry's cap.
        let single = |flag: u8, size: &[u8]| {
            let mut f = vec![0x28, 0xB5, 0x2F, 0xFD, 0x20 | flag << 6];
            f.extend_from_slice(size);
            f.extend_from_slice(&[1, 0, 0]);
            f
        };
        assert!(window_fits(&single(0, &[200])));
        assert_eq!(frame_window(&single(1, &[1, 0])), Some(257));
        assert!(window_fits(&single(2, &(MAX_ENTRY as u32).to_le_bytes())));
        assert!(!window_fits(&single(
            2,
            &(MAX_ENTRY as u32 + 1).to_le_bytes()
        )));
        assert!(!window_fits(&single(3, &(1u64 << 40).to_le_bytes())));
        // Cut anywhere in the header, damaged, skippable, with a dictionary id: a miss.
        for cut in 0..6 {
            assert!(!window_fits(&ours[..cut]), "cut at {cut}");
        }
        assert!(
            !window_fits(&[0x28, 0xB5, 0x2F, 0xFD, 0x20 | 2 << 6, 1, 2]),
            "a size cut short"
        );
        assert!(!window_fits(&single(3, &[1; 4])));
        let mut other = ours.clone();
        other[0] ^= 1;
        assert!(!window_fits(&other), "not a zstd magic");
        let mut skippable = ours.clone();
        skippable[..4].copy_from_slice(&[0x50, 0x2A, 0x4D, 0x18]);
        assert!(!window_fits(&skippable));
        let mut dict = ours.clone();
        dict[4] |= 1;
        assert!(!window_fits(&dict), "a dictionary id");
        let mut reserved = ours;
        reserved[4] |= 0x08;
        assert!(!window_fits(&reserved), "the reserved bit");
    }

    #[test]
    fn an_entry_whose_frame_declares_a_big_window_is_a_miss_though_it_would_unpack() {
        let d = dir("window");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        let text = text_of(&measure("x = 1\n"));
        let whole = ruzstd::encoding::compress_to_vec(
            &text[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        // The same data under a header that says 128 MiB: the decoder would take it, after
        // reserving the window.
        let mut big = whole.clone();
        big[5] = 17 << 3;
        let mut single = whole.clone();
        single[5] = 10 << 3;
        let seg = forge_raw(
            &d,
            "b",
            &[(key(1), whole), (key(2), big.clone()), (key(3), single)],
        );
        age(&seg, 3600);
        let s = Store::open(d.clone(), "b");
        assert!(s.get(&key(1)).is_some(), "an entry of fp's own");
        assert!(s.get(&key(2)).is_none(), "128 MiB declared");
        assert!(s.get(&key(3)).is_some(), "1 MiB declared is within the cap");
        // Proof that the window is all there is to it: the decoder reads that entry.
        let mut json = Vec::new();
        ruzstd::decoding::StreamingDecoder::new(&big[..])
            .unwrap()
            .read_to_end(&mut json)
            .unwrap();
        assert_eq!(json, text);
        // After a merge (which copies entries as they are) a read of it is a miss still.
        s.merge(&[0], u64::MAX).unwrap();
        let merged = Store::open(d, "b");
        assert!(merged.get(&key(2)).is_none());
        assert!(merged.get(&key(1)).is_some());
    }

    fn ahead(path: &Path, secs: u64) {
        let t = SystemTime::now() + Duration::from_secs(secs);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn a_segment_still_being_written_is_never_merged_and_one_dated_far_ahead_is_settled() {
        let d = dir("young");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        for n in 0..12 {
            let s = Store::open(d.clone(), "b");
            s.put(&key(n), &measure(&format!("x = {n}\n")));
            s.flush();
        }
        let all = segments(&d);
        for p in &all[..8] {
            age(p, 3600);
        }
        ahead(&all[8], 3600); // the clock went back: settled
        ahead(&all[9], 60); // a little ahead: may be being written
        // all[10] and all[11] are just written.
        Store::open(d.clone(), "b").tidy().unwrap();
        let left = segments(&d);
        assert!(left.contains(&all[9]) && left.contains(&all[10]) && left.contains(&all[11]));
        assert_eq!(left.len(), 4, "the nine settled ones are one segment");
        let s = Store::open(d, "b");
        assert!((0..12).all(|n| s.get(&key(n)).is_some()));
    }

    #[test]
    fn nothing_is_merged_when_the_unsettled_segments_already_fill_the_cap() {
        let d = dir("budget");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        for n in 0..4 {
            let s = Store::open(d.clone(), "b");
            s.put(&key(n), &measure(&format!("x = {n}\n")));
            s.flush();
        }
        let all = segments(&d);
        age(&all[0], 3600);
        let mut s = Store::open(d.clone(), "b");
        s.cap = size(&d) - std::fs::metadata(&all[0]).unwrap().len();
        s.tidy().unwrap();
        assert!(
            all[0].exists(),
            "the settled segment is not traded for nothing"
        );
        assert!(Store::open(d, "b").get(&key(0)).is_some());
    }

    #[test]
    fn other_builds_segments_go_before_this_builds_entries_when_over_the_cap() {
        let d = dir("foreign");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        for n in 0..3 {
            let s = Store::open(d.clone(), "mine");
            s.put(&key(n), &measure(&format!("x = {n}\n")));
            s.flush();
        }
        for p in segments(&d) {
            age(&p, 3600);
        }
        // Another build's, 70 MB, written just now.
        let other = d.join("files-0123456789abcdef-000000000000000000000001-1.seg");
        File::create(&other).unwrap().set_len(70 << 20).unwrap();
        let s = Store::open(d.clone(), "mine");
        for n in 0..3 {
            assert!(s.get(&key(n)).is_some());
        }
        s.tidy().unwrap();
        let s = Store::open(d.clone(), "mine");
        assert!(
            (0..3).all(|n| s.get(&key(n)).is_some()),
            "this build's entries stay"
        );
        assert!(!other.exists(), "the other build's segment goes first");
    }

    fn size(d: &Path) -> u64 {
        segments(d)
            .iter()
            .map(|p| std::fs::metadata(p).unwrap().len())
            .sum()
    }

    #[test]
    fn a_merge_over_the_cap_trims_to_three_quarters_of_it() {
        let d = dir("trim");
        let rules = crate::typing::Rules::default();
        let key = |n: u8| Store::key(Path::new("a.py"), &[n], &inputs(&rules, false, true, false));
        for n in 0..16 {
            let s = Store::open(d.clone(), "b");
            s.put(
                &key(n),
                &measure(&format!("def f{n}(a):\n    return a + {n}\n")),
            );
            s.flush();
        }
        for p in segments(&d) {
            age(&p, 3600);
        }
        let full = size(&d);
        let mut s = Store::open(d.clone(), "b");
        s.cap = full - 10;
        s.tidy().unwrap();
        let after = size(&d);
        assert!(
            after <= s.cap / 4 * 3,
            "{after} of {} after the merge",
            s.cap
        );
        assert!(after > s.cap / 4, "not emptied: {after}");
        assert_eq!(segments(&d).len(), 1);
    }

    /// The payloads (zstd measurements) of the entries of the segments in `FP_MERGE_SOURCE`, a
    /// cache directory of real files, with the build id they were written by.
    fn real_payloads(source: &Path) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for p in segments(source) {
            let b = std::fs::read(&p).unwrap();
            let mut at = SEG_HEADER;
            while at + ENTRY_HEAD <= b.len() {
                let n = u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
                if at + 4 + n > b.len() || n < ENTRY_HEAD - 4 {
                    break;
                }
                out.push(b[at + ENTRY_HEAD..at + 4 + n].to_vec());
                at += 4 + n;
            }
        }
        out
    }

    /// The time of one merge of a full store (`cargo test --release -- --ignored --nocapture`).
    /// With `FP_MERGE_SOURCE` (a cache directory filled by a real run) the entries are copies of
    /// the real ones under fresh keys, so their size is real; without, one small file.
    #[test]
    #[ignore = "a measurement, not a test"]
    fn time_of_a_merge_of_a_full_store() {
        let d = dir("full");
        std::fs::create_dir_all(&d).unwrap();
        let rules = crate::typing::Rules::default();
        let m = measure(&"def f(a):\n    return a + 1\n".repeat(60));
        let real = std::env::var_os("FP_MERGE_SOURCE").map(|p| real_payloads(Path::new(&p)));
        let build = "merge-timing";
        let id = hex(&Sha256::digest(build)[..BUILD_LEN / 2]);
        let mut n: u32 = 0;
        while size(&d) < CAP_BYTES {
            if let Some(payloads) = &real {
                let mut seg = File::create(d.join(format!("files-{id}-{n:024}-1.seg"))).unwrap();
                seg.write_all(MAGIC).unwrap();
                seg.write_all(id.as_bytes()).unwrap();
                for payload in payloads.iter().cycle().take(payloads.len().max(1)) {
                    n += 1;
                    let key: Key = Sha256::digest(n.to_le_bytes()).into();
                    let mut body = key.to_vec();
                    body.extend_from_slice(&days_now().to_le_bytes());
                    body.extend_from_slice(&checksum(&key, payload));
                    body.extend_from_slice(payload);
                    seg.write_all(&(body.len() as u32).to_le_bytes()).unwrap();
                    seg.write_all(&body).unwrap();
                }
                continue;
            }
            let s = Store::open(d.clone(), build);
            for _ in 0..2_000 {
                n += 1;
                let key = Store::key(
                    Path::new("a.py"),
                    &n.to_le_bytes(),
                    &inputs(&rules, false, true, false),
                );
                s.put(&key, &m);
            }
            s.flush();
        }
        for p in segments(&d) {
            age(&p, 3600);
        }
        let entries = |s: &Store| s.index.len();
        let s = Store::open(d.clone(), build);
        let segments_before = s.segs.len();
        let (before, count) = (size(&d), entries(&s));
        let t = Instant::now();
        s.tidy().unwrap();
        println!(
            "MERGE of {count} entries in {segments_before} segments, {} MB -> {} MB: {:?}",
            before >> 20,
            size(&d) >> 20,
            t.elapsed()
        );
    }
}

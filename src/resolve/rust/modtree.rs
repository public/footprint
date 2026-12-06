//! Where `mod` declarations put files when their paths alone don't say: `#[path]` (also inside
//! inline modules), and the children of a file loaded through `#[path]`, which Rust looks up
//! in that file's directory whatever its name. Such files get the module their declaration
//! gives them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::super::{FileId, Index, normalise};
use super::cargo::Location;
use super::key;
use crate::imports::{Import, ImportKind, MODULE_DIR};
use crate::measure::FileMetrics;

/// Files placed by their declarations rather than their paths.
#[derive(Default)]
pub(super) struct Placed {
    /// Files a `#[path]` names: their children are in their own directory.
    path_loaded: HashSet<FileId>,
    /// Files whose module their declaration gives (path-loaded ones and the modules under
    /// them): their children are found by directory, not by the module index.
    rehomed: HashSet<FileId>,
}

impl Placed {
    /// Place every file a `#[path]` declares, and the modules under it, in the module its
    /// declaration gives it: in `locations` and in the module index. A file declared from
    /// another crate is indexed in that crate too, but keeps its place in its own; a file two
    /// declarations place goes where the first put it.
    pub fn new(
        files: &[FileMetrics],
        by_path: &HashMap<PathBuf, FileId>,
        locations: &mut HashMap<FileId, Location>,
        modules: &mut Index,
    ) -> Self {
        let mut placed = Placed::default();
        let mut declarers: Vec<FileId> = locations.keys().copied().collect();
        declarers.sort_unstable();
        let mut changed = true;
        while changed {
            changed = false;
            for &d in &declarers {
                for import in declarations(&files[d]) {
                    changed |= placed.place(files, by_path, locations, modules, d, import);
                }
            }
        }
        placed
    }

    /// Place the file `import`, a `mod` in `d`, declares, if its declaration decides where it
    /// is. Whether anything changed.
    fn place(
        &mut self,
        files: &[FileMetrics],
        by_path: &HashMap<PathBuf, FileId>,
        locations: &mut HashMap<FileId, Location>,
        modules: &mut Index,
        d: FileId,
        import: &Import,
    ) -> bool {
        if import.file.is_none() && !self.rehomed.contains(&d) {
            return false;
        }
        let Some(t) = self.file_of(files, by_path, locations, d, import) else {
            return false;
        };
        if t == d {
            return false;
        }
        let loaded = import.file.is_some() && self.path_loaded.insert(t);
        if self.rehomed.contains(&t) {
            return loaded;
        }
        let (Some(from), Some(to)) = (locations.get(&d), locations.get(&t)) else {
            return loaded;
        };
        let inner = import
            .module
            .strip_prefix("self::")
            .unwrap_or(&import.module);
        let module = if from.module.is_empty() {
            inner.to_owned()
        } else {
            format!("{}::{inner}", from.module)
        };
        modules.add(key(&from.krate, &module), t);
        // A file another crate also compiles: that crate's paths reach it too, but it stays
        // where its own crate has it.
        if from.krate != to.krate {
            return loaded;
        }
        if let Some(to) = locations.get_mut(&t) {
            to.module = module;
        }
        self.rehomed.insert(t);
        true
    }

    /// Whether `file`'s module is the one its declaration gives it.
    pub fn rehomed(&self, file: FileId) -> bool {
        self.rehomed.contains(&file)
    }

    /// The file a `mod` declaration in `d` names, when its path or its declarer's place
    /// decides it rather than the module index.
    pub fn file_of(
        &self,
        files: &[FileMetrics],
        by_path: &HashMap<PathBuf, FileId>,
        locations: &HashMap<FileId, Location>,
        d: FileId,
        import: &Import,
    ) -> Option<FileId> {
        let path = Path::new(&files[d].path);
        let dir = path.parent().unwrap_or(Path::new(""));
        let own_dir = || {
            let mod_rs = self.path_loaded.contains(&d)
                || locations.get(&d).is_some_and(|l| l.module.is_empty())
                || path.file_name().is_some_and(|n| n == "mod.rs");
            match path.file_stem() {
                Some(stem) if !mod_rs => dir.join(stem),
                _ => dir.to_path_buf(),
            }
        };
        let candidate = match &import.file {
            Some(f) => match f.strip_prefix(MODULE_DIR) {
                Some(rest) => own_dir().join(rest.trim_start_matches('/')),
                None => dir.join(f),
            },
            None if self.rehomed.contains(&d) => {
                let inner = import
                    .module
                    .strip_prefix("self::")
                    .unwrap_or(&import.module);
                let mut p = own_dir();
                p.extend(inner.split("::"));
                p.with_extension("rs")
            }
            None => return None,
        };
        let found = |p: &Path| by_path.get(&normalise(p)).copied();
        found(&candidate).or_else(|| {
            let s = candidate.to_str()?.strip_suffix(".rs")?;
            found(&Path::new(s).join("mod.rs"))
        })
    }
}

fn declarations(file: &FileMetrics) -> impl Iterator<Item = &Import> {
    file.facts
        .imports
        .iter()
        .filter(|i| i.kind == ImportKind::Declare)
}

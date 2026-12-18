//! Each open design's machining project, keyed by its session, and its sidecar file.
//!
//! A sidecar that exists but cannot be read is never overwritten: every command on that design
//! is refused with the reason until the file is fixed or moved away.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use solidcraft_engine::params::bad;
use solidcraft_engine::{Result, Session};
use solidcraft_feature_machining::{MAX_SIDECAR_BYTES, Project, legacy_sidecar_path, sidecar_path};

/// One design's project.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub project: Project,
    /// Where it is kept; `None` while the design has never been saved.
    pub sidecar: Option<PathBuf>,
    /// Changed since it was last written.
    pub dirty: bool,
}

fn projects() -> &'static Mutex<BTreeMap<u64, Entry>> {
    static PROJECTS: OnceLock<Mutex<BTreeMap<u64, Entry>>> = OnceLock::new();
    PROJECTS.get_or_init(Default::default)
}

/// Runs `f` on the project of `s`'s design, loading its sidecar first when the design has
/// been saved somewhere this project was not yet read from.
pub fn with<R>(s: &Session, cmd: &str, f: impl FnOnce(&mut Entry) -> Result<R>) -> Result<R> {
    let sidecar = s.path.as_deref().map(Path::new).and_then(sidecar_path);
    let legacy = s.path.as_deref().map(Path::new).and_then(legacy_sidecar_path);
    let mut all = projects().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let current = all.get(&s.uid).cloned();
    let entry = match (current, sidecar) {
        (Some(entry), sidecar) if entry.sidecar == sidecar => entry,
        (_, Some(sidecar)) if sidecar.exists() => Entry { project: read(&sidecar, cmd)?, sidecar: Some(sidecar), dirty: false },
        // A project kept under the old name (`.camcraft.json`) is read, and written under the new
        // name at the next change or save; the old file is left where it is.
        (None, Some(sidecar)) if legacy.as_ref().is_some_and(|l| l.exists()) => match &legacy {
            Some(old) => Entry { project: read(old, cmd)?, sidecar: Some(sidecar), dirty: true },
            None => Entry { project: Project::default(), sidecar: Some(sidecar), dirty: false },
        },
        // A design saved for the first time (or saved as a new name) takes its project along.
        (Some(entry), sidecar) => Entry { dirty: entry.dirty || sidecar.is_some(), sidecar, ..entry },
        (None, sidecar) => Entry { project: Project::default(), sidecar, dirty: false },
    };
    let mut entry = entry;
    let out = f(&mut entry);
    all.insert(s.uid, entry);
    out
}

/// Changes the project with `f`, then writes the sidecar when the design has a home.
/// Returns `f`'s result and the entry as it now stands.
pub fn edit<R>(s: &Session, cmd: &str, f: impl FnOnce(&mut Project) -> Result<R>) -> Result<(R, Entry)> {
    with(s, cmd, |entry| {
        let mut changed = entry.project.clone();
        let out = f(&mut changed)?;
        entry.project = changed;
        entry.dirty = true;
        if entry.sidecar.is_some() {
            write(entry, cmd)?;
        }
        Ok((out, entry.clone()))
    })
}

/// Reads a sidecar file.
fn read(path: &Path, cmd: &str) -> Result<Project> {
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if len > MAX_SIDECAR_BYTES as u64 {
        return Err(bad(cmd, format!("{} is too large to be a machining project", path.display())));
    }
    let text = std::fs::read_to_string(path).map_err(|e| bad(cmd, format!("could not read {}: {e}", path.display())))?;
    Project::from_json(&text).map_err(|e| bad(cmd, format!("{}: {e}", path.display())))
}

/// Writes `entry`'s project to its sidecar: to a temporary file first, then renamed over it, so
/// a failed write never leaves half a file.
pub fn write(entry: &mut Entry, cmd: &str) -> Result<()> {
    let Some(path) = entry.sidecar.clone() else {
        return Ok(());
    };
    let text = entry.project.to_json().map_err(|e| bad(cmd, e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| bad(cmd, format!("could not write {}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        bad(cmd, format!("could not write {}: {e}", path.display()))
    })?;
    entry.dirty = false;
    Ok(())
}

/// Forgets the project of a closed design (its sidecar stays).
pub fn forget(uid: u64) {
    projects().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&uid);
}

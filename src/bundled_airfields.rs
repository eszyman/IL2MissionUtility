//! Harvested airfields shipped inside the utility.
//!
//! `build.rs` embeds every file at the top of `assets/airfields` (the
//! harvested `MP Airfields` database without its `raw/` archive). On a PC
//! without the Korea install's `Template\MP Airfields` folder, the database
//! is unpacked into `%APPDATA%\IL2MissionUtility\MP Airfields` and used from
//! there, so a new install does not have to harvest every airfield again.
//!
//! ## Index
//! * `fn bundle_dir` — where the shipped database is unpacked
//! * `fn default_db_dir` — the database folder a new session starts with
//! * `fn install` — copy shipped files that a folder is missing
//! * `fn shipped_groups` — how many airfield groups ship
//!
//! ## Used by
//! * ui (Airfields) — startup database folder, Harvester › Restore preloaded

use std::path::{Path, PathBuf};

use crate::harvest::DEFAULT_DB_DIR;

mod bundle {
    include!(concat!(env!("OUT_DIR"), "/airfield_bundle.rs"));
}

/// `%APPDATA%\IL2MissionUtility\MP Airfields` (next to the exe when
/// `APPDATA` is unset).
pub fn bundle_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()?
                .parent()
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("IL2MissionUtility").join("MP Airfields")
}

/// Airfield groups that ship (not counting `catalog.Group`).
pub fn shipped_groups() -> usize {
    bundle::FILES
        .iter()
        .filter(|(name, _)| is_airfield_group(name))
        .count()
}

fn is_airfield_group(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".group") && !name.eq_ignore_ascii_case("catalog.Group")
}

fn has_airfield_groups(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .filter_map(|entry| entry.ok())
            .any(|entry| entry.file_name().to_str().is_some_and(is_airfield_group))
    })
}

/// The database folder a session starts with: the Korea install's
/// `Template\MP Airfields` when it holds airfields, otherwise the shipped
/// copy, unpacked on first use. Tests never unpack.
pub fn default_db_dir() -> String {
    if cfg!(test) || has_airfield_groups(Path::new(DEFAULT_DB_DIR)) || bundle::FILES.is_empty() {
        return DEFAULT_DB_DIR.to_string();
    }
    let dir = bundle_dir();
    match install(&dir) {
        Ok(_) => dir.display().to_string(),
        Err(_) => DEFAULT_DB_DIR.to_string(),
    }
}

/// Writes every shipped file `dir` does not have yet and returns how many
/// were written. Files already there, including a `catalog.Group` a harvest
/// updated, are left alone.
pub fn install(dir: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(dir)
        .map_err(|err| format!("Could not create {}: {err}", dir.display()))?;
    let mut written = 0;
    for (name, bytes) in bundle::FILES {
        let path = dir.join(name);
        if path.exists() {
            continue;
        }
        std::fs::write(&path, bytes)
            .map_err(|err| format!("Could not write {}: {err}", path.display()))?;
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_writes_missing_files_and_keeps_existing_ones() {
        let dir = std::env::temp_dir().join(format!("il2_bundle_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = install(&dir).expect("install");
        assert_eq!(first, bundle::FILES.len());
        if let Some((name, _)) = bundle::FILES.iter().find(|(n, _)| is_airfield_group(n)) {
            std::fs::write(dir.join(name), "kept").unwrap();
            assert_eq!(install(&dir).unwrap(), 0);
            assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), "kept");
            assert!(has_airfield_groups(&dir));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shipped_groups_leave_out_the_catalog() {
        let catalogs = bundle::FILES
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("catalog.Group"))
            .count();
        let groups = bundle::FILES
            .iter()
            .filter(|(n, _)| n.to_ascii_lowercase().ends_with(".group"))
            .count();
        assert_eq!(shipped_groups(), groups - catalogs);
    }
}

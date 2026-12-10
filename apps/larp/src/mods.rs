//! Mod loader: every `.dll` and `.asi` in a `mods` folder is loaded into the process before the D3D12 device is
//! made (`load`, right after `mfg::load`), as larpcity's `apps/larp/src/mods.rs` does. A mod is a third party's
//! program that runs with the game's and the user's rights; none is shipped, and with no `mods` folder nothing
//! happens.
//!
//! The folders, in order: `mods\` beside bandaid.exe, in the folder above it and in the one above that (a source
//! tree keeps bandaid.exe in `target\release\`, a release in `bin\`), then `%LOCALAPPDATA%\larp\mods\`. A file name
//! is loaded once, from the first folder that has it, and a folder's files load in name order.
//! `LARP_NO_MODS=1` turns the loader off.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Where mods are looked for, in order.
fn folders() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        dirs.extend(exe.ancestors().skip(1).take(3).map(|dir| dir.join("mods")));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("larp").join("mods"));
    }
    dirs
}

fn is_mod(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll") || e.eq_ignore_ascii_case("asi")) && path.is_file()
}

/// The mods of `dirs`: each folder's `.dll` and `.asi` files in name order, a file name only from the first folder
/// that has it (whatever its case). A folder that is not there or cannot be read gives none.
fn files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let mut here: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| is_mod(p)).collect();
        here.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        for path in here {
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if seen.insert(name) {
                found.push(path);
            }
        }
    }
    found
}

/// Loads the mods; before anything makes the D3D12 device.
pub fn load() {
    if std::env::var("LARP_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        tracing::info!("mods: not loaded (LARP_NO_MODS=1)");
        return;
    }
    for path in files(&folders()) {
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match crate::mfg::load_library(&path) {
            Ok(()) => {
                tracing::info!(mod_name = %name, path = %path.display(), "mod loaded");
                println!("mods           {name} loaded from {}", path.display());
            }
            Err(code) => {
                tracing::warn!(mod_name = %name, path = %path.display(), error = code, "mod did not load");
                println!("mods           {} did not load (Windows error {code}): running without it", path.display());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::files;
    use std::path::PathBuf;

    fn names(found: &[PathBuf], root: &PathBuf) -> Vec<String> {
        found.iter().map(|p| p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")).collect()
    }

    #[test]
    fn a_name_comes_from_the_first_folder_that_has_it_and_only_dll_and_asi_count() {
        let root = std::env::temp_dir().join(format!("bandaid-mods-test-{}", std::process::id()));
        let (first, second) = (root.join("first"), root.join("second"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        for file in ["first/b.dll", "first/A.ASI", "first/notes.txt", "second/B.DLL", "second/c.dll"] {
            std::fs::write(root.join(file), b"").unwrap();
        }
        std::fs::create_dir_all(first.join("folder.dll")).unwrap();
        let found = files(&[first, root.join("not there"), second]);
        let found = names(&found, &root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(found, ["first/A.ASI", "first/b.dll", "second/c.dll"]);
    }
}

//! Build product directories for IDE-managed projects.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

pub(crate) fn workspace_cache(workspace: &Path, tool: &str) -> PathBuf {
    let mut digest = DefaultHasher::new();
    workspace.hash(&mut digest);
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::home_dir().map(|home| {
                if cfg!(target_os = "macos") {
                    home.join("Library/Caches")
                } else {
                    home.join(".cache")
                }
            })
        })
        .unwrap_or_else(std::env::temp_dir);
    cache
        .join("Kwork")
        .join(tool)
        .join(format!("{:016x}", digest.finish()))
}

pub(crate) fn default_k_entry(workspace: &Path) -> Option<PathBuf> {
    ["main.k", "src/main.k"]
        .into_iter()
        .map(|file| workspace.join(file))
        .find(|file| file.is_file())
}

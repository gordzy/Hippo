//! Puts Hippo's build of the in-game mod where the upstream PolyPlus jar would have gone.
//!
//! The package database is left alone: PolyPlus stays listed and its switch still decides whether
//! an in-game mod loads at all. Only the file the game sees changes.

use std::path::{Path, PathBuf};

use crate::LauncherResult;

const MOD_JAR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hippo-mod.jar"));
const MC_VERSION: &str = "1.21.11";

/// Kept outside the mods folder so the content sync never mistakes it for a mod added by hand.
pub(crate) fn jar_path(cluster_dir: &Path) -> PathBuf {
    cluster_dir.join("hippo").join("hippo-mod.jar")
}

pub(crate) fn replaces(is_fabric: bool, mc_version: &str) -> bool {
    !MOD_JAR.is_empty() && is_fabric && mc_version == MC_VERSION
}

pub(crate) fn is_upstream(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    name.starts_with("polyplus") && name.ends_with(".jar")
}

pub(crate) async fn remove(cluster_dir: &Path) {
    polyio::remove_file(jar_path(cluster_dir)).await.ok();
}

pub(crate) async fn install(cluster_dir: &Path) -> LauncherResult<()> {
    let path = jar_path(cluster_dir);
    if let Some(parent) = path.parent() {
        polyio::create_dir_all(parent).await?;
    }
    polyio::write(&path, MOD_JAR).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_upstream_mod_jar_is_replaced() {
        assert!(is_upstream("polyplus-2.5.0+1.21.11.jar"));
        assert!(is_upstream("PolyPlus-1.21.11-fabric.jar"));
        assert!(!is_upstream("oneconfig-1.21.11.jar"));
        assert!(!is_upstream("polyplus-notes.txt"));
    }
}

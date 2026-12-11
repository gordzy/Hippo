//! Puts Hippo's build of the in-game mod where the upstream PolyPlus jar would have gone.
//!
//! The jar ships beside the executable rather than inside it, because it is large enough to be
//! worth keeping out of the binary. The package database is left alone: PolyPlus stays listed and
//! its switch still decides whether an in-game mod loads at all. Only the file the game sees
//! changes, and when no jar is installed the upstream one is used as before.

use std::path::{Path, PathBuf};

use oneclient_common::paths;

use crate::LauncherResult;

const JAR_NAME: &str = "hippo-mod.jar";
const MC_VERSION: &str = "1.21.11";
/// A placeholder ships in the repository so packaging works without a built mod.
const MIN_JAR_BYTES: u64 = 4096;

/// Kept outside the mods folder so the content sync never mistakes it for a mod added by hand.
pub(crate) fn jar_path(cluster_dir: &Path) -> PathBuf {
    cluster_dir.join("hippo").join(JAR_NAME)
}

/// Where the jar sits, in the order it is looked for: a newer one dropped into the data folder,
/// then the one shipped beside the executable. The data folder comes first so a new in-game mod
/// can be tried without reinstalling the launcher.
pub(crate) fn bundled_jar() -> Option<PathBuf> {
    if let Some(from_env) = std::env::var_os("HIPPO_MOD_JAR").map(PathBuf::from)
        && usable(&from_env)
    {
        return Some(from_env);
    }

    let mut candidates = Vec::new();
    if let Ok(data) = paths::data_dir() {
        candidates.push(data.join("mod").join(JAR_NAME));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        candidates.push(dir.join(JAR_NAME));
        candidates.push(dir.join("resources").join(JAR_NAME));
    }
    candidates.into_iter().find(|path| usable(path))
}

fn usable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() >= MIN_JAR_BYTES)
}

pub(crate) fn replaces(is_fabric: bool, mc_version: &str) -> bool {
    is_fabric && mc_version == MC_VERSION && bundled_jar().is_some()
}

pub(crate) fn is_upstream(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    name.starts_with("polyplus") && name.ends_with(".jar")
}

pub(crate) async fn remove(cluster_dir: &Path) {
    polyio::remove_file(jar_path(cluster_dir)).await.ok();
}

pub(crate) async fn install(cluster_dir: &Path) -> LauncherResult<()> {
    let Some(source) = bundled_jar() else {
        return Ok(());
    };
    let path = jar_path(cluster_dir);
    if let Some(parent) = path.parent() {
        polyio::create_dir_all(parent).await?;
    }
    polyio::copy(&source, &path).await?;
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

    #[test]
    fn a_placeholder_jar_is_not_shipped_to_the_game() {
        let dir = std::env::temp_dir().join(format!("hippo-mod-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let placeholder = dir.join(JAR_NAME);
        std::fs::write(&placeholder, b"not a real jar").expect("write");
        assert!(!usable(&placeholder));

        let real = dir.join("real.jar");
        std::fs::write(&real, vec![0u8; MIN_JAR_BYTES as usize]).expect("write");
        assert!(usable(&real));
        std::fs::remove_dir_all(&dir).ok();
    }
}

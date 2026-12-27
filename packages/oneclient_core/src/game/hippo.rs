//! Jars Hippo ships with the launcher and puts into Fabric 1.21.11 instances at launch.
//!
//! - `hippo-mod.jar`, Hippo's build of the in-game mod, stands in for the upstream PolyPlus jar.
//!   PolyPlus stays listed in the package database and its switch still decides whether an
//!   in-game mod loads at all; only the file the game sees changes.
//! - `hippo-oneconfig.jar`, Hippo's build of OneConfig (same mod id), stands in for Polyfrost's
//!   OneConfig jar so its menus can be changed directly. Only swapped in when it's actually shipped.
//! - `e4mc.jar` lets the host share a world opened to LAN through a public address. It is left
//!   out when the instance already has its own copy, since Fabric refuses two mods with one id.
//! - `watermedia.jar` (Polyfrost-unrelated, VLC/FFmpeg-backed) plays video backgrounds live. Same
//!   rule as e4mc: installed only when not already present and Fabric API is there.
//!
//! The jars sit in the instance's `hippo` folder rather than its mods folder, so the content sync
//! never mistakes them for mods added by hand.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use oneclient_common::paths;

use crate::LauncherResult;

const HIPPO_MOD: &str = "hippo-mod.jar";
const HIPPO_ONECONFIG: &str = "hippo-oneconfig.jar";
const E4MC: &str = "e4mc.jar";
const WATERMEDIA: &str = "watermedia.jar";
/// Off for now: WATERMeDIA crashed the game in 1.0.14 (it also needs its separate native-binaries
/// mod, which we didn't ship). Without it, video backgrounds fall back to the frame-pack player.
const SHIP_WATERMEDIA: bool = false;
const MC_VERSION: &str = "1.21.11";
/// A placeholder ships in the repository so packaging works without the real jar.
const MIN_JAR_BYTES: u64 = 4096;

pub(crate) fn dir(cluster_dir: &Path) -> PathBuf {
    cluster_dir.join("hippo")
}

/// Every jar currently set aside for this instance, for the launch arguments.
pub(crate) fn installed_jars(cluster_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir(cluster_dir)) else {
        return Vec::new();
    };
    let mut jars: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jar"))
        .collect();
    jars.sort();
    jars
}

/// Lays out the shipped jars for this instance and returns the mod files they replace, which the
/// caller then leaves out of the mods folder.
pub(crate) async fn prepare(
    cluster_dir: &Path,
    is_fabric: bool,
    mc_version: &str,
    mods: &[(String, PathBuf)],
) -> HashSet<String> {
    let mod_files: Vec<String> = mods.iter().map(|(name, _)| name.clone()).collect();
    let mod_files = mod_files.as_slice();
    let folder = dir(cluster_dir);
    polyio::remove_dir_all(&folder).await.ok();
    if !is_fabric || mc_version != MC_VERSION {
        return HashSet::new();
    }

    let hippo_mod = shipped(HIPPO_MOD);
    let hippo_oneconfig = shipped(HIPPO_ONECONFIG);
    let e4mc = shipped(E4MC);
    let watermedia = shipped(WATERMEDIA);
    let plan = plan(mod_files, hippo_mod.is_some(), e4mc.is_some());
    // WATERMeDIA (video backgrounds) needs Fabric API, and must not double up with a copy the player added
    let install_watermedia = SHIP_WATERMEDIA
        && watermedia.is_some()
        && mod_files.iter().any(|name| is_fabric_api(name))
        && !mod_files.iter().any(|name| is_watermedia(name));
    let mut oneconfig_plan = plan_oneconfig(mod_files, hippo_oneconfig.is_some());
    // Only stand in for Polyfrost's OneConfig when ours is at least as new: other mods ask for a
    // minimum version (VanillaHUD needs 1.11.3), and an older one would stop the game starting
    if !oneconfig_plan.is_empty()
        && let Some(ours) = &hippo_oneconfig
        && !oneconfig_is_new_enough(ours, mods, &oneconfig_plan).await
    {
        oneconfig_plan.clear();
    }

    let mut replaced = HashSet::new();
    if plan.install_hippo_mod
        && let Some(source) = &hippo_mod
    {
        // If ours can't be written the upstream jar stays, so the game still has a menu
        match copy_in(source, &folder, HIPPO_MOD).await {
            Ok(()) => replaced = plan.replaced,
            Err(err) => tracing::warn!(%err, "failed to install the Hippo in-game mod"),
        }
    }
    if !oneconfig_plan.is_empty()
        && let Some(source) = &hippo_oneconfig
    {
        // If ours can't be written Polyfrost's stays, so the game still has a settings menu
        match copy_in(source, &folder, HIPPO_ONECONFIG).await {
            Ok(()) => replaced.extend(oneconfig_plan),
            Err(err) => tracing::warn!(%err, "failed to install Hippo's OneConfig"),
        }
    }
    if plan.install_e4mc
        && let Some(source) = &e4mc
        && let Err(err) = copy_in(source, &folder, E4MC).await
    {
        tracing::warn!(%err, "failed to install e4mc");
    }
    if install_watermedia
        && let Some(source) = &watermedia
        && let Err(err) = copy_in(source, &folder, WATERMEDIA).await
    {
        tracing::warn!(%err, "failed to install WATERMeDIA");
    }
    replaced
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    install_hippo_mod: bool,
    install_e4mc: bool,
    replaced: HashSet<String>,
}

fn plan(mod_files: &[String], have_hippo_mod: bool, have_e4mc: bool) -> Plan {
    let replaced: HashSet<String> = mod_files
        .iter()
        .filter(|name| is_upstream(name))
        .cloned()
        .collect();
    let install_hippo_mod = have_hippo_mod && !replaced.is_empty();
    Plan {
        install_hippo_mod,
        // e4mc needs Fabric API, and Fabric refuses to start a game with a mod missing its dependency
        install_e4mc: have_e4mc
            && mod_files.iter().any(|name| is_fabric_api(name))
            && !mod_files.iter().any(|name| is_e4mc(name)),
        replaced: if install_hippo_mod { replaced } else { HashSet::new() },
    }
}

/// Polyfrost's OneConfig jars to leave out when Hippo's own is shipped. Two copies of one mod id
/// would stop Fabric from starting the game, so it's all or nothing.
fn plan_oneconfig(mod_files: &[String], have_hippo_oneconfig: bool) -> HashSet<String> {
    if !have_hippo_oneconfig {
        return HashSet::new();
    }
    mod_files.iter().filter(|name| is_upstream_oneconfig(name)).cloned().collect()
}

async fn oneconfig_is_new_enough(
    ours: &Path,
    mods: &[(String, PathBuf)],
    upstream: &HashSet<String>,
) -> bool {
    use crate::bisect::meta::read_mod;
    use crate::bisect::version::Version;
    let Some(ours_meta) = read_mod(ours, HIPPO_ONECONFIG).await else {
        tracing::warn!("couldn't read Hippo's OneConfig, keeping Polyfrost's");
        return false;
    };
    if ours_meta.version == Version::Unknown {
        tracing::warn!("Hippo's OneConfig has no version, keeping Polyfrost's");
        return false;
    }
    // Everything ours needs (PolyCompose and the like) must be present at a version it accepts,
    // or Fabric would refuse to start: keep Polyfrost's, which came with matching libraries
    let mut others = Vec::new();
    for (name, path) in mods.iter().filter(|(name, _)| !upstream.contains(name)) {
        if let Some(meta) = read_mod(path, name).await {
            // Libraries bundled inside other mods count too
            let mut stack = vec![meta];
            while let Some(mut meta) = stack.pop() {
                stack.append(&mut meta.nested);
                others.push(meta);
            }
        }
    }
    for (dep, predicates) in &ours_meta.depends {
        if matches!(dep.as_str(), "minecraft" | "fabricloader" | "java" | "fabric-api")
            || predicates.iter().any(|p| p.is_any())
        {
            continue;
        }
        let satisfied = others.iter().any(|meta| {
            (meta.id == *dep || meta.provides.iter().any(|p| p == dep))
                && predicates.iter().any(|p| p.test(&meta.version))
        });
        if !satisfied {
            tracing::warn!(dependency = dep, "Hippo's OneConfig needs a newer library, keeping Polyfrost's");
            return false;
        }
    }
    for (name, path) in mods.iter().filter(|(name, _)| upstream.contains(name)) {
        let Some(theirs) = read_mod(path, name).await else { continue };
        if theirs.version != Version::Unknown
            && ours_meta.version.compare(&theirs.version) == std::cmp::Ordering::Less
        {
            tracing::warn!(
                ours = ?ours_meta.version,
                theirs = ?theirs.version,
                "Hippo's OneConfig is older than Polyfrost's, keeping Polyfrost's"
            );
            return false;
        }
    }
    true
}

async fn copy_in(source: &Path, folder: &Path, name: &str) -> LauncherResult<()> {
    polyio::create_dir_all(folder).await?;
    polyio::copy(source, folder.join(name)).await?;
    Ok(())
}

/// Where a shipped jar is found, in the order it is looked for: a newer one dropped into the data
/// folder, then the one shipped beside the executable. The data folder comes first so a new jar can
/// be tried without reinstalling the launcher.
fn shipped(name: &str) -> Option<PathBuf> {
    if name == HIPPO_MOD
        && let Some(from_env) = std::env::var_os("HIPPO_MOD_JAR").map(PathBuf::from)
        && usable(&from_env)
    {
        return Some(from_env);
    }

    let mut candidates = Vec::new();
    if let Ok(data) = paths::data_dir() {
        candidates.push(data.join("mod").join(name));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        candidates.push(exe_dir.join(name));
        candidates.push(exe_dir.join("resources").join(name));
    }
    candidates.into_iter().find(|path| usable(path))
}

fn usable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() >= MIN_JAR_BYTES)
}

fn is_upstream(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    name.starts_with("polyplus") && name.ends_with(".jar")
}

fn is_upstream_oneconfig(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    name.starts_with("oneconfig") && name.ends_with(".jar")
}

fn is_fabric_api(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    name.starts_with("fabric-api") && name.ends_with(".jar")
}

fn is_e4mc(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    name.starts_with("e4mc") && name.ends_with(".jar")
}

fn is_watermedia(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    name.starts_with("watermedia") && name.ends_with(".jar")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn only_the_upstream_mod_jar_is_replaced() {
        assert!(is_upstream("polyplus-2.5.0+1.21.11.jar"));
        assert!(is_upstream("PolyPlus-1.21.11-fabric.jar"));
        assert!(!is_upstream("oneconfig-1.21.11.jar"));
        assert!(!is_upstream("polyplus-notes.txt"));
    }

    #[test]
    fn the_hippo_mod_replaces_polyplus_when_both_are_there() {
        let plan = plan(&files(&["polyplus-2.6.2.jar", "fabric-api-0.140.0.jar"]), true, true);
        assert!(plan.install_hippo_mod);
        assert!(plan.install_e4mc);
        assert_eq!(plan.replaced, HashSet::from(["polyplus-2.6.2.jar".to_owned()]));
    }

    #[test]
    fn nothing_is_replaced_without_the_hippo_mod_or_polyplus() {
        assert!(plan(&files(&["polyplus-2.6.2.jar"]), false, false).replaced.is_empty());
        let without_polyplus = plan(&files(&["sodium.jar"]), true, false);
        assert!(!without_polyplus.install_hippo_mod);
        assert!(without_polyplus.replaced.is_empty());
    }

    #[test]
    fn hippo_oneconfig_replaces_polyfrosts_only_when_shipped() {
        let mods = files(&["OneConfig-1.11.2+1.21.11-fabric.jar", "polyplus-2.6.2.jar", "sodium.jar"]);
        assert_eq!(
            plan_oneconfig(&mods, true),
            HashSet::from(["OneConfig-1.11.2+1.21.11-fabric.jar".to_owned()])
        );
        assert!(plan_oneconfig(&mods, false).is_empty());
        assert!(!is_upstream_oneconfig("oneconfig-notes.txt"));
    }

    #[test]
    fn e4mc_is_left_out_without_fabric_api() {
        assert!(!plan(&files(&["sodium.jar"]), false, true).install_e4mc);
    }

    #[test]
    fn an_instance_with_its_own_e4mc_keeps_it() {
        let plan = plan(&files(&["e4mc-fabric-6.1.2.jar", "fabric-api-0.140.0.jar"]), false, true);
        assert!(!plan.install_e4mc);
    }

    #[test]
    fn a_placeholder_jar_is_not_shipped_to_the_game() {
        let dir = std::env::temp_dir().join(format!("hippo-mod-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let placeholder = dir.join(HIPPO_MOD);
        std::fs::write(&placeholder, b"not a real jar").expect("write");
        assert!(!usable(&placeholder));

        let real = dir.join("real.jar");
        std::fs::write(&real, vec![0u8; MIN_JAR_BYTES as usize]).expect("write");
        assert!(usable(&real));
        std::fs::remove_dir_all(&dir).ok();
    }
}

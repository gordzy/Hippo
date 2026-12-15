//! Leaves out mods that can't run in this instance, so one wrong file doesn't stop the game
//! starting: a jar whose `fabric.mod.json` asks for a different Minecraft version, and mods that
//! only do anything on macOS when playing on Windows or Linux.

use std::path::Path;

use crate::bisect::meta::read_mod;
use crate::bisect::version::Version;

/// Mods that only fix things on macOS
const MACOS_ONLY: &[&str] = &["macos_input_fixes"];

/// Whether this mod jar can run in an instance on `mc_version`. Unreadable jars and ones that
/// don't say which Minecraft they need are kept, so this only ever drops a clear mismatch.
pub(crate) async fn fits(jar: &Path, file_name: &str, mc_version: &str) -> bool {
    if !file_name.to_ascii_lowercase().ends_with(".jar") {
        return true;
    }
    let Some(meta) = read_mod(jar, file_name).await else {
        return true;
    };
    if !cfg!(target_os = "macos") && MACOS_ONLY.contains(&meta.id.as_str()) {
        tracing::info!(file = file_name, "left out a macOS-only mod");
        return false;
    }
    let Some(predicates) = meta.depends.get("minecraft") else {
        return true;
    };
    if predicates.is_empty() || predicates.iter().any(|p| p.is_any()) {
        return true;
    }
    let version = Version::parse(mc_version);
    if version == Version::Unknown || predicates.iter().any(|p| p.test(&version)) {
        return true;
    }
    tracing::warn!(
        file = file_name,
        id = meta.id,
        instance = mc_version,
        "left out a mod made for a different version of Minecraft"
    );
    false
}

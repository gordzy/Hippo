//! The mods every new Hippo Client instance starts with.
//!
//! Performance mods go in switched on. Quality-of-life and utility mods go in
//! switched off, so they're one click away in the mods list without changing
//! how the game plays until someone turns them on (the way Lunar does it).

use std::sync::Arc;

use oneclient_common::domain::{GameLoader, ProviderId};
use oneclient_content::packages::{PackageStore, resolve_required};

use crate::install::{IncompatibleMode, InstallText, install_package};
use crate::state::LauncherState;

/// The only Minecraft version Hippo Client builds instances for
pub const HIPPO_MC_VERSION: &str = "1.21.11";

/// Modrinth slugs installed and switched on. Fabric API comes first because
/// most of the rest, and e4mc, need it.
const SWITCHED_ON: &[&str] = &[
    "fabric-api",
    "sodium",
    "lithium",
    "ferrite-core",
    "immediatelyfast",
    "entityculling",
    "modmenu",
];

/// Modrinth slugs installed but switched off
const SWITCHED_OFF: &[&str] = &[
    "iris",
    "zoomify",
    "continuity",
    "appleskin",
    "xaeros-minimap",
    "inventory-profiles-next",
    "freecam",
];

/// Whether a new instance gets the essentials
#[must_use]
pub fn applies_to(mc_version: &str, loader: GameLoader) -> bool {
    mc_version == HIPPO_MC_VERSION && loader == GameLoader::Fabric
}

/// Installs the essentials in the background, so creating the instance
/// doesn't wait on a dozen downloads
pub fn spawn(state: Arc<LauncherState>, cluster_id: i64) {
    tokio::spawn(async move {
        install(&state, cluster_id).await;
        state
            .services
            .events
            .signal(oneclient_events::Signal::ClustersChanged);
    });
}

pub async fn install(state: &Arc<LauncherState>, cluster_id: i64) {
    let plan = SWITCHED_ON
        .iter()
        .map(|slug| (*slug, true))
        .chain(SWITCHED_OFF.iter().map(|slug| (*slug, false)));

    for (slug, enabled) in plan {
        // One mod missing for 1.21.11 or failing to download shouldn't stop the rest
        if let Err(err) = install_one(state, cluster_id, slug, enabled).await {
            tracing::warn!(slug, cluster_id, %err, "could not add Hippo essential");
        }
    }
}

async fn install_one(
    state: &Arc<LauncherState>,
    cluster_id: i64,
    slug: &str,
    enabled: bool,
) -> anyhow::Result<()> {
    let provider_id = ProviderId::Modrinth;
    let ctx = state.services.content();
    let provider = state.services.packages.get(provider_id)?;

    let page = provider
        .list_versions(
            slug,
            Some(HIPPO_MC_VERSION),
            Some(GameLoader::Fabric),
            0,
            1,
            &ctx,
        )
        .await?;
    let Some(latest) = page.items.first() else {
        tracing::info!(slug, "no 1.21.11 Fabric build, skipping");
        return Ok(());
    };

    if enabled {
        // The normal install path, so it shows progress and pulls in what it needs
        return match install_package(
            state,
            provider_id,
            &latest.project_id,
            &latest.version_id,
            cluster_id,
            None,
            true,
            IncompatibleMode::Allow,
            &InstallText::ENGLISH,
        )
        .await
        {
            Ok(install) => {
                // The normal path leaves its progress card for the app to close when it
                // reports the result; nobody reports this one, so close it here
                if let Some(session_id) = install.session_id {
                    state
                        .services
                        .events
                        .emit(oneclient_events::GroupedProgressEvent::End { session_id });
                }
                install.result.map(|_| ())
            }
            Err(_) => anyhow::bail!("install was blocked"),
        };
    }

    let project = provider.get_project(&latest.project_id, &ctx).await?;
    let version = provider
        .get_version(&latest.project_id, &latest.version_id, &ctx)
        .await?;

    // Libraries it needs go in switched on: on their own they change nothing in game
    if let Ok(resolution) = resolve_required(provider_id, &version, cluster_id, &ctx).await {
        for dependency in &resolution.install {
            if let Err(err) = PackageStore::install_to_cluster(
                provider_id,
                &dependency.project,
                &dependency.version,
                cluster_id,
                true,
                false,
                None,
                &ctx,
            )
            .await
            {
                tracing::warn!(slug, dependency = %dependency.project.name, %err, "could not add library for Hippo essential");
            }
        }
    }

    let (artifact, _) = PackageStore::install_to_cluster(
        provider_id,
        &project,
        &version,
        cluster_id,
        true,
        false,
        None,
        &ctx,
    )
    .await?;
    oneclient_content::bundles::set_artifact_enabled_to(cluster_id, &artifact.hash, false, &ctx)
        .await?;
    Ok(())
}

/// What the instance Hippo makes for you is called
pub const HIPPO_INSTANCE_NAME: &str = "Hippo 1.21.11";

/// Gives every install one ready-made Hippo instance: 1.21.11 Fabric with the
/// essentials. The instance OneClient provisions from its bundles is left alone,
/// so nothing anyone already has changes under them.
pub async fn ensure_hippo_instance(state: &Arc<LauncherState>) {
    if state.settings.read().hippo_instance_created {
        return;
    }

    let exists = state
        .clusters
        .list()
        .await
        .is_ok_and(|clusters| clusters.iter().any(|c| c.name == HIPPO_INSTANCE_NAME));

    if !exists {
        let global = state.settings.read().global_game_settings.clone();
        let options = oneclient_cluster::CreateClusterOptions::new(
            HIPPO_INSTANCE_NAME.to_string(),
            HIPPO_MC_VERSION.to_string(),
            GameLoader::Fabric,
        )
        .kind(oneclient_db::models::ClusterKind::Modded)
        .user_created(true);
        match state.clusters.create(&global, options).await {
            Ok(cluster) => {
                tracing::info!(cluster_id = cluster.id, "created the Hippo instance");
                state
                    .services
                    .events
                    .signal(oneclient_events::Signal::ClustersChanged);
                install(state, cluster.id).await;
            }
            Err(err) => {
                // Tried again next start
                tracing::warn!(%err, "could not create the Hippo instance");
                return;
            }
        }
    }

    adopt_imported_mods(state).await;

    state.settings.write().hippo_instance_created = true;
    if let Err(err) =
        crate::settings::store::save_current_settings_and_apply(&state.services, &state.settings)
            .await
    {
        tracing::warn!(%err, "could not save that the Hippo instance exists");
    }
}

fn staging_dir() -> Option<std::path::PathBuf> {
    oneclient_common::paths::data_dir()
        .ok()
        .map(|dir| dir.join("hippo").join("imported-mods"))
}

/// Mod jars from an imported game folder: loose in `mods`, or in a 1.21.11 or
/// Fabric sub-folder the way Lunar sorts them per version
fn mod_jars(game_dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let is_jar = |path: &std::path::Path| {
        path.is_file() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
    };
    let mut jars = Vec::new();
    let Ok(entries) = std::fs::read_dir(game_dir.join("mods")) else {
        return jars;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_jar(&path) {
            jars.push(path);
        } else if path.is_dir() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.contains(HIPPO_MC_VERSION) || name.contains("fabric") {
                if let Ok(inner) = std::fs::read_dir(&path) {
                    jars.extend(inner.flatten().map(|e| e.path()).filter(|p| is_jar(p)));
                }
            }
        }
    }
    jars
}

/// Keeps the mods from an imported folder until there's a Hippo instance to put them in
pub async fn stage_mods(game_dir: &std::path::Path) {
    let jars = mod_jars(game_dir);
    let Some(staging) = staging_dir().filter(|_| !jars.is_empty()) else {
        return;
    };
    if let Err(err) = polyio::create_dir_all(&staging).await {
        tracing::warn!(%err, "could not make the folder for imported mods");
        return;
    }
    for jar in jars {
        let Some(name) = jar.file_name() else { continue };
        if let Ok(bytes) = polyio::read(&jar).await
            && let Err(err) = polyio::write(staging.join(name), bytes).await
        {
            tracing::warn!(%err, jar = %jar.display(), "could not keep an imported mod");
        }
    }
}

/// Moves staged mods into the Hippo instance, switched off: they were made for
/// another setup and may clash with the essentials, so the player picks which to use
pub async fn adopt_imported_mods(state: &Arc<LauncherState>) {
    let Some(staging) = staging_dir().filter(|dir| dir.is_dir()) else {
        return;
    };
    let Some(cluster) = state.clusters.list().await.ok().and_then(|clusters| {
        clusters.into_iter().find(|c| c.name == HIPPO_INSTANCE_NAME)
    }) else {
        return;
    };
    let files: Vec<_> = std::fs::read_dir(&staging)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| (entry.path(), oneclient_common::domain::ContentType::Mod))
        .collect();
    if files.is_empty() {
        return;
    }
    let ctx = state.services.content();
    match PackageStore::import_local_files(&files, cluster.id, &ctx).await {
        Ok(report) => {
            for row in &report.imported {
                let _ = oneclient_content::bundles::set_artifact_enabled_to(
                    cluster.id, &row.hash, false, &ctx,
                )
                .await;
            }
            tracing::info!(count = report.imported.len(), "imported mods into the Hippo instance");
            let _ = polyio::remove_dir_all(&staging).await;
            state
                .services
                .events
                .signal(oneclient_events::Signal::ClustersChanged);
        }
        Err(err) => tracing::warn!(%err, "could not import the staged mods"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_1_21_11_fabric_gets_the_essentials() {
        assert!(applies_to("1.21.11", GameLoader::Fabric));
        assert!(!applies_to("1.21.10", GameLoader::Fabric));
        assert!(!applies_to("1.21.11", GameLoader::Vanilla));
    }

    #[test]
    fn nothing_is_both_on_and_off() {
        assert!(SWITCHED_ON.iter().all(|slug| !SWITCHED_OFF.contains(slug)));
        assert_eq!(SWITCHED_ON.first(), Some(&"fabric-api"));
    }
}

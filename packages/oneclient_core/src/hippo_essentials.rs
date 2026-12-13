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
            Ok(install) => install.result.map(|_| ()),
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

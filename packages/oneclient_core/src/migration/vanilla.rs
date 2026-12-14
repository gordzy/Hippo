use std::path::{Path, PathBuf};

use crate::LauncherResult;
use crate::settings::LauncherSettings;
use oneclient_common::domain::{ContentType, GameLoader};
use oneclient_common::paths;

use super::{ImportTarget, MigrationDetection, MigrationSource, SourceInstance};

const ROOT_INSTANCE_NAME: &str = ".minecraft";
pub const LUNAR_INSTANCE_NAME: &str = "Lunar Client";
pub const ONECLIENT_INSTANCE_NAME: &str = "OneClient";

/// Everything in OneClient's game folder comes across except these
const ONECLIENT_EXCLUDE_TOP: &[&str] = &["logs", "crash-reports"];

/// Each instance keeps its own folder, and copying one brings its mods and configs with it
const CLUSTER_EXCLUDE_TOP: &[&str] = &["logs", "crash-reports"];

/// Lunar's folder also holds account tokens, so only these are ever copied out of it
const LUNAR_FILES: &[&str] = &[
    "options.txt",
    "optionsof.txt",
    "optionsshaders.txt",
    "servers.dat",
];
const LUNAR_DIRS: &[&str] = &[
    "config",
    "saves",
    "resourcepacks",
    "shaderpacks",
    "screenshots",
    "schematics",
];
const LUNAR_SKIP_SEARCH: &[&str] = &[
    "assets",
    "cache",
    "jre",
    "libraries",
    "logs",
    "textures",
    // The launcher's own browser data, which sits beside the game files in AppData
    "GPUPersistentCache",
    "GrShaderCache",
    "IndexedDB",
    "Local Storage",
    "Network",
    "Partitions",
    "Service Worker",
    "sentry",
    "jfr",
    "saves",
    "resourcepacks",
    "screenshots",
    "schematics",
    "rewind",
];
const LUNAR_SEARCH_DEPTH: usize = 6;

const IMPORT_EXCLUDE_TOP: &[&str] = &[
    "mods",
    "resourcepacks",
    "shaderpacks",
    "datapacks",
    "versions",
    "libraries",
    "assets",
    "bin",
    "jre",
    "logs",
    "crash-reports",
    "launcher_accounts.json",
    "launcher_accounts_microsoft_store.json",
    "launcher_msa_credentials.bin",
    "launcher_profiles.json",
    "launcher_settings.json",
    "usercache.json",
    "webcache",
    "webcache2",
    ".mojang",
    "cheatbreaker_accounts.json",
    "feather",
    "feather-mods",
    "feather-versions",
    "optionsLC.txt",
    "servers.dat_old",
    "cache",
    "downloads",
    "jfr",
    "skyblock-repo-cache",
    "meowdding-repo-cache",
];

pub fn old_root() -> Option<PathBuf> {
    let base = directories::BaseDirs::new().map(|d| {
        // Windows `%APPDATA%\.minecraft` (data_dir is Roaming)
        #[cfg(target_os = "windows")]
        {
            d.data_dir().join(".minecraft")
        }
        // macOS `~/Library/Application Support/minecraft` no leading dot
        #[cfg(target_os = "macos")]
        {
            d.data_dir().join("minecraft")
        }
        // Linux `~/.minecraft` not data_dir() (`~/.local/share`)
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            d.home_dir().join(".minecraft")
        }
    });

    let root = match std::env::var("VANILLA_MC_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => base?,
    };

    let exists = root.is_dir();
    tracing::debug!(root = %root.display(), exists, "vanilla migration: resolved old root");
    exists.then_some(root)
}

/// Lunar's layout differs between versions, so the game folder is wherever the
/// most recently written `options.txt` sits
fn newest_options_dir(root: &Path) -> Option<PathBuf> {
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut stack = vec![(root.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            if file_type.is_dir() {
                let skip = LUNAR_SKIP_SEARCH.iter().any(|s| name == *s);
                if depth < LUNAR_SEARCH_DEPTH && !skip {
                    stack.push((entry.path(), depth + 1));
                }
            } else if name == "options.txt"
                && let Ok(modified) = entry.metadata().and_then(|m| m.modified())
                && newest.as_ref().is_none_or(|(time, _)| modified > *time)
            {
                newest = Some((modified, dir.clone()));
            }
        }
    }

    newest.map(|(_, dir)| dir)
}

fn lunar_game_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("LUNAR_CLIENT_DIR") {
        return newest_options_dir(Path::new(&dir));
    }
    let dirs = directories::BaseDirs::new()?;
    // Older Lunar kept the game in ~/.lunarclient, newer Lunar in AppData\Roaming\lunarclient
    [
        dirs.home_dir().join(".lunarclient"),
        dirs.config_dir().join("lunarclient"),
    ]
    .iter()
    .filter_map(|root| newest_options_dir(root))
    .max_by_key(|dir| {
        std::fs::metadata(dir.join("options.txt"))
            .and_then(|meta| meta.modified())
            .ok()
    })
}

/// OneClient's own folder, as opposed to the pre-2.0 one `oneclient_v1` reads
fn oneclient_root() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("ONECLIENT_DIR") {
        return Some(PathBuf::from(dir));
    }

    let legacy = directories::ProjectDirs::from("org", "Polyfrost", "OneClient")
        .map(|dirs| dirs.data_local_dir().to_path_buf());
    let standard =
        directories::BaseDirs::new().map(|dirs| dirs.data_dir().join("Polyfrost").join("OneClient"));

    [legacy, standard]
        .into_iter()
        .flatten()
        .find(|dir| dir.join(paths::SETTINGS_FILE).is_file())
}

fn read_oneclient_settings(root: &Path) -> Option<LauncherSettings> {
    let raw = std::fs::read_to_string(root.join(paths::SETTINGS_FILE)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// The game folder moves with `data_dir` when the user has relocated it
fn oneclient_game_dir(root: &Path) -> PathBuf {
    read_oneclient_settings(root)
        .and_then(|settings| settings.data_dir)
        .unwrap_or_else(|| root.to_path_buf())
        .join(".minecraft")
}

/// Takes every preference. What stays is where Hippo keeps its files, what the
/// user agreed to and what Hippo has already shown them
fn take_preferences(into: &mut LauncherSettings, from: LauncherSettings) {
    let mut taken = from;
    taken.global_game_settings.java_path = None;

    into.log_debug = taken.log_debug;
    into.discord_enabled = taken.discord_enabled;
    into.max_concurrent_requests = taken.max_concurrent_requests;
    into.global_game_settings = taken.global_game_settings;
    into.allow_parallel_running_clusters = taken.allow_parallel_running_clusters;
    into.launch_behaviour = taken.launch_behaviour;
    into.open_game_log_on_launch = taken.open_game_log_on_launch;
    into.live_log_lines = taken.live_log_lines;
    into.run_in_background = taken.run_in_background;
    into.show_tray_icon = taken.show_tray_icon;
    into.dynamic_background_enabled = taken.dynamic_background_enabled;
    into.start_maximized = taken.start_maximized;
    into.window_frame_fix = taken.window_frame_fix;
    into.animations_enabled = taken.animations_enabled;
    into.theme = taken.theme;
    into.accent_color = taken.accent_color;
    into.language = taken.language;
    into.view_states = taken.view_states;
    into.skip_microsoft_java = taken.skip_microsoft_java;
    into.modrinth_api_key = taken.modrinth_api_key;
    into.curseforge_api_key = taken.curseforge_api_key;
    into.custom_api_endpoint = taken.custom_api_endpoint;
    into.custom_meta_url_base = taken.custom_meta_url_base;
    into.custom_plus_endpoint = taken.custom_plus_endpoint;
    into.nightly_bundles = taken.nightly_bundles;
}

async fn import_oneclient_settings(state: &crate::LauncherState, root: &Path) -> LauncherResult<()> {
    let themes = root.join("themes");
    if themes.is_dir() {
        polyio::copy_dir(&themes, &paths::themes_dir()?, &[]).await?;
    }

    if let Some(old) = read_oneclient_settings(root) {
        take_preferences(&mut state.settings.write(), old);
        crate::settings::store::save_current_settings_and_apply(&state.services, &state.settings)
            .await?;
    }
    Ok(())
}

async fn copy_lunar(src: &Path, dest: &Path) -> LauncherResult<()> {
    for file in LUNAR_FILES {
        let from = src.join(file);
        if from.is_file() {
            polyio::write(dest.join(file), polyio::read(&from).await?).await?;
        }
    }
    for dir in LUNAR_DIRS {
        let from = src.join(dir);
        if from.is_dir() {
            polyio::copy_dir(&from, &dest.join(dir), &[]).await?;
        }
    }
    Ok(())
}

#[tracing::instrument]
pub async fn detect() -> LauncherResult<Option<MigrationDetection>> {
    let mut found: Vec<(&str, PathBuf)> = Vec::new();

    if let Some(root) = oneclient_root() {
        found.push((ONECLIENT_INSTANCE_NAME, root));
    }
    if let Some(root) = old_root()
        && polyio::dir_has_content(&root).await
    {
        found.push((ROOT_INSTANCE_NAME, root));
    }
    if let Some(dir) = lunar_game_dir() {
        found.push((LUNAR_INSTANCE_NAME, dir));
    }

    let Some((_, root)) = found.first().cloned() else {
        return Ok(None);
    };

    tracing::info!(root = %root.display(), count = found.len(), "vanilla migration: detected install");

    let instances = (0..)
        .zip(&found)
        .map(|(instance_id, (name, _))| SourceInstance {
            instance_id,
            folder_name: (*name).to_string(),
            mc_version: String::new(),
            target_mc_version: None,
            mc_loader: GameLoader::Vanilla,
            target_mc_loader: None,
            categories: Vec::new(),
            has_game_dir: true,
        })
        .collect();

    Ok(Some(MigrationDetection {
        source: MigrationSource::Vanilla,
        instances,
        root,
    }))
}

#[tracing::instrument(skip(state, target))]
pub async fn import_game_dir(
    state: &std::sync::Arc<crate::LauncherState>,
    folder_name: &str,
    target: ImportTarget,
) -> LauncherResult<()> {
    // A folder picked by hand gets the careful copy Lunar gets: game files only, never accounts
    let custom = Path::new(folder_name)
        .is_absolute()
        .then(|| PathBuf::from(folder_name))
        .filter(|dir| dir.is_dir());
    let lunar = folder_name == LUNAR_INSTANCE_NAME || custom.is_some();
    let oneclient = (folder_name == ONECLIENT_INSTANCE_NAME)
        .then(oneclient_root)
        .flatten();
    let src = match (&custom, folder_name) {
        (Some(dir), _) => Some(newest_options_dir(dir).unwrap_or_else(|| dir.clone())),
        (None, ONECLIENT_INSTANCE_NAME) => oneclient.as_deref().map(oneclient_game_dir),
        (None, LUNAR_INSTANCE_NAME) => lunar_game_dir(),
        (None, _) => old_root(),
    };
    let Some(src) = src else {
        return Ok(());
    };

    let dest = match &target {
        ImportTarget::Shared => paths::shared_minecraft_dir()?,
        ImportTarget::Dedicated { new_cluster_id } => {
            let cluster = state.clusters.get(*new_cluster_id).await?;
            let dir = cluster.dir()?;
            polyio::create_dir_all(&dir).await?;
            polyio::write(cluster.dedicated_marker()?, Vec::new()).await?;
            dir
        }
    };

    polyio::create_dir_all(&dest).await?;
    if let Some(root) = &oneclient {
        if src.is_dir() {
            polyio::copy_dir(&src, &dest, ONECLIENT_EXCLUDE_TOP).await?;
        }
        import_oneclient_settings(state, root).await?;
        if copy_oneclient_clusters(root).await? > 0 {
            // The copied folders have no rows yet; this reads each one's identity file and adopts it
            crate::recovery::reconstruct_from_disk(state).await?;
        }
    } else if lunar {
        copy_lunar(&src, &dest).await?;
    } else {
        polyio::copy_dir(&src, &dest, IMPORT_EXCLUDE_TOP).await?;
    }

    // Mods go into the 1.21.11 instance (switched off) rather than the shared folder
    if oneclient.is_none() {
        crate::hippo_essentials::stage_mods(&src).await;
        crate::hippo_essentials::adopt_imported_mods(state).await;
    }

    Ok(())
}

/// Copies OneClient's instance folders, each with its own mods, configs, worlds and packs.
/// Folders already here are left alone, so importing twice doesn't duplicate or overwrite anything.
async fn copy_oneclient_clusters(root: &Path) -> LauncherResult<usize> {
    let src = root.join("clusters");
    if !src.is_dir() {
        return Ok(0);
    }
    let dest_root = paths::clusters_dir()?;
    polyio::create_dir_all(&dest_root).await?;

    let mut copied = 0;
    let mut entries = polyio::read_dir(&src).await?;
    while let Some(entry) = entries.next_entry().await? {
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name();
        let dest = dest_root.join(&name);
        if dest.exists() {
            tracing::debug!(folder = ?name, "instance folder already here, left as it is");
            continue;
        }
        polyio::copy_dir(&entry.path(), &dest, CLUSTER_EXCLUDE_TOP).await?;
        copied += 1;
    }
    tracing::info!(copied, "copied instance folders from OneClient");
    Ok(copied)
}

pub async fn pack_files(
    content_type: ContentType,
) -> LauncherResult<Option<(PathBuf, Vec<PathBuf>)>> {
    let Some(root) = old_root() else {
        return Ok(None);
    };
    let files = list_archives(&root, content_type).await?;
    Ok(Some((root.join(content_type.folder_name()), files)))
}

async fn list_archives(root: &Path, content_type: ContentType) -> LauncherResult<Vec<PathBuf>> {
    let folder = root.join(content_type.folder_name());
    if !folder.is_dir() {
        return Ok(Vec::new());
    }

    let mut entries = polyio::read_dir(&folder).await?;
    let mut files = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let is_zip = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
        if is_zip && polyio::stat(&path).await.is_ok_and(|m| m.is_file()) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pack_listing_reads_only_the_pack_folder() {
        let root = polyio::tempdir().await.expect("root dir");
        let root = root.dir_path();

        for file in [
            "resourcepacks/Faithful 32x.zip",
            "resourcepacks/LOUD.ZIP",
            "resourcepacks/notes.txt",
            "resourcepacks/unzipped/pack.mcmeta",
            "resourcepacks/nested/inner.zip",
            "shaderpacks/BSL_v8.2.09.zip",
            "shaderpacks/BSL_v8.2.09.zip.txt",
            "mods/sodium.jar",
            "saves/world/level.dat",
            "options.txt",
        ] {
            let path = root.join(file);
            polyio::create_dir_all(path.parent().unwrap())
                .await
                .unwrap();
            polyio::write(path, file.as_bytes().to_vec()).await.unwrap();
        }

        let packs = list_archives(root, ContentType::ResourcePack)
            .await
            .unwrap();
        assert_eq!(
            packs,
            vec![
                root.join("resourcepacks/Faithful 32x.zip"),
                root.join("resourcepacks/LOUD.ZIP"),
            ]
        );

        let shaders = list_archives(root, ContentType::Shader).await.unwrap();
        assert_eq!(shaders, vec![root.join("shaderpacks/BSL_v8.2.09.zip")]);
    }

    #[test]
    fn oneclient_preferences_come_across_but_not_its_folders_or_consent() {
        let mut theirs = LauncherSettings {
            theme: "light".into(),
            animations_enabled: false,
            data_dir: Some(PathBuf::from("elsewhere")),
            accepted_tos_version: 9,
            ..LauncherSettings::default()
        };
        theirs.global_game_settings.mem_max = Some(6144);
        theirs.global_game_settings.java_path = Some("old/java".into());

        let mut ours = LauncherSettings::default();
        take_preferences(&mut ours, theirs);

        assert_eq!(ours.theme, "light");
        assert!(!ours.animations_enabled);
        assert_eq!(ours.global_game_settings.mem_max, Some(6144));
        assert_eq!(ours.global_game_settings.java_path, None);
        assert_eq!(ours.data_dir, None);
        assert_eq!(ours.accepted_tos_version, 0);
    }

    #[tokio::test]
    async fn lunar_import_never_copies_account_files() {
        let src = polyio::tempdir().await.expect("src dir");
        let dst = polyio::tempdir().await.expect("dst dir");
        let (src, dst) = (src.dir_path(), dst.dir_path());

        for file in [
            "settings/accounts.json",
            "profiles/1.21/options.txt",
            "profiles/1.21/config/sodium.json",
            "profiles/1.21/accounts.json",
            "profiles/1.21/mods/mine.jar",
        ] {
            let path = src.join(file);
            polyio::create_dir_all(path.parent().unwrap()).await.unwrap();
            polyio::write(path, b"x".to_vec()).await.unwrap();
        }

        let game = newest_options_dir(src).expect("game dir");
        assert_eq!(game, src.join("profiles/1.21"));
        copy_lunar(&game, dst).await.unwrap();

        assert!(dst.join("options.txt").exists());
        assert!(dst.join("config/sodium.json").exists());
        assert!(!dst.join("accounts.json").exists());
        assert!(!dst.join("mods").exists());
    }

    #[tokio::test]
    async fn pack_listing_without_a_pack_folder_is_empty() {
        let root = polyio::tempdir().await.expect("root dir");
        let root = root.dir_path();

        assert!(
            list_archives(root, ContentType::ResourcePack)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn import_copies_user_data_and_skips_the_rest() {
        let src = polyio::tempdir().await.expect("src dir");
        let dst = polyio::tempdir().await.expect("dst dir");
        let (src, dst) = (src.dir_path(), dst.dir_path());

        for file in [
            "options.txt",
            "servers.dat",
            "launcher_accounts.json",
            "launcher_msa_credentials.bin",
            "cheatbreaker_accounts.json",
        ] {
            polyio::write(src.join(file), b"x".to_vec()).await.unwrap();
        }
        for (dir, file) in [
            ("saves", "world/level.dat"),
            ("config", "sodium.json"),
            ("screenshots", "shot.png"),
            ("mods", "sodium.jar"),
            ("resourcepacks", "faithful.zip"),
            ("shaderpacks", "bsl.zip"),
            ("datapacks", "pack.zip"),
            ("feather-mods", "mod.jar"),
            ("jre", "bin/java"),
            ("versions", "1.21.1/1.21.1.jar"),
            ("libraries", "com/foo/foo.jar"),
            ("assets", "objects/ab/abcdef"),
            ("logs", "latest.log"),
        ] {
            let path = src.join(dir).join(file);
            polyio::create_dir_all(path.parent().unwrap())
                .await
                .unwrap();
            polyio::write(path, b"x".to_vec()).await.unwrap();
        }

        polyio::copy_dir(src, dst, IMPORT_EXCLUDE_TOP)
            .await
            .unwrap();

        for kept in [
            "options.txt",
            "servers.dat",
            "saves/world/level.dat",
            "config/sodium.json",
            "screenshots/shot.png",
        ] {
            assert!(dst.join(kept).exists(), "{kept} should have been copied");
        }
        for skipped in [
            "mods",
            "resourcepacks",
            "shaderpacks",
            "datapacks",
            "versions",
            "libraries",
            "assets",
            "logs",
            "launcher_accounts.json",
            "launcher_msa_credentials.bin",
            "cheatbreaker_accounts.json",
            "feather-mods",
            "jre",
        ] {
            assert!(
                !dst.join(skipped).exists(),
                "{skipped} should not have been copied"
            );
        }
    }
}

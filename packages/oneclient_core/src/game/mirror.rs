//! The recording mirror: a second game process that shows what the played game sees,
//! from its camera, with its own video settings, packs and shaders.
//!
//! The played game runs a relay on 127.0.0.1 and writes its port and camera into a
//! link folder; the mirror reads them from there. Assets, libraries and Java are shared,
//! and the mirror keeps its own options, packs, shaders and config in its own folder.

use std::path::{Path, PathBuf};

use crate::settings::MirrorSettings;

/// Name of the folder both games use to find each other
const LINK_DIR: &str = ".hippo-mirror";
/// Files copied into the mirror's folder the first time it runs
const SEEDED: [&str; 5] = [
    "options.txt",
    "optionsshaders.txt",
    "resourcepacks",
    "shaderpacks",
    "config",
];
/// Game arguments that would send the mirror straight to a server or world
const QUICK_PLAY: [&str; 5] = [
    "--quickPlayMultiplayer",
    "--quickPlaySingleplayer",
    "--quickPlayRealms",
    "--server",
    "--port",
];

pub struct MirrorPlan {
    pub link: PathBuf,
    pub game_dir: PathBuf,
    pub log: PathBuf,
    pub jvm_args: Vec<String>,
    pub mc_args: Vec<String>,
    pub below_normal_priority: bool,
}

impl MirrorPlan {
    /// The system property that turns the played game into the relay host
    pub fn host_arg(&self) -> String {
        format!("-Dhippo.mirror.host={}", self.link.display())
    }
}

/// Builds the mirror's folder and arguments from the played game's.
/// `jvm_args` and `mc_args` must not have the host property yet.
pub async fn prepare(
    cluster_dir: &Path,
    cwd: &Path,
    settings: &MirrorSettings,
    jvm_args: &[String],
    mc_args: &[String],
) -> std::io::Result<MirrorPlan> {
    let link = cwd.join(LINK_DIR);
    tokio::fs::create_dir_all(&link).await?;
    for stale in ["relay.port", "camera.bin"] {
        let _ = tokio::fs::remove_file(link.join(stale)).await;
    }

    let game_dir = cluster_dir.join("mirror");
    let first_run = !game_dir.join("options.txt").exists();
    tokio::fs::create_dir_all(game_dir.join("logs")).await?;
    if first_run {
        let (from, to) = (cwd.to_path_buf(), game_dir.clone());
        tokio::task::spawn_blocking(move || seed(&from, &to))
            .await
            .map_err(std::io::Error::other)?;
    }

    Ok(MirrorPlan {
        jvm_args: mirror_jvm_args(jvm_args, &link, cwd, settings),
        mc_args: mirror_mc_args(mc_args, &game_dir),
        log: game_dir.join("logs").join("hippo-mirror.log"),
        link,
        game_dir,
        below_normal_priority: settings.below_normal_priority,
    })
}

fn seed(from: &Path, to: &Path) {
    for name in SEEDED {
        let source = from.join(name);
        if let Err(err) = copy_all(&source, &to.join(name)) {
            tracing::debug!(path = %source.display(), error = %err, "could not seed the mirror");
        }
    }
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::metadata(from)?;
    if meta.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(from, to)?;
    }
    Ok(())
}

fn mirror_jvm_args(
    jvm_args: &[String],
    link: &Path,
    cwd: &Path,
    settings: &MirrorSettings,
) -> Vec<String> {
    let mut out: Vec<String> = jvm_args
        .iter()
        .filter(|arg| !arg.starts_with("-Xms"))
        .map(|arg| {
            if arg.starts_with("-Xmx") {
                format!("-Xmx{}M", settings.memory_mb)
            } else {
                arg.clone()
            }
        })
        .collect();
    // Mods that sit in the played game's folder have to be found from the mirror's folder too
    if !out
        .iter()
        .any(|arg| arg.starts_with("-Dfabric.modsFolder="))
    {
        out.push(format!(
            "-Dfabric.modsFolder={}",
            cwd.join("mods").display()
        ));
    }
    out.push(format!("-Dhippo.mirror.client={}", link.display()));
    if settings.fps_cap > 0 {
        out.push(format!("-Dhippo.mirror.fps={}", settings.fps_cap));
    }
    out
}

/// What the mirror gets in place of the account's login token
const MIRROR_TOKEN: &str = "0";

/// Microsoft and Xbox details the mirror has no use for
const MSA_ONLY: [&str; 2] = ["--xuid", "--clientId"];

fn mirror_mc_args(mc_args: &[String], game_dir: &Path) -> Vec<String> {
    let mut out = Vec::with_capacity(mc_args.len());
    let mut iter = mc_args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--gameDir" {
            iter.next();
            out.push(arg.clone());
            out.push(game_dir.display().to_string());
        } else if arg == "--accessToken" || arg == "--session" {
            // The mirror only talks to the game on this PC, so it never gets the real login token
            iter.next();
            out.push(arg.clone());
            out.push(MIRROR_TOKEN.to_owned());
        } else if arg == "--userType" {
            iter.next();
            out.push(arg.clone());
            out.push("legacy".to_owned());
        } else if MSA_ONLY.contains(&arg.as_str()) || QUICK_PLAY.contains(&arg.as_str()) {
            iter.next();
        } else {
            out.push(arg.clone());
        }
    }
    out
}

/// Detaches the mirror like the game, optionally at below-normal priority
pub fn detach(command: &mut tokio::process::Command, below_normal: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
        #[cfg(not(target_os = "linux"))]
        let _ = below_normal;
        #[cfg(target_os = "linux")]
        if below_normal {
            // SAFETY: nice only changes this child's scheduling priority before exec
            unsafe {
                command.as_std_mut().pre_exec(|| {
                    libc::nice(5);
                    Ok(())
                });
            }
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        let mut flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
        if below_normal {
            flags |= BELOW_NORMAL_PRIORITY_CLASS;
        }
        command.as_std_mut().creation_flags(flags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn mc_args_get_their_own_folder_and_no_quick_play() {
        let args = s(&[
            "--username",
            "G",
            "--gameDir",
            "/a",
            "--quickPlayMultiplayer",
            "x:1",
            "--width",
            "800",
        ]);
        let out = mirror_mc_args(&args, Path::new("/b"));
        assert_eq!(
            out,
            s(&["--username", "G", "--gameDir", "/b", "--width", "800"])
        );
    }

    #[test]
    fn mirror_never_gets_the_login_token_or_xbox_details() {
        let args = s(&[
            "--username",
            "G",
            "--uuid",
            "abc",
            "--accessToken",
            "REAL.TOKEN.123",
            "--clientId",
            "cid",
            "--xuid",
            "999",
            "--userType",
            "msa",
            "--gameDir",
            "/a",
        ]);
        let out = mirror_mc_args(&args, Path::new("/b"));
        assert!(!out.iter().any(|a| a.contains("REAL.TOKEN")));
        assert!(
            !out.iter()
                .any(|a| a == "cid" || a == "999" || a == "--xuid" || a == "--clientId")
        );
        assert_eq!(
            out,
            s(&[
                "--username",
                "G",
                "--uuid",
                "abc",
                "--accessToken",
                "0",
                "--userType",
                "legacy",
                "--gameDir",
                "/b",
            ])
        );
    }

    #[test]
    fn jvm_args_get_mirror_memory_and_link() {
        let settings = MirrorSettings {
            fps_cap: 60,
            ..MirrorSettings::default()
        };
        let args = s(&["-Xms1G", "-Xmx8192M", "-Dfabric.modsFolder=/m"]);
        let out = mirror_jvm_args(&args, Path::new("/l"), Path::new("/g"), &settings);
        assert_eq!(
            out,
            s(&[
                "-Xmx3072M",
                "-Dfabric.modsFolder=/m",
                "-Dhippo.mirror.client=/l",
                "-Dhippo.mirror.fps=60",
            ])
        );
        let out = mirror_jvm_args(
            &s(&["-Xmx1G"]),
            Path::new("/l"),
            Path::new("/g"),
            &MirrorSettings::default(),
        );
        assert_eq!(
            out[1],
            format!(
                "-Dfabric.modsFolder={}",
                Path::new("/g").join("mods").display()
            )
        );
        assert_eq!(out.len(), 3);
    }
}

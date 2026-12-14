//! Hippo's own in-game features, switched on and off from the launcher.
//!
//! The launcher writes the switches to `config/hippo/launcher-settings.json` in every Hippo game
//! folder. The in-game mod watches that file, so a change applies straight away, even while the
//! game is running. The mod writes what it is currently using to `current-settings.json` beside
//! it, which is what this page shows when it opens.

use std::collections::BTreeMap;
use std::path::PathBuf;

use freya::prelude::*;

use crate::components::{IconType, ScrollArea, toggle_controlled};
use crate::theme::{colors, text_size};
use crate::view::app::settings::settings_row;

struct Feature {
    key: &'static str,
    title: &'static str,
    description: &'static str,
    default: bool,
}

const fn feature(key: &'static str, title: &'static str, description: &'static str, default: bool) -> Feature {
    Feature { key, title, description, default }
}

struct Section {
    title: &'static str,
    icon: IconType,
    features: &'static [Feature],
}

const SECTIONS: &[Section] = &[
    Section {
        title: "Capes and badges",
        icon: IconType::PaintPour,
        features: &[
            feature("PolyPlusConfig.showPolyPlusIndicator", "Hippo badges", "Show a hippo next to the names of other Hippo players.", true),
            feature("PolyPlusConfig.fullBrightHippoCapes", "Full-brightness Hippo capes", "Hippo capes look the same in shade or while standing still.", true),
            feature("PolyPlusConfig.showOfficialCapeInstead", "Show my Minecraft cape instead", "Other Hippo players see your official cape rather than your Hippo cape.", false),
            feature("PolyPlusCosmeticsConfig.nameplateAnimatedNames", "Animated names", "Let animated name styles play above players.", true),
        ],
    },
    Section {
        title: "Menus",
        icon: IconType::Sliders04,
        features: &[
            feature("PolyPlusConfig.dimInventoryBackground", "Darken behind inventories", "Darken and blur the game behind inventories and chests, like vanilla.", false),
            feature("PolyPlusMainMenuConfig.modernInGameMenus", "Modern in-game menus", "Hippo's look for the menus you open while playing.", true),
            feature("PolyPlusMainMenuConfig.panoramaInAllMenus", "Background in all menus", "Keep the menu background behind every menu, not just the title screen.", true),
            feature("PolyPlusMainMenuConfig.hideMainMenuFooter", "Hide the title screen footer", "Hide the version and copyright line at the bottom.", false),
            feature("PolyPlusPauseConfig.pauseVignette", "Pause menu vignette", "Darken the edges of the screen behind the pause menu.", true),
            feature("PolyPlusPauseConfig.compactPauseMenuPanel", "Compact pause menu", "Smaller buttons in the pause menu.", false),
        ],
    },
    Section {
        title: "Chat and window",
        icon: IconType::Globe01,
        features: &[
            feature("PolyPlusConfig.showChatEmoji", "Chat emoji", "Show emoji in chat and the emoji picker.", true),
            feature("PolyPlusConfig.oneClientWindowTitle", "Hippo window title", "Show Hippo Client and your version in the game window title.", true),
            feature("PolyPlusConfig.disableNarratorWhileMuted", "Quiet narrator when muted", "Keep the narrator quiet while the game is muted.", true),
        ],
    },
    Section {
        title: "Notifications",
        icon: IconType::File02,
        features: &[
            feature("PolyPlusConfig.badModWarnings", "Problem mod warnings", "Warn when a mod is known to cause problems.", true),
            feature("PolyPlusConfig.packVersionWarnings", "Resource pack warnings", "Warn when a resource pack was made for another version.", true),
            feature("PolyPlusConfig.ramAdviceNotifications", "RAM advice", "Suggest a memory change when the current amount slows the game down.", false),
            feature("PolyPlusConfig.startupTimeNotification", "Startup time", "Say how long the game took to start.", false),
        ],
    },
    Section {
        title: "Party voice",
        icon: IconType::DownloadCloud02,
        features: &[
            feature("PolyPlusConfig.voiceEnabled", "Party voice", "Talk with your party in game.", true),
            feature("PolyPlusConfig.voiceNoiseSuppression", "Noise suppression", "Filter background noise from your microphone.", true),
        ],
    },
];

const LAUNCHER_FILE: &str = "launcher-settings.json";
const CURRENT_FILE: &str = "current-settings.json";

/// Every game folder a Hippo instance can use: the shared one and each instance with its own
fn game_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(shared) = oneclient_common::paths::shared_minecraft_dir() {
        dirs.push(shared);
    }
    if let Ok(clusters) = oneclient_common::paths::clusters_dir()
        && let Ok(entries) = std::fs::read_dir(clusters)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.join(oneclient_common::paths::DEDICATED_MARKER).exists() {
                dirs.push(path);
            }
        }
    }
    if let Ok(groups) = oneclient_common::paths::shared_groups_dir()
        && let Ok(entries) = std::fs::read_dir(groups)
    {
        dirs.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    }
    dirs
}

fn read_map(path: &std::path::Path) -> BTreeMap<String, bool> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// What the switches show: the defaults, then what a game last reported, then what was set here
fn load() -> BTreeMap<String, bool> {
    let mut values: BTreeMap<String, bool> = SECTIONS
        .iter()
        .flat_map(|s| s.features.iter())
        .map(|f| (f.key.to_string(), f.default))
        .collect();
    let shared = oneclient_common::paths::shared_minecraft_dir().ok();
    if let Some(dir) = shared {
        let hippo = dir.join("config").join("hippo");
        for (key, value) in read_map(&hippo.join(CURRENT_FILE)) {
            if values.contains_key(&key) {
                values.insert(key, value);
            }
        }
        for (key, value) in read_map(&hippo.join(LAUNCHER_FILE)) {
            if values.contains_key(&key) {
                values.insert(key, value);
            }
        }
    }
    values
}

fn save(values: &BTreeMap<String, bool>) {
    let Ok(json) = serde_json::to_vec_pretty(values) else {
        return;
    };
    for dir in game_dirs() {
        let hippo = dir.join("config").join("hippo");
        if let Err(err) = std::fs::create_dir_all(&hippo)
            .and_then(|()| std::fs::write(hippo.join(LAUNCHER_FILE), &json))
        {
            tracing::warn!(%err, dir = %hippo.display(), "could not save Hippo feature switches");
        }
    }
}

#[derive(PartialEq)]
pub struct HippoMods;

impl Component for HippoMods {
    fn render(&self) -> impl IntoElement {
        let values = use_state(load);

        let mut body = rect()
            .vertical()
            .width(Size::fill())
            .padding(Gaps::new(0., 40., 40., 40.))
            .spacing(24.)
            .child(header());

        for section in SECTIONS {
            let mut rows = rect().vertical().width(Size::fill()).spacing(8.).child(
                label()
                    .text(section.title)
                    .font_size(text_size(15.))
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(colors::fg_primary()),
            );
            for feature in section.features {
                let key = feature.key;
                let on = values.read().get(key).copied().unwrap_or(feature.default);
                let mut values = values;
                let on_toggle: EventHandler<()> = (move |()| {
                    let mut next = values.read().clone();
                    next.insert(key.to_string(), !on);
                    save(&next);
                    values.set(next);
                })
                .into();
                rows = rows.child(settings_row(
                    section.icon,
                    feature.title,
                    feature.description,
                    toggle_controlled(on, on_toggle),
                ));
            }
            body = body.child(rows);
        }

        body = body.child(
            label()
                .text("Each feature's full settings and the HUD editor are in game: press Right Shift.")
                .font_size(text_size(12.))
                .color(colors::fg_secondary()),
        );

        rect()
            .vertical()
            .width(Size::fill())
            .height(Size::fill())
            .overflow(Overflow::Clip)
            .child(ScrollArea::new().width(Size::fill()).height(Size::fill()).child(body))
    }
}

fn header() -> Element {
    rect()
        .vertical()
        .spacing(2.)
        .child(
            label()
                .text("Mods")
                .font_size(text_size(32.))
                .font_weight(FontWeight::BOLD)
                .color(colors::fg_primary()),
        )
        .child(
            label()
                .text("Hippo Client's built-in features. Changes apply straight away, even while you're playing.")
                .font_size(text_size(13.))
                .color(colors::fg_secondary()),
        )
        .into_element()
}

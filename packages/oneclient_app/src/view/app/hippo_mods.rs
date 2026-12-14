//! Hippo's own in-game features, switched on and off from the launcher.
//!
//! The launcher writes the switches to `config/hippo/launcher-settings.json` in every Hippo game
//! folder. The in-game mod watches that file, so a change applies straight away, even while the
//! game is running. The mod writes what it is currently using to `current-settings.json` beside
//! it, which is what this page shows when it opens.

use std::collections::BTreeMap;
use std::path::PathBuf;

use freya::prelude::*;

use crate::components::{Button, IconType, ScrollArea, TextInput, toggle_controlled};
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
    // Keep every other setting already written, so the switches and "All settings" share one file
    let mut all = read_all();
    for (key, value) in values {
        all.insert(key.clone(), serde_json::Value::Bool(*value));
    }
    write_all(&all);
}

fn read_all() -> serde_json::Map<String, serde_json::Value> {
    oneclient_common::paths::shared_minecraft_dir()
        .ok()
        .and_then(|dir| std::fs::read(dir.join("config").join("hippo").join(LAUNCHER_FILE)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn set_one(key: &str, value: serde_json::Value) {
    let mut all = read_all();
    all.insert(key.to_string(), value);
    write_all(&all);
}

/// Asks a running game to open something; a game that isn't running ignores it
fn send_command(open: &str) {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let json = serde_json::json!({ "id": id, "open": open }).to_string();
    for dir in game_dirs() {
        let hippo = dir.join("config").join("hippo");
        let _ = std::fs::create_dir_all(&hippo).and_then(|()| std::fs::write(hippo.join("launcher-command.json"), &json));
    }
}

#[derive(Clone, PartialEq, serde::Deserialize)]
struct SchemaSetting {
    key: String,
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    subcategory: Option<String>,
    kind: String,
    #[serde(default)]
    value: Option<serde_json::Value>,
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
    #[serde(default)]
    options: Option<Vec<String>>,
}

#[derive(Clone, PartialEq, serde::Deserialize)]
struct SchemaConfig {
    id: String,
    title: String,
    settings: Vec<SchemaSetting>,
}

/// Every Hippo setting, as the game last described them; empty until Hippo has run once
fn load_schema() -> Vec<SchemaConfig> {
    let Some(dir) = oneclient_common::paths::shared_minecraft_dir().ok() else {
        return Vec::new();
    };
    let hippo = dir.join("config").join("hippo");
    let mut configs: Vec<SchemaConfig> = std::fs::read(hippo.join("settings-schema.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    // What was changed here since the game last ran wins over what the game last reported
    let pending = read_all();
    for config in &mut configs {
        for setting in &mut config.settings {
            if let Some(value) = pending.get(&setting.key) {
                setting.value = Some(value.clone());
            }
        }
    }
    configs
}

fn write_all(all: &serde_json::Map<String, serde_json::Value>) {
    let Ok(json) = serde_json::to_vec_pretty(all) else {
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
            rect()
                .vertical()
                .spacing(8.)
                .child(
                    label()
                        .text("HUD")
                        .font_size(text_size(15.))
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(colors::fg_primary()),
                )
                .child(
                    rect()
                        .horizontal()
                        .spacing(10.)
                        .cross_align(Alignment::Center)
                        .child(
                            Button::new()
                                .primary()
                                .on_press(move |_| send_command("hud"))
                                .child(label().text("Open the HUD editor")),
                        )
                        .child(
                            Button::new()
                                .secondary()
                                .on_press(move |_| send_command("settings"))
                                .child(label().text("Open settings in game")),
                        ),
                )
                .child(
                    label()
                        .text("These open in the game while it's running.")
                        .font_size(text_size(12.))
                        .color(colors::fg_secondary()),
                ),
        );

        let schema = use_state(load_schema);
        let mut open_config = use_state(|| None::<String>);
        let configs = schema.read().clone();
        if configs.is_empty() {
            body = body.child(
                label()
                    .text("Every other setting shows up here after you start Hippo once.")
                    .font_size(text_size(12.))
                    .color(colors::fg_secondary()),
            );
        } else {
            let mut list = rect().vertical().spacing(8.).child(
                label()
                    .text("All settings")
                    .font_size(text_size(15.))
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(colors::fg_primary()),
            );
            for config in configs {
                let id = config.id.clone();
                let expanded = open_config.read().as_deref() == Some(id.as_str());
                list = list.child(
                    Button::new()
                        .secondary()
                        .on_press(move |_| {
                            let now = open_config.read().as_deref() == Some(id.as_str());
                            open_config.set(if now { None } else { Some(id.clone()) });
                        })
                        .child(label().text(format!(
                            "{} {} ({} settings)",
                            if expanded { "▾" } else { "▸" },
                            config.title,
                            config.settings.len()
                        ))),
                );
                if expanded {
                    let mut last_group: Option<String> = None;
                    for setting in config.settings {
                        if setting.subcategory != last_group {
                            last_group = setting.subcategory.clone();
                            if let Some(group) = &last_group {
                                list = list.child(
                                    label()
                                        .text(group.clone())
                                        .font_size(text_size(13.))
                                        .font_weight(FontWeight::SEMI_BOLD)
                                        .color(colors::fg_secondary()),
                                );
                            }
                        }
                        list = list.child(SettingRow { setting });
                    }
                }
            }
            body = body.child(list);
        }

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

#[derive(PartialEq)]
struct SettingRow {
    setting: SchemaSetting,
}

impl Component for SettingRow {
    fn render(&self) -> impl IntoElement {
        let setting = self.setting.clone();
        let mut value = use_state(|| setting.value.clone().unwrap_or(serde_json::Value::Null));
        let mut draft = use_state(|| match &setting.value {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => String::new(),
        });
        let key = setting.key.clone();

        let control: Element = match setting.kind.as_str() {
            "switch" => {
                let on = value.read().as_bool().unwrap_or(false);
                let key = key.clone();
                let on_toggle: EventHandler<()> = (move |()| {
                    set_one(&key, serde_json::Value::Bool(!on));
                    value.set(serde_json::Value::Bool(!on));
                })
                .into();
                toggle_controlled(on, on_toggle).into_element()
            }
            "dropdown" => {
                let options = setting.options.clone().unwrap_or_default();
                let index = value.read().as_i64().unwrap_or(0).max(0) as usize;
                let shown = options.get(index).cloned().unwrap_or_else(|| index.to_string());
                let key = key.clone();
                let count = options.len().max(1);
                Button::new()
                    .secondary()
                    .on_press(move |_| {
                        let next = ((index + 1) % count) as i64;
                        set_one(&key, serde_json::Value::from(next));
                        value.set(serde_json::Value::from(next));
                    })
                    .child(label().text(format!("{shown}  ▸")))
                    .into_element()
            }
            "slider" | "number" => {
                let key = key.clone();
                let (min, max) = (setting.min, setting.max);
                let whole = value.read().as_i64().is_some() && !value.read().to_string().contains('.');
                TextInput::new(draft)
                    .compact()
                    .on_submit(move |text: String| {
                        let Ok(mut number) = text.trim().parse::<f64>() else { return };
                        if let Some(min) = min {
                            number = number.max(min);
                        }
                        if let Some(max) = max {
                            number = number.min(max);
                        }
                        let json = if whole {
                            serde_json::Value::from(number.round() as i64)
                        } else {
                            serde_json::Value::from(number)
                        };
                        set_one(&key, json.clone());
                        draft.set(json.to_string());
                        value.set(json);
                    })
                    .into_element()
            }
            _ => {
                let key = key.clone();
                TextInput::new(draft)
                    .compact()
                    .on_submit(move |text: String| {
                        set_one(&key, serde_json::Value::String(text.clone()));
                        value.set(serde_json::Value::String(text));
                    })
                    .into_element()
            }
        };

        let range = match (setting.kind.as_str(), setting.min, setting.max) {
            ("slider" | "number", Some(min), Some(max)) => format!(" ({min} to {max}, press Enter)"),
            ("slider" | "number" | "text", _, _) => " (press Enter)".to_string(),
            _ => String::new(),
        };

        rect()
            .horizontal()
            .width(Size::fill())
            .spacing(12.)
            .padding(Gaps::new_symmetric(6., 12.))
            .cross_align(Alignment::Center)
            .child(
                rect()
                    .vertical()
                    .width(Size::flex(1.))
                    .spacing(2.)
                    .child(
                        label()
                            .text(format!("{}{range}", setting.title))
                            .font_size(text_size(13.))
                            .color(colors::fg_primary()),
                    )
                    .maybe_child(setting.description.clone().filter(|d| !d.is_empty()).map(|d| {
                        label()
                            .text(d)
                            .font_size(text_size(11.))
                            .color(colors::fg_secondary())
                            .into_element()
                    })),
            )
            .child(rect().width(Size::px(200.)).main_align(Alignment::End).child(control))
    }
}

//! Hippo's own in-game features, switched on and off from the launcher.
//!
//! The launcher writes the switches to `config/hippo/launcher-settings.json` in every Hippo game
//! folder. The in-game mod watches that file, so a change applies straight away, even while the
//! game is running. The mod writes what it is currently using to `current-settings.json` beside
//! it, which is what this page shows when it opens.

use std::collections::BTreeMap;
use std::path::PathBuf;

use freya::prelude::*;

use crate::components::{Button, Icon, IconType, ScrollArea, TextInput, toggle_controlled};
use crate::theme::{colors, text_size};
use crate::ui::border_all_color;

struct Feature {
    key: &'static str,
    title: &'static str,
    description: &'static str,
    default: bool,
    icon: IconType,
}

const fn feature(key: &'static str, title: &'static str, description: &'static str, default: bool, icon: IconType) -> Feature {
    Feature { key, title, description, default, icon }
}

struct Section {
    title: &'static str,
    features: &'static [Feature],
}

const SECTIONS: &[Section] = &[
    Section {
        title: "Capes and badges",
        features: &[
            feature("PolyPlusConfig.showPolyPlusIndicator", "Hippo badges", "Show a hippo next to the names of other Hippo players.", true, IconType::IconLogo),
            feature("PolyPlusConfig.fullBrightHippoCapes", "Full-brightness Hippo capes", "Hippo capes look the same in shade or while standing still.", true, IconType::Moon01),
            feature("PolyPlusConfig.showOfficialCapeInstead", "Show my Minecraft cape instead", "Other Hippo players see your official cape rather than your Hippo cape.", false, IconType::Eye),
            feature("PolyPlusCosmeticsConfig.nameplateAnimatedNames", "Animated names", "Let animated name styles play above players.", true, IconType::Brush01),
        ],
    },
    Section {
        title: "Menus",
        features: &[
            feature("PolyPlusConfig.dimInventoryBackground", "Darken behind inventories", "Darken and blur the game behind inventories and chests, like vanilla.", false, IconType::Square),
            feature("PolyPlusMainMenuConfig.modernInGameMenus", "Modern in-game menus", "Hippo's look for the menus you open while playing.", true, IconType::LayersThree01),
            feature("PolyPlusMainMenuConfig.panoramaInAllMenus", "Background in all menus", "Keep the menu background behind every menu, not just the title screen.", true, IconType::Colors),
            feature("PolyPlusMainMenuConfig.hideMainMenuFooter", "Hide the title screen footer", "Hide the version and copyright line at the bottom.", false, IconType::LayoutTop),
            feature("PolyPlusPauseConfig.pauseVignette", "Pause menu vignette", "Darken the edges of the screen behind the pause menu.", true, IconType::PaintPour),
            feature("PolyPlusPauseConfig.compactPauseMenuPanel", "Compact pause menu", "Smaller buttons in the pause menu.", false, IconType::LayoutRight),
        ],
    },
    Section {
        title: "Chat and window",
        features: &[
            feature("PolyPlusConfig.showChatEmoji", "Chat emoji", "Show emoji in chat and the emoji picker.", true, IconType::FaceSmile),
            feature("PolyPlusConfig.oneClientWindowTitle", "Hippo window title", "Show Hippo Client and your version in the game window title.", true, IconType::Maximize01),
            feature("PolyPlusConfig.disableNarratorWhileMuted", "Quiet narrator when muted", "Keep the narrator quiet while the game is muted.", true, IconType::MessageTextSquare01),
        ],
    },
    Section {
        title: "Notifications",
        features: &[
            feature("PolyPlusConfig.badModWarnings", "Problem mod warnings", "Warn when a mod is known to cause problems.", true, IconType::AlertTriangle),
            feature("PolyPlusConfig.packVersionWarnings", "Resource pack warnings", "Warn when a resource pack was made for another version.", true, IconType::FileX02),
            feature("PolyPlusConfig.ramAdviceNotifications", "RAM advice", "Suggest a memory change when the current amount slows the game down.", false, IconType::Database01),
            feature("PolyPlusConfig.startupTimeNotification", "Startup time", "Say how long the game took to start.", false, IconType::ClockRewind),
        ],
    },
];

/// Every Hippo setting, shipped with the launcher so they're editable before the game has run
const BUNDLED_SCHEMA: &str = include_str!("../../../resources/hippo-settings-schema.json");

const LAUNCHER_FILE: &str = "launcher-settings.json";
const CURRENT_FILE: &str = "current-settings.json";

/// Every game folder a Hippo instance can use: the shared one and each instance with its own
pub(crate) fn game_dirs() -> Vec<PathBuf> {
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

/// Every Hippo setting: as the game last described them, or the list shipped with the launcher
fn load_schema() -> Vec<SchemaConfig> {
    let from_game: Option<Vec<SchemaConfig>> = oneclient_common::paths::shared_minecraft_dir()
        .ok()
        .and_then(|dir| std::fs::read(dir.join("config").join("hippo").join("settings-schema.json")).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(|configs: &Vec<SchemaConfig>| !configs.is_empty());
    let mut configs = from_game.unwrap_or_else(|| serde_json::from_str(BUNDLED_SCHEMA).unwrap_or_default());
    // Party and voice aren't part of Hippo
    for config in &mut configs {
        config.settings.retain(|s| {
            let words = format!("{} {}", s.key, s.subcategory.clone().unwrap_or_default()).to_lowercase();
            !words.contains("voice") && !words.contains("party")
        });
    }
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
        let search = use_state(String::new);
        let mut open_config = use_state(|| None::<String>);
        let schema = use_state(load_schema);
        let mut running = use_state(|| false);

        use_hook(move || {
            spawn(async move {
                loop {
                    let now = crate::launcher::state().is_ok_and(|s| !s.games.running_ids().is_empty());
                    if now != *running.peek() {
                        running.set(now);
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
            });
        });

        let query = search.read().trim().to_lowercase();
        let matches = |title: &str, description: &str| {
            query.is_empty() || title.to_lowercase().contains(&query) || description.to_lowercase().contains(&query)
        };

        let mut body = rect()
            .vertical()
            .width(Size::fill())
            .padding(Gaps::new(0., 40., 40., 40.))
            .spacing(20.)
            .child(header())
            .child(
                rect()
                    .horizontal()
                    .spacing(8.)
                    .cross_align(Alignment::Center)
                    .child(Icon::new(IconType::SearchMd).size(18.).color(colors::fg_secondary()))
                    .child(Input::new(search).placeholder("Search features and settings").width(Size::px(360.))),
            );

        let configs = schema.read().clone();
        for section in SECTIONS {
            let shown: Vec<&Feature> = section.features.iter().filter(|f| matches(f.title, f.description)).collect();
            if shown.is_empty() {
                continue;
            }
            body = body.child(
                label()
                    .text(section.title)
                    .font_size(text_size(15.))
                    .font_weight(FontWeight::SEMI_BOLD)
                    .color(colors::fg_primary()),
            );
            // One wrapping row: Freya works out how many cards fit and how tall each line is,
            // so sections never overlap at any window width
            let mut grid = rect()
                .horizontal()
                .width(Size::fill())
                .content(Content::Wrap { wrap_spacing: Some(12.) })
                .spacing(12.);
            let mut options_here: Option<String> = None;
            for f in shown.iter() {
                let key = f.key;
                let on = values.read().get(key).copied().unwrap_or(f.default);
                let config_id = key.split('.').next().unwrap_or_default().to_string();
                if open_config.read().as_deref() == Some(key) {
                    options_here = Some(config_id.clone());
                }
                let mut values = values;
                grid = grid.child(feature_card(
                    f,
                    on,
                    move || {
                        let mut next = values.read().clone();
                        next.insert(key.to_string(), !on);
                        save(&next);
                        values.set(next);
                    },
                    move || {
                        let now = open_config.read().as_deref() == Some(key);
                        open_config.set(if now { None } else { Some(key.to_string()) });
                    },
                ));
            }
            body = body.child(grid);
            // A card's OPTIONS opens its settings right under its section
            if let Some(id) = options_here
                && let Some(config) = configs.iter().find(|c| c.id == id)
            {
                body = body.child(options_panel(config.clone(), &query));
            }
        }

        // Settings that match a search but don't belong to a card
        if !query.is_empty() {
            for config in &configs {
                let hits: Vec<SchemaSetting> = config
                    .settings
                    .iter()
                    .filter(|s| matches(&s.title, s.description.as_deref().unwrap_or_default()))
                    .cloned()
                    .collect();
                if !hits.is_empty() {
                    body = body.child(options_panel(SchemaConfig { id: config.id.clone(), title: config.title.clone(), settings: hits }, ""));
                }
            }
        }

        // HUD: only useful while the game is running
        let hud = rect().vertical().spacing(8.).child(
            label()
                .text("HUD")
                .font_size(text_size(15.))
                .font_weight(FontWeight::SEMI_BOLD)
                .color(colors::fg_primary()),
        );
        body = body.child(if *running.read() {
            hud.child(
                rect()
                    .horizontal()
                    .spacing(10.)
                    .child(Button::new().primary().on_press(move |_| send_command("hud")).child(label().text("Open the HUD editor")))
                    .child(Button::new().secondary().on_press(move |_| send_command("settings")).child(label().text("Open settings in game"))),
            )
        } else {
            hud.child(
                label()
                    .text("Start the game to edit your HUD.")
                    .font_size(text_size(12.))
                    .color(colors::fg_secondary()),
            )
        });

        rect()
            .vertical()
            .width(Size::fill())
            .height(Size::fill())
            .overflow(Overflow::Clip)
            .child(ScrollArea::new().width(Size::fill()).height(Size::fill()).child(body))
    }
}

/// A square card like Hippo's in-game mods menu: icon and name, an OPTIONS bar, and a full-width
/// green ENABLED or red DISABLED bar that switches it
fn feature_card(f: &Feature, on: bool, mut toggle: impl FnMut() + 'static, mut options: impl FnMut() + 'static) -> Element {
    let bar = |text: &str| label().text(text.to_string()).font_size(text_size(12.)).font_weight(FontWeight::BOLD).color(Color::WHITE);
    rect()
        .vertical()
        // Fixed body height and no card height: the card is exactly body + both bars tall, so the
        // grid reserves the right space (a flex body without a flex parent filled the whole card)
        .width(Size::px(150.))
        .background(colors::ghost_overlay())
        .border(border_all_color(1., colors::component_border()))
        .child(
            rect()
                .vertical()
                .width(Size::fill())
                .height(Size::px(118.))
                .padding(Gaps::new_all(10.))
                .spacing(10.)
                .main_align(Alignment::Center)
                .cross_align(Alignment::Center)
                .child(Icon::new(f.icon).size(34.).color(colors::fg_primary()))
                .child(
                    label()
                        .text(f.title)
                        .width(Size::fill())
                        .font_size(text_size(13.))
                        .font_weight(FontWeight::SEMI_BOLD)
                        .color(colors::fg_primary())
                        .text_align(TextAlign::Center)
                        .max_lines(2),
                ),
        )
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(26.))
                .background(colors::component_border())
                .main_align(Alignment::Center)
                .cross_align(Alignment::Center)
                .on_press(move |_| options())
                .child(bar("OPTIONS")),
        )
        .child(
            rect()
                .width(Size::fill())
                .height(Size::px(30.))
                .background(if on { Color::from_rgb(47, 179, 90) } else { Color::from_rgb(200, 55, 55) })
                .main_align(Alignment::Center)
                .cross_align(Alignment::Center)
                .on_press(move |_| toggle())
                .child(bar(if on { "ENABLED" } else { "DISABLED" })),
        )
        .into_element()
}

fn options_panel(config: SchemaConfig, query: &str) -> Element {
    let mut list = rect()
        .vertical()
        .width(Size::fill())
        .spacing(4.)
        .padding(Gaps::new_all(10.))
        .background(colors::ghost_overlay())
        .border(border_all_color(1., colors::component_border()))
        .child(
            label()
                .text(config.title.clone())
                .font_size(text_size(14.))
                .font_weight(FontWeight::SEMI_BOLD)
                .color(colors::fg_primary()),
        );
    let mut last_group: Option<String> = None;
    for setting in config.settings {
        let text = format!("{} {}", setting.title, setting.description.clone().unwrap_or_default()).to_lowercase();
        if !query.is_empty() && !text.contains(query) {
            continue;
        }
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
    list.into_element()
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

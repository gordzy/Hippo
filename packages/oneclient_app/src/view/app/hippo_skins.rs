//! Skins and capes, laid out like the official launcher: your current skin walking in 3D on the
//! left (drag to turn it), a library of skins on the right (yours plus Minecraft's defaults), then
//! your Minecraft capes and your Hippo capes.

use std::collections::HashMap;
use std::path::PathBuf;

use bytes::Bytes;
use freya::elements::image::{ImageHandle, image};
use freya::engine::prelude::AlphaType;
use freya::prelude::*;
use oneclient_mc::{MojangFullPlayerProfile, SkinVariant};

use super::hippo_cape_api as hippo;
use super::skin_render::{self, Texture};
use crate::components::{Button, ScrollArea};
use crate::theme::{colors, rounded, text_size};
use crate::ui::border_all_color;

const YAW: f32 = -0.45;
const PITCH: f32 = 0.12;
const BIG: (u32, u32) = (260, 440);
const CARD: (u32, u32) = (110, 180);
const DEFAULTS: [(&str, bool); 9] = [
    ("steve", false),
    ("alex", true),
    ("zuri", false),
    ("sunny", false),
    ("noor", true),
    ("makena", true),
    ("kai", false),
    ("ari", true),
    ("efe", true),
];

fn handle(rgba: Vec<u8>, (w, h): (u32, u32)) -> Option<ImageHandle> {
    ImageHandle::from_rgba(w, h, Bytes::from(rgba), AlphaType::Unpremul)
}

fn figure(skin: &Texture, slim: bool, cape: Option<&Texture>, yaw: f32, walk: Option<f32>, size: (u32, u32)) -> Option<ImageHandle> {
    handle(skin_render::render(skin, slim, cape, yaw, PITCH, walk, size.0, size.1), size)
}

fn shown(h: Option<ImageHandle>, (w, hgt): (u32, u32)) -> Element {
    let mut frame = rect().width(Size::px(w as f32)).height(Size::px(hgt as f32));
    if let Some(h) = h {
        frame = frame.child(
            image(h)
                .width(Size::px(w as f32))
                .height(Size::px(hgt as f32))
                .aspect_ratio(AspectRatio::None)
                .sampling_mode(SamplingMode::Nearest),
        );
    }
    frame.into_element()
}

// ---- The skin library on disk: hippo/skins/*.png, names in names.json ----

fn library_dir() -> Option<PathBuf> {
    oneclient_common::paths::data_dir().ok().map(|dir| dir.join("hippo").join("skins"))
}

fn names() -> HashMap<String, String> {
    library_dir()
        .and_then(|d| std::fs::read(d.join("names.json")).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_names(map: &HashMap<String, String>) {
    if let (Some(dir), Ok(json)) = (library_dir(), serde_json::to_vec_pretty(map)) {
        let _ = std::fs::write(dir.join("names.json"), json);
    }
}

#[derive(Clone)]
struct Entry {
    name: String,
    png: Vec<u8>,
    slim: bool,
    /// File name in the library; `None` for Minecraft's default skins
    file: Option<String>,
    preview: Option<ImageHandle>,
}

fn library() -> Vec<Entry> {
    let Some(dir) = library_dir() else { return Vec::new() };
    let names = names();
    let mut found: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "png"))
        .filter_map(|p| Some((std::fs::metadata(&p).and_then(|m| m.modified()).ok()?, p)))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found
        .into_iter()
        .take(24)
        .filter_map(|(_, p)| {
            let file = p.file_name()?.to_string_lossy().to_string();
            let png = std::fs::read(&p).ok()?;
            let slim = file.trim_end_matches(".png").ends_with("-slim");
            let tex = Texture::decode(&png)?;
            Some(Entry {
                name: names.get(&file).cloned().unwrap_or_else(|| "<unnamed skin>".into()),
                preview: figure(&tex, slim, None, YAW, None, CARD),
                png,
                slim,
                file: Some(file),
            })
        })
        .collect()
}

fn keep_in_library(png: &[u8], slim: bool, name: Option<&str>) {
    let Some(dir) = library_dir() else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    // Named by content, so the same skin is only kept once
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in png {
        hash = (hash ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    let file = format!("{hash:016x}{}.png", if slim { "-slim" } else { "" });
    let _ = std::fs::write(dir.join(&file), png);
    if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
        let mut map = names();
        map.insert(file, name.trim().to_string());
        save_names(&map);
    }
}

/// Minecraft's default skins, read from the installed 1.21.11 game (not bundled with Hippo)
async fn default_skins() -> Vec<Entry> {
    let Ok(versions) = oneclient_common::paths::versions_dir() else { return Vec::new() };
    let jar = std::fs::read_dir(&versions)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("1.21.11"))
        .map(|e| e.path().join(format!("{}.jar", e.file_name().to_string_lossy())))
        .find(|p| p.is_file());
    let Some(jar) = jar else { return Vec::new() };
    let Ok(zip) = async_zip::tokio::read::fs::ZipFileReader::new(&jar).await else { return Vec::new() };
    let mut out = Vec::new();
    for (name, slim) in DEFAULTS {
        let want = format!("assets/minecraft/textures/entity/player/{}/{name}.png", if slim { "slim" } else { "wide" });
        let Some(index) = zip.file().entries().iter().position(|e| e.filename().as_str().is_ok_and(|f| f == want)) else {
            continue;
        };
        let mut png = Vec::new();
        let Ok(mut reader) = zip.reader_with_entry(index).await else { continue };
        if reader.read_to_end_checked(&mut png).await.is_err() {
            continue;
        }
        let Some(tex) = Texture::decode(&png) else { continue };
        let mut title = name.to_string();
        title[..1].make_ascii_uppercase();
        out.push(Entry { name: title, preview: figure(&tex, slim, None, YAW, None, CARD), png, slim, file: None });
    }
    out
}

// ---- Account and downloads ----

async fn signed_in() -> Result<(String, String), String> {
    let state = crate::launcher::state().map_err(|e| e.to_string())?;
    let account = state
        .auth
        .default_account_for_launch()
        .await
        .map_err(|e| e.to_string())?
        .filter(|a| a.is_microsoft() && !a.access_token.is_empty())
        .ok_or_else(|| "Sign in with a Microsoft account to change your skin.".to_string())?;
    Ok((account.access_token.clone(), account.id.to_string()))
}

async fn download(url: &str) -> Option<Vec<u8>> {
    let state = crate::launcher::state().ok()?;
    let response = state.services.requester.http().get(url.replace("http://", "https://")).send().await.ok()?;
    response.bytes().await.ok().map(|b| b.to_vec())
}

#[derive(Clone, Default)]
struct Mine {
    profile: Option<MojangFullPlayerProfile>,
    uuid: String,
    skin: Option<Texture>,
    skin_png: Vec<u8>,
    slim: bool,
    /// Official capes by id: texture and flat preview
    capes: Vec<(String, String, bool, Option<Texture>, Option<ImageHandle>)>,
    /// Hippo capes: version, wearing, texture, flat preview
    hippo: Vec<(u64, bool, Option<Texture>, Option<ImageHandle>)>,
    error: Option<String>,
}

fn cape_card_image(tex: &Texture) -> Option<ImageHandle> {
    handle(skin_render::cape_face(tex, 6), (60, 96))
}

async fn load_mine() -> Mine {
    let (token, uuid) = match signed_in().await {
        Ok(t) => t,
        Err(error) => return Mine { error: Some(error), ..Mine::default() },
    };
    let Ok(state) = crate::launcher::state() else { return Mine::default() };
    let profile = match oneclient_mc::fetch_logged_in_profile(&state.services.requester, &token).await {
        Ok(p) => p,
        Err(err) => return Mine { error: Some(err.to_string()), ..Mine::default() },
    };
    let active = profile.skins.iter().find(|s| s.state == "ACTIVE").cloned();
    let skin_png = match &active {
        Some(s) => download(&s.url).await.unwrap_or_default(),
        None => Vec::new(),
    };
    let mut capes = Vec::new();
    for cape in &profile.capes {
        let tex = download(&cape.url).await.and_then(|b| Texture::decode(&b));
        let preview = tex.as_ref().and_then(cape_card_image);
        capes.push((cape.id.clone(), cape.alias.clone(), cape.state == "ACTIVE", tex, preview));
    }
    let mut saved = Vec::new();
    for entry in hippo::history(&uuid).await.unwrap_or_default() {
        let tex = match hippo::download(&uuid, entry.version).await {
            Some(bytes) => hippo::read(&bytes).and_then(|f| hippo::frame_texture(&f, 0)).and_then(Texture::from_rgba),
            None => None,
        };
        let preview = tex.as_ref().and_then(cape_card_image);
        saved.push((entry.version, entry.wearing, tex, preview));
    }
    Mine {
        slim: active.is_some_and(|s| s.variant == SkinVariant::Slim),
        skin: Texture::decode(&skin_png),
        skin_png,
        profile: Some(profile),
        uuid,
        capes,
        hippo: saved,
        error: None,
    }
}

#[derive(PartialEq)]
pub struct HippoSkins;

impl Component for HippoSkins {
    fn render(&self) -> impl IntoElement {
        let mut mine = use_state(Mine::default);
        let mut note = use_state(String::new);
        let mut busy = use_state(|| false);
        let mut shelf = use_state(library);
        let mut defaults = use_state(Vec::<Entry>::new);
        let mut yaw = use_state(|| YAW);
        let mut drag_from = use_state(|| None::<f64>);
        let mut walk = use_state(|| 0f32);
        let mut hovered = use_state(|| None::<usize>);
        let mut editing = use_state(|| None::<usize>);
        let edit_name = use_state(String::new);
        let mut new_skin = use_state(|| None::<Vec<u8>>);
        let new_name = use_state(String::new);
        let mut new_slim = use_state(|| false);
        let lookup_name = use_state(String::new);
        let mut looked_up = use_state(|| None::<(String, Vec<u8>, bool)>);

        use_hook(move || {
            spawn(async move { mine.set(load_mine().await) });
            spawn(async move { defaults.set(default_skins().await) });
            // The current skin walks on a loop
            spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                    let next = (*walk.peek() + 0.16) % std::f32::consts::TAU;
                    walk.set(next);
                }
            });
        });

        let reload = move || spawn(async move { mine.set(load_mine().await) });

        let use_skin = move |png: Vec<u8>, slim: bool, name: Option<String>| {
            if *busy.read() {
                return;
            }
            spawn(async move {
                busy.set(true);
                note.set("Changing your skin...".to_string());
                let result = async {
                    let (token, _) = signed_in().await?;
                    let state = crate::launcher::state().map_err(|e| e.to_string())?;
                    let variant = if slim { SkinVariant::Slim } else { SkinVariant::Classic };
                    oneclient_mc::upload_skin(&state.services.requester, &token, png.clone(), variant)
                        .await
                        .map_err(|e| e.to_string())?;
                    keep_in_library(&png, slim, name.as_deref());
                    Ok::<(), String>(())
                }
                .await;
                match result {
                    Ok(()) => {
                        note.set("Skin changed. It shows in game next time you join a world or server.".into());
                        shelf.set(library());
                        mine.set(load_mine().await);
                    }
                    Err(err) => note.set(format!("Couldn't change your skin: {err}")),
                }
                busy.set(false);
            });
        };

        let official_cape = move |cape: Option<String>| {
            spawn(async move {
                let result = async {
                    let (token, _) = signed_in().await?;
                    let state = crate::launcher::state().map_err(|e| e.to_string())?;
                    match cape {
                        Some(id) => oneclient_mc::select_cape(&state.services.requester, &token, &id).await,
                        None => oneclient_mc::hide_cape(&state.services.requester, &token).await,
                    }
                    .map_err(|e| e.to_string())
                }
                .await;
                match result {
                    Ok(_) => {
                        note.set("Cape changed.".into());
                        reload();
                    }
                    Err(err) => note.set(format!("Couldn't change your cape: {err}")),
                }
            });
        };

        // 0 wear, 1 delete, 2 wear none, 3 upload
        let hippo_cape = move |action: u8, version: u64| {
            spawn(async move {
                let result = async {
                    let (token, uuid) = signed_in().await?;
                    match action {
                        0 => hippo::wear(&token, &uuid, version).await,
                        1 => hippo::delete(&token, &uuid, version).await,
                        2 => hippo::wear_none(&token, &uuid).await,
                        _ => {
                            let Some(file) = rfd::AsyncFileDialog::new()
                                .set_title("Pick a picture or GIF for your Hippo cape")
                                .add_filter("Pictures and GIFs", &["png", "jpg", "jpeg", "gif"])
                                .pick_file()
                                .await
                            else {
                                return Ok(());
                            };
                            note.set("Uploading your Hippo cape...".into());
                            let bytes = std::fs::read(file.path()).map_err(|e| e.to_string())?;
                            hippo::upload(&token, &uuid, &bytes).await
                        }
                    }
                }
                .await;
                match result {
                    Ok(()) => {
                        note.set("Hippo cape updated. Other Hippo players see it within a minute.".into());
                        reload();
                    }
                    Err(err) => note.set(format!("Couldn't change your Hippo cape: {err}")),
                }
            });
        };

        let lookup = move || {
            let name = lookup_name.read().trim().to_string();
            if name.is_empty() {
                return;
            }
            spawn(async move {
                let Ok(state) = crate::launcher::state() else { return };
                let client = &state.services.requester;
                let found = async {
                    let (uuid, _) = oneclient_mc::resolve_username(client, &name).await.ok()?;
                    let view = oneclient_mc::fetch_player_profile_view(client, &uuid, None).await.ok()?;
                    let png = download(&view.skin_url.clone()?).await?;
                    Some((view.username, png, view.is_slim))
                }
                .await;
                match found {
                    Some(found) => looked_up.set(Some(found)),
                    None => note.set(format!("Couldn't find a player called {name}.")),
                }
            });
        };

        let me = mine.read().clone();
        // The cape on the big player: the Hippo cape if wearing one, else the Minecraft one
        let worn_cape = me
            .hippo
            .iter()
            .find(|c| c.1)
            .and_then(|c| c.2.clone())
            .or_else(|| me.capes.iter().find(|c| c.2).and_then(|c| c.3.clone()));

        // ---- Current ----
        let big = me
            .skin
            .as_ref()
            .and_then(|tex| figure(tex, me.slim, worn_cape.as_ref(), *yaw.read(), Some(*walk.read()), BIG));
        let current_png = me.skin_png.clone();
        let current_slim = me.slim;
        let current = rect()
            .vertical()
            .width(Size::px(300.))
            .spacing(14.)
            .cross_align(Alignment::Center)
            .child(heading("Current", 18.))
            .child(
                rect()
                    .on_pointer_down(move |e: Event<PointerEventData>| drag_from.set(Some(e.global_location().x)))
                    .on_global_pointer_move(move |e: Event<PointerEventData>| {
                        let from = *drag_from.peek();
                        if let Some(from) = from {
                            let x = e.global_location().x;
                            let next = *yaw.peek() + ((x - from) as f32) * 0.012;
                            yaw.set(next);
                            drag_from.set(Some(x));
                        }
                    })
                    .on_global_pointer_up(move |_| drag_from.set(None))
                    .child(shown(big, BIG)),
            )
            .child(
                Button::new()
                    .primary()
                    .on_press(move |_| {
                        if !current_png.is_empty() {
                            keep_in_library(&current_png, current_slim, None);
                            shelf.set(library());
                        }
                    })
                    .child(label().text("Add to library")),
            )
            .child(small(note.read().clone(), colors::fg_primary()));

        // ---- Library ----
        let mut entries: Vec<Entry> = shelf.read().clone();
        entries.extend(defaults.read().iter().cloned());
        let mut cards: Vec<Element> = Vec::new();
        // The "+ New skin" card, or the form after picking a file
        cards.push(match new_skin.read().clone() {
            None => card_frame(
                rect()
                    .vertical()
                    .spacing(8.)
                    .main_align(Alignment::Center)
                    .cross_align(Alignment::Center)
                    .width(Size::fill())
                    .height(Size::fill())
                    .child(label().text("+").font_size(text_size(36.)).color(colors::fg_primary()))
                    .child(label().text("New skin").font_size(text_size(14.)).color(colors::fg_primary()))
                    .on_press(move |_| {
                        spawn(async move {
                            if let Some(file) = rfd::AsyncFileDialog::new()
                                .set_title("Pick a skin")
                                .add_filter("Skin", &["png"])
                                .pick_file()
                                .await
                            {
                                if let Ok(png) = std::fs::read(file.path()) {
                                    new_skin.set(Some(png));
                                }
                            }
                        });
                    })
                    .into_element(),
            ),
            Some(png) => {
                let preview = Texture::decode(&png).and_then(|t| figure(&t, *new_slim.read(), None, YAW, None, (70, 115)));
                let (png_a, png_b) = (png.clone(), png);
                card_frame(
                    rect()
                        .vertical()
                        .spacing(6.)
                        .cross_align(Alignment::Center)
                        .child(Input::new(new_name).placeholder("Name").width(Size::px(130.)))
                        .child(shown(preview, (70, 115)))
                        .child(
                            rect()
                                .horizontal()
                                .spacing(4.)
                                .child(toggle("Classic", !*new_slim.read(), move || new_slim.set(false)))
                                .child(toggle("Slim", *new_slim.read(), move || new_slim.set(true))),
                        )
                        .child(
                            rect()
                                .horizontal()
                                .spacing(4.)
                                .child(text_button("Save", move || {
                                    keep_in_library(&png_a, *new_slim.read(), Some(&new_name.read()));
                                    shelf.set(library());
                                    new_skin.set(None);
                                }))
                                .child(text_button("Use", move || {
                                    let name = new_name.read().clone();
                                    use_skin(png_b.clone(), *new_slim.read(), Some(name));
                                    new_skin.set(None);
                                }))
                                .child(text_button("Cancel", move || new_skin.set(None))),
                        )
                        .into_element(),
                )
            }
        });
        for (i, entry) in entries.into_iter().enumerate() {
            let is_hovered = *hovered.read() == Some(i);
            let is_current = entry.png == me.skin_png;
            let name_row: Element = if *editing.read() == Some(i) {
                let file = entry.file.clone();
                rect()
                    .horizontal()
                    .spacing(4.)
                    .child(Input::new(edit_name).width(Size::px(110.)))
                    .child(text_button("OK", move || {
                        if let Some(file) = &file {
                            let mut map = names();
                            map.insert(file.clone(), edit_name.read().trim().to_string());
                            save_names(&map);
                            shelf.set(library());
                        }
                        editing.set(None);
                    }))
                    .into_element()
            } else {
                label()
                    .text(entry.name.clone())
                    .font_size(text_size(13.))
                    .font_weight(FontWeight::BOLD)
                    .color(colors::fg_primary())
                    .max_lines(1)
                    .into_element()
            };
            let mut actions = rect().horizontal().spacing(4.).height(Size::px(26.));
            if is_hovered {
                let (png, slim, name) = (entry.png.clone(), entry.slim, entry.name.clone());
                actions = actions.child(text_button("Use", move || use_skin(png.clone(), slim, Some(name.clone()))));
                if let Some(file) = entry.file.clone() {
                    let current_name = entry.name.clone();
                    let mut edit_name = edit_name;
                    actions = actions
                        .child(text_button("Edit", move || {
                            edit_name.set(current_name.clone());
                            editing.set(Some(i));
                        }))
                        .child(text_button("Delete", move || {
                            if let Some(dir) = library_dir() {
                                let _ = std::fs::remove_file(dir.join(&file));
                                let mut map = names();
                                map.remove(&file);
                                save_names(&map);
                            }
                            shelf.set(library());
                        }));
                }
            }
            cards.push(
                rect()
                    .on_pointer_enter(move |_| hovered.set(Some(i)))
                    .on_pointer_leave(move |_| {
                        if *hovered.peek() == Some(i) {
                            hovered.set(None);
                        }
                    })
                    .child(card_frame_marked(
                        rect()
                            .vertical()
                            .spacing(6.)
                            .cross_align(Alignment::Center)
                            .child(name_row)
                            .child(shown(entry.preview.clone(), CARD))
                            .child(actions)
                            .into_element(),
                        is_current,
                    ))
                    .into_element(),
            );
        }
        let mut grid = rect().vertical().spacing(12.);
        let mut row = rect().horizontal().spacing(12.);
        for (i, card) in cards.into_iter().enumerate() {
            row = row.child(card);
            if i % 4 == 3 {
                grid = grid.child(row);
                row = rect().horizontal().spacing(12.);
            }
        }
        grid = grid.child(row);
        let library_col = rect()
            .vertical()
            .spacing(14.)
            .child(heading("Library", 18.))
            .child(grid);

        // ---- Capes ----
        let mut official = rect().horizontal().spacing(12.);
        for (id, alias, active, _, preview) in me.capes.clone() {
            official = official.child(cape_card(
                &alias,
                preview,
                active,
                vec![("Wear", Box::new(move || official_cape(Some(id.clone()))) as Box<dyn FnMut()>)],
            ));
        }
        official = official.child(plain_card("No cape", move || official_cape(None)));

        let mut hippo_row = rect().horizontal().spacing(12.);
        for (n, (version, wearing, _, preview)) in me.hippo.clone().into_iter().enumerate() {
            hippo_row = hippo_row.child(cape_card(
                &format!("Hippo cape {}", me.hippo.len() - n),
                preview,
                wearing,
                vec![
                    ("Wear", Box::new(move || hippo_cape(0, version)) as Box<dyn FnMut()>),
                    ("Delete", Box::new(move || hippo_cape(1, version))),
                ],
            ));
        }
        hippo_row = hippo_row
            .child(plain_card("+ Upload", move || hippo_cape(3, 0)))
            .child(plain_card("No Hippo cape", move || hippo_cape(2, 0)));

        // ---- Look up a player ----
        let found = looked_up.read().clone();
        let lookup_section = rect()
            .vertical()
            .spacing(10.)
            .child(heading("Look up a player", 18.))
            .child(
                rect()
                    .horizontal()
                    .spacing(10.)
                    .cross_align(Alignment::Center)
                    .child(Input::new(lookup_name).placeholder("Player name").width(Size::px(240.)))
                    .child(Button::new().secondary().on_press(move |_| lookup()).child(label().text("Look up"))),
            )
            .maybe_child(found.map(|(name, png, slim)| {
                let preview = Texture::decode(&png).and_then(|t| figure(&t, slim, None, YAW, None, CARD));
                rect()
                    .horizontal()
                    .spacing(16.)
                    .cross_align(Alignment::Center)
                    .child(shown(preview, CARD))
                    .child(
                        rect()
                            .vertical()
                            .spacing(8.)
                            .child(heading(&name, 16.))
                            .child(text_button("Use this skin", {
                                let (png, name) = (png.clone(), name.clone());
                                move || use_skin(png.clone(), slim, Some(name.clone()))
                            }))
                            .child(text_button("Add to library", {
                                let png = png.clone();
                                let name = name.clone();
                                move || {
                                    keep_in_library(&png, slim, Some(&name));
                                    shelf.set(library());
                                }
                            })),
                    )
                    .into_element()
            }));

        let status = match &me.profile {
            Some(p) => format!("Signed in as {}.", p.username),
            None => me.error.clone().unwrap_or_else(|| "Loading your skin...".into()),
        };

        let column = rect()
            .vertical()
            .width(Size::fill())
            .padding(Gaps::new(0., 40., 40., 40.))
            .spacing(24.)
            .child(heading("Skins and capes", 32.))
            .child(small(status, colors::fg_secondary()))
            .child(
                rect()
                    .horizontal()
                    .spacing(24.)
                    .child(current)
                    .child(rect().width(Size::px(1.)).height(Size::px(520.)).background(colors::component_border()))
                    .child(library_col),
            )
            .child(heading("Minecraft capes", 18.))
            .child(ScrollArea::new().width(Size::fill()).height(Size::px(190.)).child(official))
            .child(heading("Hippo capes", 18.))
            .child(small(
                "Pictures and GIFs can be uploaded here. For videos and cropping, use Right Shift > Hippo Client > Capes in game.".into(),
                colors::fg_secondary(),
            ))
            .child(ScrollArea::new().width(Size::fill()).height(Size::px(190.)).child(hippo_row))
            .child(lookup_section);

        rect()
            .vertical()
            .width(Size::fill())
            .height(Size::fill())
            .overflow(Overflow::Clip)
            .child(ScrollArea::new().width(Size::fill()).height(Size::fill()).child(column))
    }
}

fn heading(text: &str, size: f32) -> Element {
    label()
        .text(text.to_string())
        .font_size(text_size(size))
        .font_weight(FontWeight::BOLD)
        .color(colors::fg_primary())
        .into_element()
}

fn small(text: String, color: Color) -> Element {
    label().text(text).font_size(text_size(12.)).color(color).into_element()
}

fn text_button(text: &str, mut on_press: impl FnMut() + 'static) -> Element {
    Button::new().secondary().on_press(move |_| on_press()).child(label().text(text.to_string())).into_element()
}

fn toggle(text: &str, on: bool, mut on_press: impl FnMut() + 'static) -> Element {
    let button = Button::new().on_press(move |_| on_press()).child(label().text(text.to_string()));
    if on { button.primary() } else { button.secondary() }.into_element()
}

fn card_frame(child: Element) -> Element {
    card_frame_marked(child, false)
}

/// Hippo's card look: see-through dark fill and a thin border, green when it's the one in use
fn card_frame_marked(child: Element, marked: bool) -> Element {
    rect()
        .width(Size::px(150.))
        .height(Size::px(250.))
        .padding(Gaps::new_all(8.))
        .corner_radius(rounded(4.))
        .background(colors::ghost_overlay())
        .border(border_all_color(if marked { 2. } else { 1. }, if marked { colors::success() } else { colors::component_border() }))
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center)
        .child(child)
        .into_element()
}

fn cape_card(title: &str, preview: Option<ImageHandle>, wearing: bool, actions: Vec<(&'static str, Box<dyn FnMut()>)>) -> Element {
    let mut buttons = rect().horizontal().spacing(4.);
    if wearing {
        buttons = buttons.child(small("Wearing".into(), colors::success()));
    }
    for (text, mut action) in actions {
        if wearing && text == "Wear" {
            continue;
        }
        buttons = buttons.child(text_button(text, move || action()));
    }
    rect()
        .vertical()
        .spacing(6.)
        .width(Size::px(130.))
        .height(Size::px(180.))
        .padding(Gaps::new_all(8.))
        .corner_radius(rounded(4.))
        .background(colors::ghost_overlay())
        .border(border_all_color(if wearing { 2. } else { 1. }, if wearing { colors::success() } else { colors::component_border() }))
        .cross_align(Alignment::Center)
        .child(label().text(title.to_string()).font_size(text_size(12.)).color(colors::fg_primary()).max_lines(1))
        .child(shown(preview, (60, 96)))
        .child(buttons)
        .into_element()
}

fn plain_card(title: &str, mut on_press: impl FnMut() + 'static) -> Element {
    rect()
        .width(Size::px(130.))
        .height(Size::px(180.))
        .corner_radius(rounded(4.))
        .background(colors::ghost_overlay())
        .border(border_all_color(1., colors::component_border()))
        .main_align(Alignment::Center)
        .cross_align(Alignment::Center)
        .on_press(move |_| on_press())
        .child(label().text(title.to_string()).font_size(text_size(13.)).color(colors::fg_primary()))
        .into_element()
}

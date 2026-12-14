//! Skins and capes: your skin from the front, uploading a new one (Classic or Slim), a library of
//! skins you've used, your official Minecraft capes, and looking up anyone's skin by name.
//!
//! Hippo capes are uploaded in game (Right Shift, then Hippo Client, then Capes), where the crop
//! screen can show them on your player.

use std::path::PathBuf;

use bytes::Bytes;
use freya::elements::image::{ImageHandle, image};
use freya::engine::prelude::{ClipOp, Paint, SkData, SkImage, SkRect, raster_n32_premul};
use freya::prelude::*;
use oneclient_mc::{MojangFullPlayerProfile, SkinVariant};

use crate::components::{Button, ScrollArea};
use crate::theme::{colors, rounded, text_size};

/// Draws a skin from the front, the way it looks standing facing you: 16 by 32 skin pixels
fn compose_front(skin_bytes: &[u8], slim: bool, texel: f32) -> Option<ImageHandle> {
    let bytes = Bytes::copy_from_slice(skin_bytes);
    let data = unsafe { SkData::new_bytes(&bytes) };
    let skin = SkImage::from_encoded(data)?;
    let skin = skin.make_raster_image(None, None).unwrap_or(skin);
    // Old 64 by 32 skins have one arm and one leg, used for both sides
    let legacy = skin.height() < 64;
    let arm = if slim { 3. } else { 4. };

    // (source x, source y, width, height, x on the figure, y on the figure)
    let mut parts: Vec<(f32, f32, f32, f32, f32, f32)> = vec![
        (8., 8., 8., 8., 4., 0.),
        (20., 20., 8., 12., 4., 8.),
        (44., 20., arm, 12., 4. - arm, 8.),
        (4., 20., 4., 12., 4., 20.),
    ];
    if legacy {
        parts.push((44., 20., arm, 12., 12., 8.));
        parts.push((4., 20., 4., 12., 8., 20.));
    } else {
        parts.push((36., 52., arm, 12., 12., 8.));
        parts.push((20., 52., 4., 12., 8., 20.));
        // The outer layer: hat, jacket, sleeves and trousers
        parts.push((20., 36., 8., 12., 4., 8.));
        parts.push((44., 36., arm, 12., 4. - arm, 8.));
        parts.push((52., 52., arm, 12., 12., 8.));
        parts.push((4., 36., 4., 12., 4., 20.));
        parts.push((4., 52., 4., 12., 8., 20.));
    }
    parts.push((40., 8., 8., 8., 4., 0.));

    let w = (16. * texel).round() as i32;
    let h = (32. * texel).round() as i32;
    let mut surface = raster_n32_premul((w, h))?;
    {
        let canvas = surface.canvas();
        let paint = Paint::default();
        canvas.scale((texel, texel));
        for (sx, sy, pw, ph, dx, dy) in parts {
            canvas.save();
            canvas.clip_rect(SkRect::from_xywh(dx, dy, pw, ph), ClipOp::Intersect, false);
            canvas.draw_image(&skin, (dx - sx, dy - sy), Some(&paint));
            canvas.restore();
        }
    }
    Some(ImageHandle::new(surface.image_snapshot(), bytes))
}

fn skin_figure(handle: Option<ImageHandle>, height: f32) -> Element {
    let width = height / 2.;
    let mut frame = rect()
        .width(Size::px(width + 24.))
        .height(Size::px(height + 24.))
        .padding(Gaps::new_all(12.))
        .corner_radius(rounded(10.))
        .background(colors::ghost_overlay());
    if let Some(handle) = handle {
        frame = frame.child(
            image(handle)
                .width(Size::px(width))
                .height(Size::px(height))
                .aspect_ratio(AspectRatio::None)
                .sampling_mode(SamplingMode::Nearest),
        );
    }
    frame.into_element()
}

fn library_dir() -> Option<PathBuf> {
    oneclient_common::paths::data_dir().ok().map(|dir| dir.join("hippo").join("skins"))
}

/// Skins kept on this PC, newest first: every skin uploaded from here, so you can go back to one
fn library() -> Vec<(PathBuf, bool)> {
    let Some(dir) = library_dir() else { return Vec::new() };
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "png"))
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            let slim = p.file_stem().is_some_and(|s| s.to_string_lossy().ends_with("-slim"));
            Some((modified, p, slim))
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0));
    entries.into_iter().take(24).map(|(_, p, slim)| (p, slim)).collect()
}

fn keep_in_library(png: &[u8], slim: bool) {
    let Some(dir) = library_dir() else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    // Named by content, so the same skin is only kept once
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in png {
        hash = (hash ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    let name = format!("{hash:016x}{}.png", if slim { "-slim" } else { "" });
    let _ = std::fs::write(dir.join(name), png);
}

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
    let response = state.services.requester.http().get(url).send().await.ok()?;
    response.bytes().await.ok().map(|b| b.to_vec())
}

#[derive(Clone, PartialEq, Default)]
struct Loaded {
    profile: Option<MojangFullPlayerProfile>,
    skin: Option<Vec<u8>>,
    slim: bool,
    error: Option<String>,
}

async fn load_mine() -> Loaded {
    let (token, _) = match signed_in().await {
        Ok(t) => t,
        Err(error) => return Loaded { error: Some(error), ..Loaded::default() },
    };
    let Ok(state) = crate::launcher::state() else { return Loaded::default() };
    match oneclient_mc::fetch_logged_in_profile(&state.services.requester, &token).await {
        Ok(profile) => {
            let active = profile.skins.iter().find(|s| s.state == "ACTIVE").cloned();
            let skin = match &active {
                Some(s) => download(&s.url.replace("http://", "https://")).await,
                None => None,
            };
            Loaded {
                slim: active.is_some_and(|s| s.variant == SkinVariant::Slim),
                profile: Some(profile),
                skin,
                error: None,
            }
        }
        Err(err) => Loaded { error: Some(err.to_string()), ..Loaded::default() },
    }
}

#[derive(PartialEq)]
pub struct HippoSkins;

impl Component for HippoSkins {
    fn render(&self) -> impl IntoElement {
        let mut mine = use_state(Loaded::default);
        let mut busy = use_state(|| false);
        let mut note = use_state(String::new);
        let mut lookup_name = use_state(String::new);
        let mut looked_up = use_state(|| None::<(String, Vec<u8>, bool)>);
        let mut shelf = use_state(library);

        use_hook(move || {
            spawn(async move { mine.set(load_mine().await) });
        });

        let upload = move |slim: bool, from: Option<PathBuf>| {
            if *busy.read() {
                return;
            }
            spawn(async move {
                let path = match from {
                    Some(path) => path,
                    None => match rfd::AsyncFileDialog::new()
                        .set_title("Pick a skin")
                        .add_filter("Skin", &["png"])
                        .pick_file()
                        .await
                    {
                        Some(handle) => handle.path().to_path_buf(),
                        None => return,
                    },
                };
                busy.set(true);
                note.set("Uploading your skin...".to_string());
                let result = async {
                    let png = std::fs::read(&path).map_err(|e| e.to_string())?;
                    let (token, _) = signed_in().await?;
                    let state = crate::launcher::state().map_err(|e| e.to_string())?;
                    let variant = if slim { SkinVariant::Slim } else { SkinVariant::Classic };
                    oneclient_mc::upload_skin(&state.services.requester, &token, png.clone(), variant)
                        .await
                        .map_err(|e| e.to_string())?;
                    keep_in_library(&png, slim);
                    Ok::<(), String>(())
                }
                .await;
                match result {
                    Ok(()) => {
                        note.set("Your skin is changed. It shows in game next time you join a world or server.".to_string());
                        shelf.set(library());
                        mine.set(load_mine().await);
                    }
                    Err(err) => note.set(format!("Couldn't change your skin: {err}")),
                }
                busy.set(false);
            });
        };

        let cape_action = move |cape: Option<String>| {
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
                    Ok(profile) => {
                        let mut next = mine.read().clone();
                        next.profile = Some(profile);
                        mine.set(next);
                        note.set("Cape changed.".to_string());
                    }
                    Err(err) => note.set(format!("Couldn't change your cape: {err}")),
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
                    let url = view.skin_url.clone()?;
                    let png = download(&url.replace("http://", "https://")).await?;
                    Some((view.username, png, view.is_slim))
                }
                .await;
                match found {
                    Some(found) => looked_up.set(Some(found)),
                    None => note.set(format!("Couldn't find a player called {name}.")),
                }
            });
        };

        let loaded = mine.read().clone();
        let figure = loaded.skin.as_deref().and_then(|png| compose_front(png, loaded.slim, 8.));

        let mut column = rect()
            .vertical()
            .width(Size::fill())
            .padding(Gaps::new(0., 40., 40., 40.))
            .spacing(24.)
            .child(heading("Skins and capes", 32.))
            .child(
                label()
                    .text(match &loaded.profile {
                        Some(p) => format!("Signed in as {}.", p.username),
                        None => loaded.error.clone().unwrap_or_else(|| "Loading your skin...".to_string()),
                    })
                    .font_size(text_size(13.))
                    .color(colors::fg_secondary()),
            );

        // Your skin and the upload buttons
        column = column.child(
            rect()
                .horizontal()
                .spacing(24.)
                .child(skin_figure(figure, 256.))
                .child(
                    rect()
                        .vertical()
                        .spacing(10.)
                        .child(heading("Change your skin", 18.))
                        .child(
                            Button::new()
                                .primary()
                                .on_press(move |_| upload(false, None))
                                .child(label().text("Upload a Classic skin")),
                        )
                        .child(
                            Button::new()
                                .secondary()
                                .on_press(move |_| upload(true, None))
                                .child(label().text("Upload a Slim skin")),
                        )
                        .child(
                            label()
                                .text("Classic has 4-pixel arms, Slim has 3-pixel arms like Alex.")
                                .font_size(text_size(12.))
                                .color(colors::fg_secondary()),
                        )
                        .child(
                            label()
                                .text(note.read().clone())
                                .font_size(text_size(12.))
                                .color(colors::fg_primary()),
                        ),
                ),
        );

        // Skins used before
        let saved = shelf.read().clone();
        if !saved.is_empty() {
            let mut row = rect().horizontal().spacing(12.);
            for (path, slim) in saved {
                let png = std::fs::read(&path).unwrap_or_default();
                let path_for_press = path.clone();
                row = row.child(
                    rect()
                        .vertical()
                        .spacing(6.)
                        .cross_align(Alignment::Center)
                        .child(skin_figure(compose_front(&png, slim, 3.), 96.))
                        .child(
                            Button::new()
                                .secondary()
                                .on_press(move |_| upload(slim, Some(path_for_press.clone())))
                                .child(label().text("Use")),
                        ),
                );
            }
            column = column
                .child(heading("Your skin library", 18.))
                .child(ScrollArea::new().width(Size::fill()).height(Size::px(170.)).child(row));
        }

        // Official capes
        let capes = loaded.profile.as_ref().map(|p| p.capes.clone()).unwrap_or_default();
        let mut capes_row = rect().vertical().spacing(8.).child(heading("Your Minecraft capes", 18.));
        if capes.is_empty() {
            capes_row = capes_row.child(
                label()
                    .text("You don't own any official capes. Hippo capes are uploaded in game: Right Shift, then Hippo Client, then Capes.")
                    .font_size(text_size(12.))
                    .color(colors::fg_secondary()),
            );
        } else {
            for cape in capes {
                let id = cape.id.clone();
                let active = cape.state == "ACTIVE";
                capes_row = capes_row.child(
                    rect()
                        .horizontal()
                        .spacing(12.)
                        .cross_align(Alignment::Center)
                        .child(label().text(cape.alias.clone()).font_size(text_size(14.)).color(colors::fg_primary()))
                        .child(if active {
                            label().text("Wearing").font_size(text_size(12.)).color(colors::fg_secondary()).into_element()
                        } else {
                            Button::new()
                                .secondary()
                                .on_press(move |_| cape_action(Some(id.clone())))
                                .child(label().text("Wear"))
                                .into_element()
                        }),
                );
            }
            capes_row = capes_row.child(
                Button::new()
                    .secondary()
                    .on_press(move |_| cape_action(None))
                    .child(label().text("No cape")),
            );
        }
        column = column.child(capes_row);

        // Look someone up
        let found = looked_up.read().clone();
        column = column
            .child(heading("Look up a player", 18.))
            .child(
                rect()
                    .horizontal()
                    .spacing(10.)
                    .cross_align(Alignment::Center)
                    .child(
                        Input::new(lookup_name)
                            .placeholder("Player name")
                            .width(Size::px(240.)),
                    )
                    .child(
                        Button::new()
                            .secondary()
                            .on_press(move |_| lookup())
                            .child(label().text("Look up")),
                    ),
            )
            .maybe_child(found.map(|(name, png, slim)| {
                let figure = compose_front(&png, slim, 6.);
                let path = library_dir().map(|d| d.join(format!("lookup-{name}{}.png", if slim { "-slim" } else { "" })));
                rect()
                    .horizontal()
                    .spacing(16.)
                    .child(skin_figure(figure, 192.))
                    .child(
                        rect()
                            .vertical()
                            .spacing(8.)
                            .child(heading(&name, 16.))
                            .child(
                                Button::new()
                                    .secondary()
                                    .on_press(move |_| {
                                        if let Some(path) = &path {
                                            let _ = std::fs::create_dir_all(path.parent().unwrap_or(path));
                                            if std::fs::write(path, &png).is_ok() {
                                                upload(slim, Some(path.clone()));
                                            }
                                        }
                                    })
                                    .child(label().text("Use this skin")),
                            ),
                    )
                    .into_element()
            }));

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

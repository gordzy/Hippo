//! Hippo capes from the launcher: list a player's saved capes, wear one, delete one, upload a new
//! picture or GIF, or wear none. Requests are signed with the account's Mojang chat key, the same
//! way the game signs them (see HippoCapes.signedPost in the mod).

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use image::{AnimationDecoder, DynamicImage, ImageFormat, RgbaImage, imageops::FilterType};
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::sha2::{Digest, Sha256};
use rsa::signature::{SignatureEncoding, Signer};
use rsa::RsaPrivateKey;

pub const SERVER: &str = "https://hippo.gordzyy.workers.dev";
const MAX_BYTES: usize = 20 * 1024 * 1024;

#[derive(Clone, PartialEq, Debug)]
pub struct SavedCape {
    pub version: u64,
    pub frames: u32,
    pub wearing: bool,
}

/// What a cape file holds, enough to preview it
pub struct CapeFile {
    pub template: bool,
    pub frame_ms: u32,
    pub frames: Vec<Vec<u8>>,
}

fn client() -> Result<reqwest::Client, String> {
    let state = crate::launcher::state().map_err(|e| e.to_string())?;
    Ok(state.services.requester.http().clone())
}

pub async fn history(uuid: &str) -> Result<Vec<SavedCape>, String> {
    let text = client()?
        .get(format!("{SERVER}/cape/history/{uuid}"))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    Ok(text
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            Some(SavedCape {
                version: f.first()?.parse().ok()?,
                frames: f.get(2)?.parse().ok()?,
                wearing: f.get(4) == Some(&"1"),
            })
        })
        .collect())
}

fn cache_path(uuid: &str, version: u64) -> Option<std::path::PathBuf> {
    oneclient_common::paths::data_dir()
        .ok()
        .map(|d| d.join("hippo").join("cape-cache").join(format!("{uuid}_{version}.hcap")))
}

pub async fn download(uuid: &str, version: u64) -> Option<Vec<u8>> {
    let path = cache_path(uuid, version);
    if let Some(bytes) = path.as_ref().and_then(|p| std::fs::read(p).ok()) {
        return Some(bytes);
    }
    let bytes = client()
        .ok()?
        .get(format!("{SERVER}/cape/{uuid}/{version}.hcap"))
        .send()
        .await
        .ok()?
        .bytes()
        .await
        .ok()?
        .to_vec();
    if let Some(p) = path {
        let _ = std::fs::create_dir_all(p.parent()?);
        let _ = std::fs::write(p, &bytes);
    }
    Some(bytes)
}

pub fn read(bytes: &[u8]) -> Option<CapeFile> {
    if bytes.len() < 22 || &bytes[..4] != b"HCAP" {
        return None;
    }
    let int = |at: usize| -> Option<u32> { Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?)) };
    let template = bytes[5] == 1;
    let frame_ms = int(14)?;
    let count = int(18)? as usize;
    let mut at = 22;
    let mut frames = Vec::new();
    for _ in 0..count.min(5000) {
        let len = int(at)? as usize;
        frames.push(bytes.get(at + 4..at + 4 + len)?.to_vec());
        at += 4 + len;
    }
    Some(CapeFile { template, frame_ms, frames })
}

/// A cape texture (64 wide, 2:1) from one frame of a cape file, for drawing on the player
pub fn frame_texture(file: &CapeFile, index: usize) -> Option<RgbaImage> {
    let frame = image::load_from_memory(file.frames.get(index)?).ok()?.to_rgba8();
    if file.template {
        return Some(frame);
    }
    // Picture capes hold just the back: place it where a cape texture keeps it
    let s = (frame.width() / 10).max(1);
    let mut tex = RgbaImage::from_pixel(64 * s, 32 * s, image::Rgba([30, 30, 30, 255]));
    let face = image::imageops::resize(&frame, 10 * s, 16 * s, FilterType::Nearest);
    image::imageops::overlay(&mut tex, &face, i64::from(s), i64::from(s));
    // The inside shows the same picture
    image::imageops::overlay(&mut tex, &image::imageops::flip_horizontal(&face), i64::from(12 * s), i64::from(s));
    Some(tex)
}

// ---- Signing ----

struct Key {
    uuid: String,
    public_der: String,
    expires_ms: i64,
    key_sig: String,
    private: RsaPrivateKey,
}

fn pem_body(pem: &str) -> Option<Vec<u8>> {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    B64.decode(body.trim()).ok()
}

async fn key(token: &str, uuid: &str) -> Result<Key, String> {
    let json: serde_json::Value = client()?
        .post("https://api.minecraftservices.com/player/certificates")
        .bearer_auth(token)
        .header("Content-Length", "0")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let bad = || "Couldn't get your Minecraft signing key.".to_string();
    let pair = json.get("keyPair").ok_or_else(bad)?;
    let private_der = pem_body(pair.get("privateKey").and_then(|v| v.as_str()).ok_or_else(bad)?).ok_or_else(bad)?;
    let public_der = pem_body(pair.get("publicKey").and_then(|v| v.as_str()).ok_or_else(bad)?).ok_or_else(bad)?;
    let expires = json.get("expiresAt").and_then(|v| v.as_str()).ok_or_else(bad)?;
    let expires_ms = chrono::DateTime::parse_from_rfc3339(expires).map_err(|_| bad())?.timestamp_millis();
    let key_sig = json.get("publicKeySignatureV2").and_then(|v| v.as_str()).ok_or_else(bad)?.to_string();
    let private = RsaPrivateKey::from_pkcs8_der(&private_der).map_err(|_| bad())?;
    Ok(Key { uuid: uuid.to_string(), public_der: B64.encode(public_der), expires_ms, key_sig, private })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn signed_post(token: &str, uuid: &str, path: &str, body: Vec<u8>, extra: &[(&str, String)]) -> Result<String, String> {
    let key = key(token, uuid).await?;
    let time = chrono::Utc::now().timestamp_millis();
    let digest = hex(&Sha256::digest(&body));
    let message = format!("hippo|{path}|{}|{time}|{digest}", key.uuid);
    let signer = SigningKey::<Sha256>::new(key.private);
    let sig = signer.sign(message.as_bytes()).to_bytes();
    let mut request = client()?
        .post(format!("{SERVER}{path}"))
        .header("X-Uuid", &key.uuid)
        .header("X-Key", &key.public_der)
        .header("X-Key-Expires", key.expires_ms.to_string())
        .header("X-Key-Sig", &key.key_sig)
        .header("X-Time", time.to_string())
        .header("X-Sig", B64.encode(sig));
    for (k, v) in extra {
        request = request.header(*k, v);
    }
    let response = request.body(body).send().await.map_err(|e| e.to_string())?;
    let ok = response.status().is_success();
    let text = response.text().await.unwrap_or_default();
    if ok { Ok(text) } else { Err(if text.is_empty() { "Hippo's server said no.".into() } else { text }) }
}

pub async fn wear(token: &str, uuid: &str, version: u64) -> Result<(), String> {
    signed_post(token, uuid, "/cape/select", version.to_string().into_bytes(), &[]).await.map(|_| ())
}

pub async fn delete(token: &str, uuid: &str, version: u64) -> Result<(), String> {
    signed_post(token, uuid, "/cape/delete", version.to_string().into_bytes(), &[]).await.map(|_| ())
}

pub async fn wear_none(token: &str, uuid: &str) -> Result<(), String> {
    signed_post(token, uuid, "/cape/remove", Vec::new(), &[]).await.map(|_| ())
}

pub async fn upload(token: &str, uuid: &str, file: &[u8]) -> Result<(), String> {
    let (bytes, frames, frame_ms) = encode(file)?;
    signed_post(
        token,
        uuid,
        "/cape/upload",
        bytes,
        &[
            ("Content-Type", "application/octet-stream".into()),
            ("X-Frames", frames.to_string()),
            ("X-Frame-Ms", frame_ms.to_string()),
        ],
    )
    .await
    .map(|_| ())
}

// ---- Making a cape file from a picture or GIF ----

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let _ = DynamicImage::ImageRgba8(img.clone()).write_to(&mut out, ImageFormat::Png);
    out.into_inner()
}

/// Frames at an even 40 ms pace, up to a minute
fn source_frames(file: &[u8]) -> Result<Vec<RgbaImage>, String> {
    if file.starts_with(b"GIF8") {
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(file)).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let (mut clock, mut next) = (0u32, 0u32);
        for frame in decoder.into_frames() {
            let frame = frame.map_err(|e| e.to_string())?;
            let (n, d) = frame.delay().numer_denom_ms();
            let ms = (n / d.max(1)).max(20);
            let img = frame.into_buffer();
            while next < clock + ms && out.len() < 1500 {
                out.push(img.clone());
                next += 40;
            }
            clock += ms;
        }
        if out.is_empty() { Err("That GIF has no frames.".into()) } else { Ok(out) }
    } else {
        let img = image::load_from_memory(file).map_err(|_| "Pick a PNG, JPG or GIF.".to_string())?;
        Ok(vec![img.to_rgba8()])
    }
}

fn encode(file: &[u8]) -> Result<(Vec<u8>, usize, u32), String> {
    let frames = source_frames(file)?;
    let (sw, sh) = frames[0].dimensions();
    let template = sw == sh * 2;
    // Picture capes: the biggest 10:16 box in the middle
    let (cw, ch) = if sh * 10 >= sw * 16 { (sw, sw * 16 / 10) } else { (sh * 10 / 16, sh) };
    let (cx, cy) = ((sw - cw) / 2, (sh - ch) / 2);
    let full = if template { (sw / 64 * 64).clamp(64, 1024) } else { (cw.min(160) / 10 * 10).max(10) };
    let unit = if template { 64 } else { 10 };
    let widths: Vec<u32> = [full, full * 4 / 5, full * 3 / 5].iter().map(|w| (w / unit * unit).max(unit)).collect();
    let mut step = 1;
    loop {
        let chosen: Vec<&RgbaImage> = frames.iter().step_by(step).collect();
        for &w in &widths {
            let h = if template { w / 2 } else { w * 16 / 10 };
            let encoded: Vec<Vec<u8>> = chosen
                .iter()
                .map(|f| {
                    let filter = if w >= cw { FilterType::Nearest } else { FilterType::Triangle };
                    let img = if template {
                        image::imageops::resize(*f, w, h, filter)
                    } else {
                        let crop = image::imageops::crop_imm(*f, cx, cy, cw, ch).to_image();
                        image::imageops::resize(&crop, w, h, filter)
                    };
                    png(&img)
                })
                .collect();
            let frame_ms = (40 * step) as u32;
            let mut out = Vec::new();
            out.extend_from_slice(b"HCAP");
            out.push(1);
            out.push(u8::from(template));
            for v in [w, h, frame_ms, encoded.len() as u32] {
                out.extend_from_slice(&v.to_be_bytes());
            }
            for f in &encoded {
                out.extend_from_slice(&(f.len() as u32).to_be_bytes());
                out.extend_from_slice(f);
            }
            if out.len() <= MAX_BYTES {
                return Ok((out, encoded.len(), frame_ms));
            }
        }
        if chosen.len() <= 1 {
            return Err("That cape is over 20 MB. Try a shorter GIF.".into());
        }
        step *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_round_trips() {
        let img = RgbaImage::from_pixel(300, 480, image::Rgba([10, 200, 30, 255]));
        let (bytes, frames, _) = encode(&png(&img)).unwrap();
        assert_eq!(frames, 1);
        let file = read(&bytes).unwrap();
        assert!(!file.template);
        let tex = frame_texture(&file, 0).unwrap();
        assert_eq!(tex.width(), tex.height() * 2);
    }
}

//! A small software renderer for Minecraft skins and capes: the player drawn in 3D the way the
//! official launcher shows it, with the outer layer, Classic or Slim arms and an optional cape.
//! Draws into an RGBA buffer; nothing here touches the GPU.

use image::RgbaImage;

/// A decoded skin or cape texture
#[derive(Clone)]
pub struct Texture {
    img: RgbaImage,
    /// Texture pixels per Minecraft texture pixel (1 for a 64x64 skin, 2 for 128x128)
    scale: f32,
}

impl Texture {
    pub fn decode(png: &[u8]) -> Option<Self> {
        let img = image::load_from_memory(png).ok()?.to_rgba8();
        let scale = img.width() as f32 / 64.;
        (scale > 0.).then_some(Self { img, scale })
    }

    pub fn from_rgba(img: RgbaImage) -> Option<Self> {
        let scale = img.width() as f32 / 64.;
        (scale > 0.).then_some(Self { img, scale })
    }

    fn legacy(&self) -> bool {
        self.img.height() * 2 <= self.img.width()
    }

    fn texel(&self, u: f32, v: f32) -> [u8; 4] {
        let x = ((u * self.scale) as u32).min(self.img.width().saturating_sub(1));
        let y = ((v * self.scale) as u32).min(self.img.height().saturating_sub(1));
        self.img.get_pixel(x, y).0
    }
}

type V3 = [f32; 3];

/// One textured box, Minecraft-style UV layout
struct Part {
    min: V3,
    max: V3,
    uv: (f32, f32),
    size: V3,
    mirror: bool,
    cape: bool,
    /// Arms and legs swing when walking: (pivot height, direction)
    swing: Option<(f32, f32)>,
}

fn rot_x(p: V3, a: f32) -> V3 {
    let (s, c) = a.sin_cos();
    [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c]
}

fn rot_y(p: V3, a: f32) -> V3 {
    let (s, c) = a.sin_cos();
    [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: V3) -> V3 {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-6);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn parts(skin: &Texture, slim: bool, cape: bool) -> Vec<Part> {
    let legacy = skin.legacy();
    let aw = if slim { 3. } else { 4. };
    let mut out = Vec::new();
    let mut add = |min: V3, size: V3, uv: (f32, f32), inflate: f32, mirror: bool| {
        // Limbs swing from the shoulder or hip; the player's right arm and left leg move together
        let limb = size[0] < 5.;
        let swing = match (min[1] as i32, min[0] < 0.) {
            (12, true) if limb => Some((22., 1.)),
            (12, false) if limb => Some((22., -1.)),
            (0, true) if limb => Some((12., -1.)),
            (0, false) if limb => Some((12., 1.)),
            _ => None,
        };
        out.push(Part {
            min: [min[0] - inflate, min[1] - inflate, min[2] - inflate],
            max: [min[0] + size[0] + inflate, min[1] + size[1] + inflate, min[2] + size[2] + inflate],
            uv,
            size,
            mirror,
            cape: false,
            swing,
        });
    };
    // Base layer. x grows to the viewer's right; the player's right side is at negative x.
    add([-4., 24., -4.], [8., 8., 8.], (0., 0.), 0., false);
    add([-4., 12., -2.], [8., 12., 4.], (16., 16.), 0., false);
    add([-4. - aw, 12., -2.], [aw, 12., 4.], (40., 16.), 0., false);
    add([-4., 0., -2.], [4., 12., 4.], (0., 16.), 0., false);
    if legacy {
        add([4., 12., -2.], [aw, 12., 4.], (40., 16.), 0., true);
        add([0., 0., -2.], [4., 12., 4.], (0., 16.), 0., true);
    } else {
        add([4., 12., -2.], [aw, 12., 4.], (32., 48.), 0., false);
        add([0., 0., -2.], [4., 12., 4.], (16., 48.), 0., false);
        // Outer layer: jacket, sleeves, trousers
        add([-4., 12., -2.], [8., 12., 4.], (16., 32.), 0.25, false);
        add([-4. - aw, 12., -2.], [aw, 12., 4.], (40., 32.), 0.25, false);
        add([4., 12., -2.], [aw, 12., 4.], (48., 48.), 0.25, false);
        add([-4., 0., -2.], [4., 12., 4.], (0., 32.), 0.25, false);
        add([0., 0., -2.], [4., 12., 4.], (0., 48.), 0.25, false);
    }
    add([-4., 24., -4.], [8., 8., 8.], (32., 0.), 0.5, false);
    if cape {
        out.push(Part {
            min: [-5., 8., -0.5],
            max: [5., 24., 0.5],
            uv: (0., 0.),
            size: [10., 16., 1.],
            mirror: false,
            cape: true,
            swing: None,
        });
    }
    out
}

/// The six faces of a box: corners TL, TR, BR, BL and the texture rectangle (u, v, w, h)
fn faces(p: &Part) -> [([V3; 4], (f32, f32, f32, f32)); 6] {
    let [x0, y0, z0] = p.min;
    let [x1, y1, z1] = p.max;
    let (u, v) = p.uv;
    let [w, h, d] = p.size;
    let front = ([[x0, y1, z1], [x1, y1, z1], [x1, y0, z1], [x0, y0, z1]], (u + d, v + d, w, h));
    let back = ([[x1, y1, z0], [x0, y1, z0], [x0, y0, z0], [x1, y0, z0]], (u + 2. * d + w, v + d, w, h));
    let mut right = ([[x0, y1, z0], [x0, y1, z1], [x0, y0, z1], [x0, y0, z0]], (u, v + d, d, h));
    let mut left = ([[x1, y1, z1], [x1, y1, z0], [x1, y0, z0], [x1, y0, z1]], (u + d + w, v + d, d, h));
    let top = ([[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]], (u + d, v, w, d));
    let bottom = ([[x0, y0, z1], [x1, y0, z1], [x1, y0, z0], [x0, y0, z0]], (u + d + w, v, w, d));
    if p.mirror {
        // A mirrored limb uses the other side's texture: swap the side faces' pictures
        std::mem::swap(&mut right.1, &mut left.1);
    }
    [front, back, right, left, top, bottom]
}

/// Draws the player and returns an RGBA buffer (not premultiplied) of `width` by `height`.
/// `yaw` turns the player (radians, 0 = facing you); `pitch` tilts the camera down; `walk` is the
/// walking animation's phase in radians (`None` stands still).
#[allow(clippy::too_many_arguments)]
pub fn render(
    skin: &Texture,
    slim: bool,
    cape: Option<&Texture>,
    yaw: f32,
    pitch: f32,
    walk: Option<f32>,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut color = vec![0u8; w * h * 4];
    let mut depth = vec![f32::NEG_INFINITY; w * h];

    // Fit the 33-unit-tall player into the frame with a gentle perspective
    let dist = 90.;
    let focal = h as f32 * 0.88 * dist / 34.;
    let center = [0., 16., 0.];
    let light = norm([-0.4, 0.7, 0.8]);

    let project = |p: V3| -> V3 {
        let p = sub(p, center);
        let p = rot_y(p, yaw);
        let p = rot_x(p, pitch);
        let zc = dist - p[2];
        [w as f32 / 2. + p[0] * focal / zc, h as f32 / 2. - p[1] * focal / zc, 1. / zc]
    };
    // World-space transform of a part before the camera (the cape hangs behind the back)
    let swing = walk.map_or(0., |t| t.sin() * 0.5);
    let place = |part: &Part, p: V3| -> V3 {
        if let Some((pivot, dir)) = part.swing {
            let q = rot_x([p[0], p[1] - pivot, p[2]], swing * dir);
            return [q[0], q[1] + pivot, q[2]];
        }
        if !part.cape {
            return p;
        }
        let p = rot_y(p, std::f32::consts::PI);
        let p = [p[0], p[1] - 24., p[2]];
        let p = rot_x(p, 0.1);
        [p[0], p[1] + 24., p[2] - 2.6]
    };

    for part in parts(skin, slim, cape.is_some()) {
        let tex = if part.cape { cape.unwrap_or(skin) } else { skin };
        for (corners, (tu, tv, tw, th)) in faces(&part) {
            let world: Vec<V3> = corners.iter().map(|c| place(&part, *c)).collect();
            let n = norm(cross(sub(world[3], world[0]), sub(world[1], world[0])));
            let n_cam = rot_x(rot_y(n, yaw), pitch);
            // Facing away from the camera: skip
            if n_cam[2] <= 0. {
                continue;
            }
            let shade = 0.62 + 0.38 * (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).max(0.);
            let s: Vec<V3> = world.iter().map(|p| project(*p)).collect();
            let uv = [(0., 0.), (tw, 0.), (tw, th), (0., th)];
            for tri in [[0usize, 1, 2], [0, 2, 3]] {
                raster(&mut color, &mut depth, w, h, [s[tri[0]], s[tri[1]], s[tri[2]]], [uv[tri[0]], uv[tri[1]], uv[tri[2]]], |u, v| {
                    let u = u.clamp(0., tw - 0.001);
                    let v = v.clamp(0., th - 0.001);
                    let u = if part.mirror { tw - 0.001 - u } else { u };
                    tex.texel(tu + u, tv + v)
                }, shade);
            }
        }
    }
    color
}

fn raster(
    color: &mut [u8],
    depth: &mut [f32],
    w: usize,
    h: usize,
    p: [V3; 3],
    uv: [(f32, f32); 3],
    sample: impl Fn(f32, f32) -> [u8; 4],
    shade: f32,
) {
    let min_x = p.iter().map(|q| q[0]).fold(f32::MAX, f32::min).floor().max(0.) as usize;
    let max_x = p.iter().map(|q| q[0]).fold(f32::MIN, f32::max).ceil().min(w as f32 - 1.) as isize;
    let min_y = p.iter().map(|q| q[1]).fold(f32::MAX, f32::min).floor().max(0.) as usize;
    let max_y = p.iter().map(|q| q[1]).fold(f32::MIN, f32::max).ceil().min(h as f32 - 1.) as isize;
    if max_x < 0 || max_y < 0 {
        return;
    }
    let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
    if area.abs() < 1e-6 {
        return;
    }
    for y in min_y..=max_y as usize {
        for x in min_x..=max_x as usize {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let mut b = [0f32; 3];
            for i in 0..3 {
                let a = p[(i + 1) % 3];
                let c = p[(i + 2) % 3];
                b[i] = ((c[0] - a[0]) * (py - a[1]) - (c[1] - a[1]) * (px - a[0])) / area;
            }
            if b.iter().any(|v| *v < -1e-4) {
                continue;
            }
            // Perspective-correct texture coordinates
            let iz = b[0] * p[0][2] + b[1] * p[1][2] + b[2] * p[2][2];
            let i = y * w + x;
            if iz <= depth[i] {
                continue;
            }
            let u = (b[0] * uv[0].0 * p[0][2] + b[1] * uv[1].0 * p[1][2] + b[2] * uv[2].0 * p[2][2]) / iz;
            let v = (b[0] * uv[0].1 * p[0][2] + b[1] * uv[1].1 * p[1][2] + b[2] * uv[2].1 * p[2][2]) / iz;
            let t = sample(u, v);
            if t[3] < 128 {
                continue;
            }
            depth[i] = iz;
            color[i * 4] = (t[0] as f32 * shade) as u8;
            color[i * 4 + 1] = (t[1] as f32 * shade) as u8;
            color[i * 4 + 2] = (t[2] as f32 * shade) as u8;
            color[i * 4 + 3] = 255;
        }
    }
}

/// The outside of a cape, flat, for cape cards: 10 by 16 cape pixels
pub fn cape_face(cape: &Texture, scale: u32) -> Vec<u8> {
    let (w, h) = (10 * scale, 16 * scale);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let t = cape.texel(1. + x as f32 / scale as f32, 1. + y as f32 / scale as f32);
            let i = ((y * w + x) * 4) as usize;
            out[i..i + 4].copy_from_slice(&t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_a_player() {
        let mut img = RgbaImage::new(64, 64);
        for p in img.pixels_mut() {
            p.0 = [200, 100, 50, 255];
        }
        let skin = Texture::from_rgba(img).unwrap();
        let out = render(&skin, false, None, 0.5, 0.15, Some(1.0), 120, 220);
        let filled = out.chunks(4).filter(|p| p[3] == 255).count();
        assert!(filled > 3000, "player should cover part of the frame, got {filled}");
        // Middle column of the frame is inside the player
        let mid = (110 * 120 + 60) * 4;
        assert_eq!(out[mid + 3], 255);
    }
}

#[cfg(test)]
mod look {
    use super::*;

    /// Writes /tmp/hippo_render.png for a quick visual check; colours each skin region differently
    #[test]
    #[ignore]
    fn write_preview() {
        let mut img = RgbaImage::new(64, 64);
        for (x, y, p) in img.enumerate_pixels_mut() {
            p.0 = [(x * 4) as u8, (y * 4) as u8, if (x / 8 + y / 8) % 2 == 0 { 200 } else { 60 }, 255];
            // Leave the outer-layer areas see-through except the hat
            if (y >= 32 && y < 48) || (y >= 48 && (x < 16 || x >= 48)) {
                p.0[3] = 0;
            }
        }
        let skin = Texture::from_rgba(img).unwrap();
        let out = render(&skin, false, Some(&skin), -0.45, 0.12, Some(0.8), 260, 440);
        image::RgbaImage::from_raw(260, 440, out).unwrap().save("/tmp/hippo_render.png").unwrap();
    }
}

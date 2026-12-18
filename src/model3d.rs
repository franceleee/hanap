//! [Claude] 1.0.20: thumbnails for 3D models. Reads glTF (.glb/.gltf), STL and OBJ files and
//! draws the model on the CPU: three-quarter view from above, two lights, its own colours and
//! textures, transparent background. Runs on the thumbnail threads (thumbs.rs).

use std::path::Path;
use std::sync::Arc;

use image::RgbaImage;
use serde_json::Value;

/// Limits for one thumbnail, so a huge or looping file cannot hang or exhaust memory on a
/// thumbnail thread. Past MAX_TRIANGLES the rest of the model is left out of the picture.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TRIANGLES: usize = 4_000_000;
const MAX_NODE_VISITS: usize = 100_000;

/// File types this module draws itself.
pub const OWN_EXTS: [&str; 4] = ["glb", "gltf", "stl", "obj"];

#[derive(Clone)]
struct Material {
    color: [f32; 4],
    texture: Option<Arc<RgbaImage>>,
}

impl Default for Material {
    fn default() -> Self {
        Material { color: [0.78, 0.80, 0.84, 1.0], texture: None }
    }
}

struct Tri {
    p: [[f32; 3]; 3],
    uv: Option<[[f32; 2]; 3]>,
    col: Option<[[f32; 4]; 3]>,
    mat: usize,
}

#[derive(Default)]
struct Scene {
    tris: Vec<Tri>,
    mats: Vec<Material>,
}

/// Draws the model in the file as a size x size picture, or None when it cannot be read.
pub fn render_file(path: &Path, size: u32) -> Option<RgbaImage> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    if std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let scene = match ext.as_str() {
        "glb" => load_glb(&std::fs::read(path).ok()?, path),
        "gltf" => {
            let json: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            load_gltf(&json, None, path.parent()?)
        }
        "stl" => load_stl(&std::fs::read(path).ok()?),
        "obj" => load_obj(&std::fs::read(path).ok()?, path.parent()?),
        _ => None,
    }?;
    render(&scene, size)
}

// Drawing ------------------------------------------------------------------------------------

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Turns the model to the three-quarter view: 35 degrees round, looking 25 degrees down.
fn view(p: [f32; 3]) -> [f32; 3] {
    let (sy, cy) = (-35f32).to_radians().sin_cos();
    let (sx, cx) = (25f32).to_radians().sin_cos();
    let x1 = p[0] * cy + p[2] * sy;
    let z1 = -p[0] * sy + p[2] * cy;
    let y2 = p[1] * cx - z1 * sx;
    let z2 = p[1] * sx + z1 * cx;
    [x1, y2, z2]
}

fn sample(tex: &RgbaImage, uv: [f32; 2]) -> [f32; 4] {
    let (w, h) = (tex.width(), tex.height());
    if w == 0 || h == 0 || !uv[0].is_finite() || !uv[1].is_finite() {
        return [1.0; 4];
    }
    let u = uv[0] - uv[0].floor();
    let v = uv[1] - uv[1].floor();
    let x = ((u * w as f32) as u32).min(w - 1);
    let y = ((v * h as f32) as u32).min(h - 1);
    let p = tex.get_pixel(x, y).0;
    [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]
}

/// sRGB-ish brightness curve so shaded colours keep their look.
fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn render(scene: &Scene, size: u32) -> Option<RgbaImage> {
    const SS: u32 = 2; // drawn twice as large, then shrunk: smooth edges
    let w = size.max(16) * SS;
    if scene.tris.is_empty() {
        return None;
    }
    // Fit the turned model in the picture with a small margin.
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    let mut viewed: Vec<[[f32; 3]; 3]> = Vec::with_capacity(scene.tris.len());
    for t in &scene.tris {
        let v = [view(t.p[0]), view(t.p[1]), view(t.p[2])];
        for p in v {
            if !(p[0].is_finite() && p[1].is_finite() && p[2].is_finite()) {
                continue;
            }
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        viewed.push(v);
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if !(span.is_finite() && span > 0.0) {
        return None;
    }
    let scale = w as f32 * 0.9 / span;
    let cx = (lo[0] + hi[0]) / 2.0;
    let cy = (lo[1] + hi[1]) / 2.0;
    let half = w as f32 / 2.0;
    let to_screen = |p: [f32; 3]| [half + (p[0] - cx) * scale, half - (p[1] - cy) * scale, p[2]];

    let key = normalize([-0.45, 0.65, 0.62]);
    let fill = normalize([0.7, -0.1, 0.5]);
    let n = (w * w) as usize;
    let mut depth = vec![f32::MIN; n];
    let mut color = vec![[0f32; 4]; n];

    for (t, v) in scene.tris.iter().zip(&viewed) {
        let mut normal = normalize(cross(sub(v[1], v[0]), sub(v[2], v[0])));
        if normal[2] < 0.0 {
            normal = [-normal[0], -normal[1], -normal[2]]; // both sides are lit
        }
        let light = (0.30 + 0.62 * dot(normal, key).max(0.0) + 0.22 * dot(normal, fill).max(0.0)).min(1.15);
        let mat = scene.mats.get(t.mat).cloned().unwrap_or_default();
        let s = [to_screen(v[0]), to_screen(v[1]), to_screen(v[2])];
        let area = (s[1][0] - s[0][0]) * (s[2][1] - s[0][1]) - (s[1][1] - s[0][1]) * (s[2][0] - s[0][0]);
        if !area.is_finite() || area.abs() < 1e-6 {
            continue;
        }
        let min_x = s.iter().map(|p| p[0]).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
        let max_x = s.iter().map(|p| p[0]).fold(f32::MIN, f32::max).ceil().min(w as f32 - 1.0) as i64;
        let min_y = s.iter().map(|p| p[1]).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
        let max_y = s.iter().map(|p| p[1]).fold(f32::MIN, f32::max).ceil().min(w as f32 - 1.0) as i64;
        if min_x > max_x || min_y > max_y {
            continue;
        }
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = ((s[1][0] - px) * (s[2][1] - py) - (s[1][1] - py) * (s[2][0] - px)) / area;
                let w1 = ((s[2][0] - px) * (s[0][1] - py) - (s[2][1] - py) * (s[0][0] - px)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                    continue;
                }
                let z = w0 * s[0][2] + w1 * s[1][2] + w2 * s[2][2];
                let i = (y as u32 * w + x as u32) as usize;
                if z <= depth[i] {
                    continue;
                }
                let mut c = mat.color;
                if let (Some(tex), Some(uv)) = (&mat.texture, &t.uv) {
                    let u = [
                        w0 * uv[0][0] + w1 * uv[1][0] + w2 * uv[2][0],
                        w0 * uv[0][1] + w1 * uv[1][1] + w2 * uv[2][1],
                    ];
                    let tc = sample(tex, u);
                    c = [c[0] * tc[0], c[1] * tc[1], c[2] * tc[2], c[3] * tc[3]];
                }
                if let Some(vc) = &t.col {
                    for k in 0..4 {
                        c[k] *= w0 * vc[0][k] + w1 * vc[1][k] + w2 * vc[2][k];
                    }
                }
                if c[3] < 0.1 {
                    continue; // cut-out parts (leaves, fences) stay see-through
                }
                depth[i] = z;
                color[i] = [c[0] * light, c[1] * light, c[2] * light, 1.0];
            }
        }
    }

    let mut out = RgbaImage::new(size.max(16), size.max(16));
    for (x, y, px) in out.enumerate_pixels_mut() {
        let mut acc = [0f32; 4];
        for dy in 0..SS {
            for dx in 0..SS {
                let c = color[((y * SS + dy) * w + x * SS + dx) as usize];
                acc[0] += c[0] * c[3];
                acc[1] += c[1] * c[3];
                acc[2] += c[2] * c[3];
                acc[3] += c[3];
            }
        }
        if acc[3] > 0.0 {
            let a = acc[3] / (SS * SS) as f32;
            px.0 = [to_byte(acc[0] / acc[3]), to_byte(acc[1] / acc[3]), to_byte(acc[2] / acc[3]), to_byte(a)];
        }
    }
    Some(crop_to_model(out))
}

/// Cuts the empty sides off, keeping a thin margin, so a flat or tall model fills its
/// thumbnail box and corner badges sit on the model, not in empty space.
fn crop_to_model(img: RgbaImage) -> RgbaImage {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] > 8 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x0 > x1 || y0 > y1 {
        return img;
    }
    let margin = (img.width() / 40).max(2);
    let (x0, y0) = (x0.saturating_sub(margin), y0.saturating_sub(margin));
    let (x1, y1) = ((x1 + margin).min(img.width() - 1), (y1 + margin).min(img.height() - 1));
    image::imageops::crop_imm(&img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image()
}

// glTF ---------------------------------------------------------------------------------------

fn load_glb(data: &[u8], path: &Path) -> Option<Scene> {
    if data.len() < 20 || &data[0..4] != b"glTF" {
        return None;
    }
    let u32_at = |o: usize| -> Option<u32> { data.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) };
    let mut off = 12;
    let mut json: Option<Value> = None;
    let mut bin: Option<&[u8]> = None;
    while off + 8 <= data.len() {
        let len = u32_at(off)? as usize;
        let kind = u32_at(off + 4)?;
        let body = data.get(off + 8..off + 8 + len)?;
        match kind {
            0x4E4F_534A => json = serde_json::from_slice(body).ok(),
            0x004E_4942 => bin = Some(body),
            _ => {}
        }
        off += 8 + len;
    }
    load_gltf(&json?, bin, path.parent()?)
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Bytes behind a uri: an embedded data: uri or a file next to the model.
fn uri_bytes(uri: &str, dir: &Path) -> Option<Vec<u8>> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, b64) = rest.split_once(";base64,")?;
        return base64_decode(b64);
    }
    let rel = percent_decode(uri);
    let p = dir.join(&rel);
    // Only files beside or below the model's folder.
    if rel.contains("..") || Path::new(&rel).is_absolute() {
        return None;
    }
    std::fs::read(p).ok()
}

struct Gltf<'a> {
    json: &'a Value,
    buffers: Vec<Option<Vec<u8>>>,
    bin: Option<&'a [u8]>,
}

impl<'a> Gltf<'a> {
    fn arr(&self, key: &str) -> &'a [Value] {
        self.json.get(key).and_then(|v| v.as_array()).map(|v| v.as_slice()).unwrap_or(&[])
    }

    fn buffer(&self, i: usize) -> Option<&[u8]> {
        match self.buffers.get(i)? {
            Some(b) => Some(b.as_slice()),
            None if i == 0 => self.bin,
            None => None,
        }
    }

    fn view_bytes(&self, view: usize) -> Option<(&[u8], usize)> {
        let v = self.arr("bufferViews").get(view)?;
        let buf = self.buffer(v.get("buffer")?.as_u64()? as usize)?;
        let off = v.get("byteOffset").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        let len = v.get("byteLength")?.as_u64()? as usize;
        let stride = v.get("byteStride").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        Some((buf.get(off..off.checked_add(len)?)?, stride))
    }

    /// An accessor's values, each padded to 4 numbers.
    fn accessor(&self, idx: usize) -> Option<Vec<[f32; 4]>> {
        let a = self.arr("accessors").get(idx)?;
        let (bytes, stride) = self.view_bytes(a.get("bufferView")?.as_u64()? as usize)?;
        let count = a.get("count")?.as_u64()? as usize;
        let ctype = a.get("componentType")?.as_u64()?;
        let ncomp = match a.get("type")?.as_str()? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => return None,
        };
        let norm = a.get("normalized").and_then(|x| x.as_bool()).unwrap_or(false);
        let csize = match ctype {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return None,
        };
        let stride = if stride == 0 { csize * ncomp } else { stride };
        let base = a.get("byteOffset").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        // The file's own count is checked against its bytes before anything is set aside,
        // so a damaged or hostile file cannot ask for terabytes.
        if count == 0 {
            return Some(Vec::new());
        }
        let last = (count - 1).checked_mul(stride)?.checked_add(base)?.checked_add(ncomp * csize)?;
        if last > bytes.len() {
            return None;
        }
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let mut v = [0f32, 0.0, 0.0, 1.0];
            for c in 0..ncomp {
                let o = base + i * stride + c * csize; // within bytes: checked above
                let b = bytes.get(o..o + csize)?;
                v[c] = match ctype {
                    5126 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
                    5123 => {
                        let x = u16::from_le_bytes([b[0], b[1]]) as f32;
                        if norm { x / 65535.0 } else { x }
                    }
                    5122 => {
                        let x = i16::from_le_bytes([b[0], b[1]]) as f32;
                        if norm { (x / 32767.0).max(-1.0) } else { x }
                    }
                    5121 => {
                        let x = b[0] as f32;
                        if norm { x / 255.0 } else { x }
                    }
                    _ => {
                        let x = b[0] as i8 as f32;
                        if norm { (x / 127.0).max(-1.0) } else { x }
                    }
                };
            }
            out.push(v);
        }
        Some(out)
    }

    /// Index lists read as whole numbers (through f32 they would round above 16 million).
    fn indices(&self, idx: usize) -> Option<Vec<usize>> {
        let a = self.arr("accessors").get(idx)?;
        if a.get("type")?.as_str()? != "SCALAR" {
            return None;
        }
        let (bytes, stride) = self.view_bytes(a.get("bufferView")?.as_u64()? as usize)?;
        let count = a.get("count")?.as_u64()? as usize;
        let csize = match a.get("componentType")?.as_u64()? {
            5121 => 1,
            5123 => 2,
            5125 => 4,
            _ => return None,
        };
        let stride = if stride == 0 { csize } else { stride };
        let base = a.get("byteOffset").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
        if count == 0 {
            return Some(Vec::new());
        }
        let last = (count - 1).checked_mul(stride)?.checked_add(base)?.checked_add(csize)?;
        if last > bytes.len() {
            return None;
        }
        Some(
            (0..count)
                .map(|i| {
                    let o = base + i * stride;
                    match csize {
                        1 => bytes[o] as usize,
                        2 => u16::from_le_bytes([bytes[o], bytes[o + 1]]) as usize,
                        _ => u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]) as usize,
                    }
                })
                .collect(),
        )
    }

    fn image(&self, idx: usize, dir: &Path) -> Option<Arc<RgbaImage>> {
        let img = self.arr("images").get(idx)?;
        let bytes: Vec<u8> = if let Some(bv) = img.get("bufferView").and_then(|v| v.as_u64()) {
            self.view_bytes(bv as usize)?.0.to_vec()
        } else {
            uri_bytes(img.get("uri")?.as_str()?, dir)?
        };
        let mut decoded = image::load_from_memory(&bytes).ok()?;
        if decoded.width() > 1024 || decoded.height() > 1024 {
            decoded = decoded.thumbnail(1024, 1024);
        }
        Some(Arc::new(decoded.to_rgba8()))
    }

    fn texture(&self, tex: &Value, dir: &Path) -> Option<Arc<RgbaImage>> {
        let t = self.arr("textures").get(tex.get("index")?.as_u64()? as usize)?;
        let mut src = t.get("source").and_then(|s| s.as_u64());
        if let Some(ext) = t.get("extensions").and_then(|e| e.as_object()) {
            for e in ext.values() {
                if let Some(s) = e.get("source").and_then(|s| s.as_u64()) {
                    src = src.or(Some(s));
                }
            }
        }
        self.image(src? as usize, dir)
    }
}

type Mat4 = [f32; 16];

const IDENTITY: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// a * b, both column-major.
fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut m = [0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            m[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    m
}

fn apply(m: &Mat4, p: [f32; 3]) -> [f32; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}

fn floats(v: Option<&Value>) -> Option<Vec<f32>> {
    v?.as_array()?.iter().map(|x| x.as_f64().map(|f| f as f32)).collect()
}

fn node_matrix(node: &Value) -> Mat4 {
    if let Some(m) = floats(node.get("matrix")).filter(|m| m.len() == 16) {
        let mut out = [0f32; 16];
        out.copy_from_slice(&m);
        return out;
    }
    let t = floats(node.get("translation")).filter(|v| v.len() == 3).unwrap_or(vec![0.0; 3]);
    let r = floats(node.get("rotation")).filter(|v| v.len() == 4).unwrap_or(vec![0.0, 0.0, 0.0, 1.0]);
    let s = floats(node.get("scale")).filter(|v| v.len() == 3).unwrap_or(vec![1.0; 3]);
    let (x, y, z, w) = (r[0], r[1], r[2], r[3]);
    let rot: Mat4 = [
        1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w), 0.0,
        2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w), 0.0,
        2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y), 0.0,
        0.0, 0.0, 0.0, 1.0,
    ];
    let scale: Mat4 = [s[0], 0.0, 0.0, 0.0, 0.0, s[1], 0.0, 0.0, 0.0, 0.0, s[2], 0.0, 0.0, 0.0, 0.0, 1.0];
    let trans: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0];
    mul(&trans, &mul(&rot, &scale))
}

fn load_gltf(json: &Value, bin: Option<&[u8]>, dir: &Path) -> Option<Scene> {
    let buffers = json
        .get("buffers")
        .and_then(|b| b.as_array())
        .map(|list| {
            list.iter()
                .map(|b| b.get("uri").and_then(|u| u.as_str()).and_then(|u| uri_bytes(u, dir)))
                .collect()
        })
        .unwrap_or_default();
    let g = Gltf { json, buffers, bin };
    let mut scene = Scene::default();

    // Materials: base colour and its texture (also the older specular-glossiness kind).
    let mut mat_cache: Vec<Option<usize>> = vec![None; g.arr("materials").len()];
    let mut material = |scene: &mut Scene, idx: Option<usize>| -> usize {
        let Some(i) = idx.filter(|i| *i < mat_cache.len()) else { return usize::MAX };
        if let Some(m) = mat_cache[i] {
            return m;
        }
        let m = &g.arr("materials")[i];
        let pbr = m.get("pbrMetallicRoughness");
        let sg = m.get("extensions").and_then(|e| e.get("KHR_materials_pbrSpecularGlossiness"));
        let factor = floats(pbr.and_then(|p| p.get("baseColorFactor")))
            .or_else(|| floats(sg.and_then(|s| s.get("diffuseFactor"))))
            .filter(|f| f.len() == 4)
            .map(|f| [f[0], f[1], f[2], f[3]])
            .unwrap_or([1.0; 4]);
        let tex = pbr
            .and_then(|p| p.get("baseColorTexture"))
            .or_else(|| sg.and_then(|s| s.get("diffuseTexture")))
            .and_then(|t| g.texture(t, dir));
        scene.mats.push(Material { color: factor, texture: tex });
        mat_cache[i] = Some(scene.mats.len() - 1);
        scene.mats.len() - 1
    };

    let mut add_mesh = |scene: &mut Scene, mesh_idx: usize, m: &Mat4| {
        let Some(mesh) = g.arr("meshes").get(mesh_idx) else { return };
        for prim in mesh.get("primitives").and_then(|p| p.as_array()).map(|p| p.as_slice()).unwrap_or(&[]) {
            let mode = prim.get("mode").and_then(|v| v.as_u64()).unwrap_or(4);
            let attrs = prim.get("attributes");
            let get = |name: &str| attrs.and_then(|a| a.get(name)).and_then(|v| v.as_u64()).and_then(|i| g.accessor(i as usize));
            let Some(pos) = get("POSITION") else { continue };
            let mat_val = prim.get("material").and_then(|v| v.as_u64()).map(|v| v as usize);
            let tex_coord = mat_val
                .and_then(|i| g.arr("materials").get(i))
                .and_then(|m| m.get("pbrMetallicRoughness").and_then(|p| p.get("baseColorTexture")))
                .and_then(|t| t.get("texCoord"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let uvs = get(&format!("TEXCOORD_{}", tex_coord));
            let cols = get("COLOR_0");
            let mat = material(scene, mat_val);
            let idx: Vec<usize> = match prim.get("indices").and_then(|v| v.as_u64()) {
                Some(i) => match g.indices(i as usize) {
                    Some(v) => v,
                    None => continue,
                },
                None => (0..pos.len()).collect(),
            };
            let tris: Vec<[usize; 3]> = match mode {
                4 => idx.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
                5 => (2..idx.len())
                    .map(|i| if i % 2 == 0 { [idx[i - 2], idx[i - 1], idx[i]] } else { [idx[i - 1], idx[i - 2], idx[i]] })
                    .collect(),
                6 => (2..idx.len()).map(|i| [idx[0], idx[i - 1], idx[i]]).collect(),
                _ => continue, // points and lines have no surface
            };
            for t in tris {
                if scene.tris.len() >= MAX_TRIANGLES {
                    return;
                }
                if t.iter().any(|&i| i >= pos.len()) {
                    continue;
                }
                let p = t.map(|i| apply(m, [pos[i][0], pos[i][1], pos[i][2]]));
                let uv = uvs.as_ref().filter(|u| t.iter().all(|&i| i < u.len())).map(|u| t.map(|i| [u[i][0], u[i][1]]));
                let col = cols.as_ref().filter(|c| t.iter().all(|&i| i < c.len())).map(|c| t.map(|i| c[i]));
                scene.tris.push(Tri { p, uv, col, mat });
            }
        }
    };

    let nodes = g.arr("nodes");
    if nodes.is_empty() {
        for i in 0..g.arr("meshes").len() {
            add_mesh(&mut scene, i, &IDENTITY);
        }
    } else {
        let roots: Vec<usize> = {
            let scene_idx = json.get("scene").and_then(|s| s.as_u64()).unwrap_or(0) as usize;
            match g.arr("scenes").get(scene_idx).and_then(|s| s.get("nodes")).and_then(|n| n.as_array()) {
                Some(list) => list.iter().filter_map(|v| v.as_u64().map(|v| v as usize)).collect(),
                None => {
                    let children: std::collections::HashSet<usize> = nodes
                        .iter()
                        .filter_map(|n| n.get("children").and_then(|c| c.as_array()))
                        .flatten()
                        .filter_map(|v| v.as_u64().map(|v| v as usize))
                        .collect();
                    (0..nodes.len()).filter(|i| !children.contains(i)).collect()
                }
            }
        };
        let mut stack: Vec<(usize, Mat4, usize)> = roots.into_iter().map(|r| (r, IDENTITY, 0)).collect();
        let mut visits = 0usize;
        while let Some((ni, parent, depth)) = stack.pop() {
            visits += 1;
            if visits > MAX_NODE_VISITS || scene.tris.len() >= MAX_TRIANGLES {
                break;
            }
            let Some(node) = nodes.get(ni) else { continue };
            if depth > 64 {
                continue; // a node that contains itself
            }
            let m = mul(&parent, &node_matrix(node));
            if let Some(mesh) = node.get("mesh").and_then(|v| v.as_u64()) {
                add_mesh(&mut scene, mesh as usize, &m);
            }
            for c in node.get("children").and_then(|c| c.as_array()).map(|c| c.as_slice()).unwrap_or(&[]) {
                if let Some(c) = c.as_u64() {
                    stack.push((c as usize, m, depth + 1));
                }
            }
        }
    }
    // Primitives without a material use the default grey.
    let default_idx = scene.mats.len();
    scene.mats.push(Material::default());
    for t in &mut scene.tris {
        if t.mat == usize::MAX {
            t.mat = default_idx;
        }
    }
    Some(scene)
}

// STL and OBJ --------------------------------------------------------------------------------

/// STL files are Z-up (3D printing and CAD); turned so up is up in the picture.
fn z_up(p: [f32; 3]) -> [f32; 3] {
    [p[0], p[2], -p[1]]
}

fn load_stl(data: &[u8]) -> Option<Scene> {
    let mut scene = Scene { tris: Vec::new(), mats: vec![Material::default()] };
    let binary_count = data.get(80..84).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let is_binary = binary_count.map_or(false, |n| 84 + n * 50 == data.len());
    if is_binary {
        let f = |o: usize| f32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
        for i in 0..binary_count.unwrap_or(0) {
            let o = 84 + i * 50 + 12;
            let v = |k: usize| z_up([f(o + k * 12), f(o + k * 12 + 4), f(o + k * 12 + 8)]);
            scene.tris.push(Tri { p: [v(0), v(1), v(2)], uv: None, col: None, mat: 0 });
            if scene.tris.len() >= MAX_TRIANGLES {
                break;
            }
        }
    } else {
        let text = String::from_utf8_lossy(data);
        let mut pts: Vec<[f32; 3]> = Vec::new();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if it.next() != Some("vertex") {
                continue;
            }
            let n: Vec<f32> = it.filter_map(|x| x.parse().ok()).collect();
            if n.len() >= 3 {
                pts.push(z_up([n[0], n[1], n[2]]));
            }
            if pts.len() == 3 {
                scene.tris.push(Tri { p: [pts[0], pts[1], pts[2]], uv: None, col: None, mat: 0 });
                pts.clear();
                if scene.tris.len() >= MAX_TRIANGLES {
                    break;
                }
            }
        }
    }
    (!scene.tris.is_empty()).then_some(scene)
}

fn load_mtl(path: &Path, dir: &Path) -> Vec<(String, Material)> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let mut out: Vec<(String, Material)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match key {
            "newmtl" => out.push((rest.to_string(), Material { color: [0.8, 0.8, 0.8, 1.0], texture: None })),
            "Kd" => {
                if let Some((_, m)) = out.last_mut() {
                    let n: Vec<f32> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                    if n.len() >= 3 {
                        m.color = [n[0], n[1], n[2], m.color[3]];
                    }
                }
            }
            "d" => {
                if let (Some((_, m)), Ok(d)) = (out.last_mut(), rest.parse::<f32>()) {
                    m.color[3] = d;
                }
            }
            "map_Kd" => {
                if let Some((_, m)) = out.last_mut() {
                    // The file name is the last word (options like -s 1 1 come first).
                    let file = rest.split_whitespace().last().unwrap_or("");
                    if !file.contains("..") && !Path::new(file).is_absolute() {
                        m.texture = image::open(dir.join(file)).ok().map(|i| {
                            let i = if i.width() > 1024 || i.height() > 1024 { i.thumbnail(1024, 1024) } else { i };
                            Arc::new(i.to_rgba8())
                        });
                        if m.texture.is_some() {
                            m.color = [1.0, 1.0, 1.0, m.color[3]];
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn load_obj(data: &[u8], dir: &Path) -> Option<Scene> {
    let text = String::from_utf8_lossy(data);
    let mut scene = Scene { tris: Vec::new(), mats: vec![Material::default()] };
    let mut names: Vec<(String, usize)> = Vec::new();
    let mut v: Vec<[f32; 3]> = Vec::new();
    let mut vc: Vec<Option<[f32; 4]>> = Vec::new();
    let mut vt: Vec<[f32; 2]> = Vec::new();
    let mut mat = 0usize;
    let fix = |i: i64, len: usize| -> Option<usize> {
        let r = if i < 0 { len as i64 + i } else { i - 1 };
        (r >= 0 && (r as usize) < len).then_some(r as usize)
    };
    for line in text.lines() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let n: Vec<f32> = it.filter_map(|x| x.parse().ok()).collect();
                if n.len() >= 3 {
                    v.push([n[0], n[1], n[2]]);
                    vc.push((n.len() >= 6).then(|| [n[3], n[4], n[5], 1.0]));
                }
            }
            Some("vt") => {
                let n: Vec<f32> = it.filter_map(|x| x.parse().ok()).collect();
                if n.len() >= 2 {
                    vt.push([n[0], 1.0 - n[1]]); // OBJ counts texture rows from the bottom
                }
            }
            Some("mtllib") => {
                let file: Vec<&str> = it.collect();
                let file = file.join(" ");
                if !file.contains("..") && !Path::new(&file).is_absolute() {
                    for (name, m) in load_mtl(&dir.join(&file), dir) {
                        scene.mats.push(m);
                        names.push((name, scene.mats.len() - 1));
                    }
                }
            }
            Some("usemtl") => {
                let name: Vec<&str> = it.collect();
                let name = name.join(" ");
                mat = names.iter().find(|(n, _)| *n == name).map(|(_, i)| *i).unwrap_or(0);
            }
            Some("f") => {
                let corners: Vec<(usize, Option<usize>)> = it
                    .filter_map(|c| {
                        let mut parts = c.split('/');
                        let pi = fix(parts.next()?.parse().ok()?, v.len())?;
                        let ti = parts.next().and_then(|t| t.parse().ok()).and_then(|t| fix(t, vt.len()));
                        Some((pi, ti))
                    })
                    .collect();
                for k in 2..corners.len() {
                    if scene.tris.len() >= MAX_TRIANGLES {
                        break;
                    }
                    let c = [corners[0], corners[k - 1], corners[k]];
                    let uv = if c.iter().all(|x| x.1.is_some()) { Some(c.map(|x| vt[x.1.unwrap()])) } else { None };
                    let col = if c.iter().all(|x| vc[x.0].is_some()) { Some(c.map(|x| vc[x.0].unwrap())) } else { None };
                    scene.tris.push(Tri { p: c.map(|x| v[x.0]), uv, col, mat });
                }
            }
            _ => {}
        }
    }
    (!scene.tris.is_empty()).then_some(scene)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> std::path::PathBuf {
        let d = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("test-tmp").join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Share of the picture's pixels that are drawn (not see-through).
    fn coverage(img: &RgbaImage) -> f32 {
        img.pixels().filter(|p| p.0[3] > 0).count() as f32 / (img.width() * img.height()) as f32
    }

    /// A unit cube as a glTF binary, one red material, built by hand.
    fn cube_glb(with_texture: bool) -> Vec<u8> {
        cube_glb_counted(with_texture, "8")
    }

    fn cube_glb_counted(with_texture: bool, pos_count: &str) -> Vec<u8> {
        let p: [[f32; 3]; 8] = [
            [-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.],
            [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
        ];
        let idx: [u16; 36] = [
            0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 3, 7, 6, 3, 6, 2, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6, 5,
        ];
        let mut bin: Vec<u8> = Vec::new();
        for v in p {
            for c in v {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let uv_off = bin.len();
        for v in p {
            bin.extend_from_slice(&((v[0] + 1.0) / 2.0).to_le_bytes());
            bin.extend_from_slice(&((v[1] + 1.0) / 2.0).to_le_bytes());
        }
        let idx_off = bin.len();
        for i in idx {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let png_off = bin.len();
        let mut png: Vec<u8> = Vec::new();
        if with_texture {
            let img = RgbaImage::from_pixel(4, 4, image::Rgba([0, 255, 0, 255]));
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            bin.extend_from_slice(&png);
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
        }
        let tex = if with_texture { r#","baseColorTexture":{"index":0}"# } else { "" };
        let images = if with_texture {
            format!(r#","images":[{{"bufferView":3,"mimeType":"image/png"}}],"textures":[{{"source":0}}]"#)
        } else {
            String::new()
        };
        let json = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0,"translation":[10,0,0]}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"TEXCOORD_0":1}},"indices":2,"material":0}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]{tex}}}}}]{images},
            "accessors":[{{"bufferView":0,"componentType":5126,"count":{pos_count},"type":"VEC3"}},{{"bufferView":1,"componentType":5126,"count":8,"type":"VEC2"}},{{"bufferView":2,"componentType":5123,"count":36,"type":"SCALAR"}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{uv_off}}},{{"buffer":0,"byteOffset":{uv_off},"byteLength":{uvl}}},{{"buffer":0,"byteOffset":{idx_off},"byteLength":72}},{{"buffer":0,"byteOffset":{png_off},"byteLength":{pngl}}}],
            "buffers":[{{"byteLength":{bl}}}]}}"#,
            uvl = idx_off - uv_off,
            pngl = png.len(),
            bl = bin.len()
        );
        let mut j = json.into_bytes();
        while j.len() % 4 != 0 {
            j.push(b' ');
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&((12 + 8 + j.len() + 8 + bin.len()) as u32).to_le_bytes());
        out.extend_from_slice(&(j.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&j);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }

    fn mostly(img: &RgbaImage, want: [bool; 3]) -> bool {
        let drawn: Vec<_> = img.pixels().filter(|p| p.0[3] > 200).collect();
        let hits = drawn
            .iter()
            .filter(|p| (0..3).all(|k| (p.0[k] > 60) == want[k]))
            .count();
        !drawn.is_empty() && hits * 10 > drawn.len() * 8
    }

    #[test]
    fn glb_cube_draws_in_its_colour() {
        let dir = test_dir("model3d_glb");
        let plain = dir.join("cube.glb");
        std::fs::write(&plain, cube_glb(false)).unwrap();
        let img = render_file(&plain, 128).expect("cube draws");
        let longest = img.width().max(img.height());
        assert!((100..=128).contains(&longest), "cut to the model, about the size asked for: {longest}");
        let c = coverage(&img);
        assert!(c > 0.3 && c < 0.95, "fills the picture without spilling: {c}");
        assert!(mostly(&img, [true, false, false]), "red material");
        img.save(dir.join("cube_red.png")).unwrap();

        let textured = dir.join("cube_tex.glb");
        std::fs::write(&textured, cube_glb(true)).unwrap();
        let img = render_file(&textured, 128).expect("textured cube draws");
        // Red factor times a green texture is black: proof the texture was used.
        assert!(img.pixels().filter(|p| p.0[3] > 200).all(|p| p.0[0] < 40 && p.0[1] < 40));
    }

    #[test]
    fn stl_and_obj_draw() {
        let dir = test_dir("model3d_stl_obj");
        // ASCII STL: a single triangle standing up (Z-up).
        let stl = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 0 1\nendloop\nendfacet\nendsolid t\n";
        std::fs::write(dir.join("t.stl"), stl).unwrap();
        let img = render_file(&dir.join("t.stl"), 96).expect("ascii stl");
        assert!(coverage(&img) > 0.1);

        // Binary STL: the same triangle.
        let mut b = vec![0u8; 80];
        b.extend_from_slice(&1u32.to_le_bytes());
        for f in [0f32, 0., 1., 0., 0., 0., 1., 0., 0., 0., 0., 1.] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        b.extend_from_slice(&[0, 0]);
        std::fs::write(dir.join("b.stl"), &b).unwrap();
        assert!(render_file(&dir.join("b.stl"), 96).is_some());

        // OBJ with a blue material from its .mtl and a quad face.
        std::fs::write(dir.join("q.mtl"), "newmtl blue\nKd 0 0 1\n").unwrap();
        std::fs::write(
            dir.join("q.obj"),
            "mtllib q.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nusemtl blue\nf 1 2 3 4\n",
        )
        .unwrap();
        let img = render_file(&dir.join("q.obj"), 96).expect("obj");
        assert!(mostly(&img, [false, false, true]), "blue from the .mtl");

        // Not a model: nothing, and no panic.
        std::fs::write(dir.join("bad.glb"), b"glTF nonsense").unwrap();
        assert!(render_file(&dir.join("bad.glb"), 96).is_none());
        std::fs::write(dir.join("empty.obj"), "# nothing\n").unwrap();
        assert!(render_file(&dir.join("empty.obj"), 96).is_none());
    }

    /// Draws every model in HANAP_MODEL_DIR into HANAP_MODEL_DIR/drawn/ (to look at by eye).
    /// Run: set HANAP_MODEL_DIR=... and cargo test draw_model_folder -- --ignored --nocapture
    #[test]
    #[ignore]
    fn draw_model_folder() {
        let Ok(dir) = std::env::var("HANAP_MODEL_DIR") else { return };
        let dir = std::path::PathBuf::from(dir);
        let out = dir.join("drawn");
        std::fs::create_dir_all(&out).unwrap();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let t = std::time::Instant::now();
            match render_file(&p, 384) {
                Some(img) => {
                    img.save(out.join(format!("{}.png", p.file_name().unwrap().to_string_lossy()))).unwrap();
                    println!("{}: {:?}", p.display(), t.elapsed());
                }
                None => println!("{}: not drawn", p.display()),
            }
        }
    }

    #[test]
    fn hostile_glb_counts_do_not_crash() {
        let dir = test_dir("model3d_hostile");
        // Claims far more vertices than the file holds: refused, not allocated.
        for count in ["1152921504606846976", "99999999", "18446744073709551615"] {
            let glb = cube_glb_counted(false, count);
            std::fs::write(dir.join("huge.glb"), &glb).unwrap();
            assert!(render_file(&dir.join("huge.glb"), 64).is_none(), "count {count}");
        }
        // A node that lists its child twice, 60 levels deep (2^60 paths): bounded work.
        let nodes = (0..60)
            .map(|i| format!(r#"{{"children":[{n},{n}]}}"#, n = i + 1))
            .chain(std::iter::once("{}".to_string()))
            .collect::<Vec<_>>()
            .join(",");
        let gltf = format!(r#"{{"asset":{{"version":"2.0"}},"nodes":[{nodes}],"scenes":[{{"nodes":[0]}}]}}"#);
        std::fs::write(dir.join("tree.gltf"), gltf).unwrap();
        let t = std::time::Instant::now();
        assert!(render_file(&dir.join("tree.gltf"), 64).is_none());
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn base64_and_percent() {
        assert_eq!(base64_decode("aGk=").unwrap(), b"hi");
        assert_eq!(percent_decode("a%20b%zz%"), "a b%zz%");
    }
}

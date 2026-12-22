use crate::assets::Assets;
use anyhow::{ensure, Context, Result};
use std::collections::BTreeMap;

pub struct RgbaImage {
    pub width: u16,
    pub height: u16,
    pub pixels: Vec<u8>,
}

pub fn decode_ftx(b: &[u8]) -> Result<RgbaImage> {
    ensure!(b.len() >= 12, "Truncated FTX header");
    let w = u32::from_le_bytes(b[0..4].try_into()?);
    let h = u32::from_le_bytes(b[4..8].try_into()?);
    ensure!(
        w > 0 && h > 0 && w <= 4096 && h <= 4096,
        "Invalid or oversized FTX dimensions: {w}x{h}"
    );
    let bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .context("FTX size overflow")?;
    ensure!(
        b.len() == 12 + bytes,
        "FTX payload size mismatch: {} versus {}",
        b.len(),
        12 + bytes
    );
    Ok(RgbaImage {
        width: w as u16,
        height: h as u16,
        pixels: b[12..].to_vec(),
    })
}

#[derive(Clone, Default, Debug)]
pub struct MaterialSpec {
    pub face_side: crate::materials::FaceSide,
    pub candidates: Vec<String>,
    pub hidden: bool,
    pub unlit: bool,
    pub transparent: bool,
    pub sky: bool,
    pub portal_sky: bool,
    pub camera_portal: bool,
    pub cloud_height: f32,
    pub deforms: Vec<crate::materials::Deform>,
    pub fog: Option<[f32; 4]>,
    pub stages: Vec<crate::materials::Stage>,
}

pub fn read_materials(assets: &mut Assets) -> Result<BTreeMap<String, MaterialSpec>> {
    let files = assets
        .names()
        .filter(|n| n.ends_with(".shader"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut result = BTreeMap::new();
    for name in files {
        let bytes = assets.read(&name)?;
        let text = String::from_utf8_lossy(&bytes);
        result.extend(
            crate::materials::parse(&text).with_context(|| format!("Material file {name}"))?,
        );
    }
    Ok(result)
}

pub fn resolve(
    assets: &Assets,
    name: &str,
    specs: &BTreeMap<String, MaterialSpec>,
) -> Option<String> {
    let key = name.trim_start_matches('/').to_ascii_lowercase();
    let candidates = specs
        .get(&key)
        // Model declarations often name a shader using its image extension.
        .or_else(|| key.rsplit_once('.').and_then(|(stem, _)| specs.get(stem)))
        .map(|s| s.candidates.as_slice())
        .unwrap_or(&[]);
    for candidate in candidates
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(key.as_str()))
    {
        let candidate = candidate.trim_start_matches('/');
        let stem = candidate
            .rsplit_once('.')
            .map(|(s, _)| s)
            .unwrap_or(candidate);
        for ext in ["ftx", "tga", "jpg", "png"] {
            let path = format!("{stem}.{ext}");
            if assets.contains(&path) {
                return Some(path);
            }
        }
    }
    None
}

pub fn decode(assets: &mut Assets, name: &str) -> Result<RgbaImage> {
    let bytes = assets.read(name)?;
    if name.ends_with(".ftx") {
        return decode_ftx(&bytes).with_context(|| name.to_owned());
    }
    let format = if name.ends_with(".tga") {
        image::ImageFormat::Tga
    } else if name.ends_with(".jpg") {
        image::ImageFormat::Jpeg
    } else {
        image::ImageFormat::Png
    };
    let mut reader = image::io::Reader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::io::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode()?.to_rgba8();
    ensure!(image.width() > 0 && image.height() > 0, "Empty image");
    Ok(RgbaImage {
        width: image.width() as u16,
        height: image.height() as u16,
        pixels: image.into_raw(),
    })
}

const ETC_MODS: [[i32; 2]; 8] = [
    [2, 8],
    [5, 17],
    [9, 29],
    [13, 42],
    [18, 60],
    [24, 80],
    [33, 106],
    [47, 183],
];

const EAC_TABLES: [[i32; 8]; 16] = [
    [-3, -6, -9, -15, 2, 5, 8, 14],
    [-3, -7, -10, -13, 2, 6, 9, 12],
    [-2, -5, -8, -13, 1, 4, 7, 12],
    [-2, -4, -6, -13, 1, 3, 5, 12],
    [-3, -6, -8, -12, 2, 5, 7, 11],
    [-3, -7, -9, -11, 2, 6, 8, 10],
    [-4, -7, -8, -11, 3, 6, 7, 10],
    [-3, -5, -8, -11, 2, 4, 7, 10],
    [-2, -6, -8, -10, 1, 5, 7, 9],
    [-2, -5, -8, -10, 1, 4, 7, 9],
    [-2, -4, -8, -10, 1, 3, 7, 9],
    [-2, -5, -7, -10, 1, 4, 6, 9],
    [-3, -4, -7, -10, 2, 3, 6, 9],
    [-1, -2, -3, -10, 0, 1, 2, 9],
    [-4, -6, -8, -9, 3, 5, 7, 8],
    [-3, -5, -7, -9, 2, 4, 6, 8],
];

const EAC_MIN: [i32; 16] = build_eac_extremes(false);
const EAC_MAX: [i32; 16] = build_eac_extremes(true);

const fn build_eac_extremes(max_side: bool) -> [i32; 16] {
    let mut out = [0i32; 16];
    let mut t = 0usize;
    while t < 16 {
        let mut v = EAC_TABLES[t][0];
        let mut i = 1usize;
        while i < 8 {
            if (max_side && EAC_TABLES[t][i] > v) || (!max_side && EAC_TABLES[t][i] < v) {
                v = EAC_TABLES[t][i];
            }
            i += 1;
        }
        out[t] = v;
        t += 1;
    }
    out
}

/// Alpha test thresholds matching the shaders: alpha > 0 (GT0), alpha >= 90 (<0.35), alpha >= 128 (GE128).
const CLASS_OF_ALPHA: [u8; 256] = build_class_table();

const fn build_class_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        t[i] = (i > 0) as u8 | (((i >= 90) as u8) << 1) | (((i >= 128) as u8) << 2);
        i += 1;
    }
    t
}

const CUT_PEN: [[i32; 8]; 8] = build_cut_pen();

const fn build_cut_pen() -> [[i32; 8]; 8] {
    let mut m = [[0i32; 8]; 8];
    let mut s = 0usize;
    while s < 8 {
        let mut d = 0usize;
        while d < 8 {
            let x = s ^ d;
            m[s][d] = (((x & 1) != 0) as i32) * 4096
                + (((x & 2) != 0) as i32) * 2048
                + (((x & 4) != 0) as i32) * 1024;
            d += 1;
        }
        s += 1;
    }
    m
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Etc2Level {
    pub width: u16,
    pub height: u16,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Etc2Mipchain {
    pub orig_width: u16,
    pub orig_height: u16,
    pub has_alpha: bool,
    pub levels: Vec<Etc2Level>,
}

impl Etc2Mipchain {
    const MAGIC: &'static [u8; 8] = b"LGETC2V2";

    pub fn to_bytes(&self) -> Vec<u8> {
        let payload_bytes: usize = self.levels.iter().map(|l| 8 + l.bytes.len()).sum();
        let mut out = Vec::with_capacity(16 + payload_bytes);
        out.extend_from_slice(Self::MAGIC);
        out.extend_from_slice(&self.orig_width.to_le_bytes());
        out.extend_from_slice(&self.orig_height.to_le_bytes());
        out.push(u8::from(self.has_alpha));
        out.push(self.levels.len() as u8);
        out.extend_from_slice(&0u16.to_le_bytes());
        for level in &self.levels {
            out.extend_from_slice(&level.width.to_le_bytes());
            out.extend_from_slice(&level.height.to_le_bytes());
            out.extend_from_slice(&(level.bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&level.bytes);
        }
        out
    }

    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 16 || &data[0..8] != Self::MAGIC {
            return None;
        }
        let orig_width = u16::from_le_bytes([data[8], data[9]]);
        let orig_height = u16::from_le_bytes([data[10], data[11]]);
        let has_alpha = data[12] != 0;
        let count = data[13] as usize;
        if orig_width == 0 || orig_height == 0 || count == 0 || count > 16 {
            return None;
        }
        let mut cursor = 16usize;
        let mut levels = Vec::with_capacity(count);
        let bytes_per_block = if has_alpha { 16usize } else { 8usize };
        for _ in 0..count {
            if cursor + 8 > data.len() {
                return None;
            }
            let width = u16::from_le_bytes([data[cursor], data[cursor + 1]]);
            let height = u16::from_le_bytes([data[cursor + 2], data[cursor + 3]]);
            let len = u32::from_le_bytes([
                data[cursor + 4],
                data[cursor + 5],
                data[cursor + 6],
                data[cursor + 7],
            ]) as usize;
            cursor += 8;
            let expected = (width as usize).div_ceil(4) * (height as usize).div_ceil(4) * bytes_per_block;
            if width == 0 || height == 0 || len != expected || cursor + len > data.len() {
                return None;
            }
            levels.push(Etc2Level {
                width,
                height,
                bytes: data[cursor..cursor + len].to_vec(),
            });
            cursor += len;
        }
        if cursor != data.len() {
            return None;
        }
        Some(Self {
            orig_width,
            orig_height,
            has_alpha,
            levels,
        })
    }
}

#[inline]
fn fit_subblock(
    pixels: &[[u8; 4]; 16],
    indices: &[usize; 8],
    base: [i32; 3],
) -> (u64, u64, u64) {
    let mut dl = [0i32; 8];
    let mut max_abs = 0i32;
    for (slot, &k) in indices.iter().enumerate() {
        let p = pixels[k];
        let d = ((p[0] as i32 - base[0]) + (p[1] as i32 - base[1]) * 2 + (p[2] as i32 - base[2])) >> 2;
        dl[slot] = d;
        max_abs = max_abs.max(d.abs());
    }
    let first_t = if max_abs <= 12 {
        0
    } else if max_abs <= 23 {
        1
    } else if max_abs <= 35 {
        2
    } else if max_abs <= 51 {
        3
    } else if max_abs <= 70 {
        4
    } else if max_abs <= 93 {
        5
    } else {
        6
    };
    let mut best_table = first_t as u64;
    let mut best_msb = 0u64;
    let mut best_lsb = 0u64;
    let mut best_err = i32::MAX;
    for t in first_t..=(first_t + 1).min(7) {
        let [small, large] = ETC_MODS[t];
        let mid = small + large;
        let mut msb = 0u64;
        let mut lsb = 0u64;
        let mut err = 0i32;
        for (slot, &k) in indices.iter().enumerate() {
            let d = dl[slot];
            let neg = d < 0;
            let big = d.abs() * 2 > mid;
            let m = match (neg, big) {
                (false, false) => small,
                (false, true) => large,
                (true, false) => -small,
                (true, true) => -large,
            };
            let p = pixels[k];
            let dr = (base[0] + m).clamp(0, 255) - p[0] as i32;
            let dg = (base[1] + m).clamp(0, 255) - p[1] as i32;
            let db = (base[2] + m).clamp(0, 255) - p[2] as i32;
            err += dr * dr + dg * dg * 2 + db * db;
            if neg {
                msb |= 1u64 << k;
            }
            if big {
                lsb |= 1u64 << k;
            }
        }
        if err < best_err {
            best_err = err;
            best_table = t as u64;
            best_msb = msb;
            best_lsb = lsb;
        }
    }
    (best_table, best_msb, best_lsb)
}

/// Encode a 4x4 block (column-major `k = x * 4 + y`) into an 8-byte ETC2 RGB8 block.
pub fn encode_etc2_rgb8_block(pixels: &[[u8; 4]; 16]) -> [u8; 8] {
    const SUB_FLIP0: [[usize; 8]; 2] = [[0, 1, 2, 3, 4, 5, 6, 7], [8, 9, 10, 11, 12, 13, 14, 15]];
    const SUB_FLIP1: [[usize; 8]; 2] = [[0, 1, 4, 5, 8, 9, 12, 13], [2, 3, 6, 7, 10, 11, 14, 15]];

    let avg = |idxs: &[usize; 8]| -> [i32; 3] {
        let (mut r, mut g, mut b) = (0i32, 0i32, 0i32);
        for &k in idxs {
            r += pixels[k][0] as i32;
            g += pixels[k][1] as i32;
            b += pixels[k][2] as i32;
        }
        [(r + 4) >> 3, (g + 4) >> 3, (b + 4) >> 3]
    };

    let f0_a = avg(&SUB_FLIP0[0]);
    let f0_b = avg(&SUB_FLIP0[1]);
    let f1_a = avg(&SUB_FLIP1[0]);
    let f1_b = avg(&SUB_FLIP1[1]);
    let dist0 = (f0_a[0] - f0_b[0]).abs() + (f0_a[1] - f0_b[1]).abs() + (f0_a[2] - f0_b[2]).abs();
    let dist1 = (f1_a[0] - f1_b[0]).abs() + (f1_a[1] - f1_b[1]).abs() + (f1_a[2] - f1_b[2]).abs();
    let (flip, subs, avg0, avg1) = if dist1 > dist0 {
        (1u64, &SUB_FLIP1, f1_a, f1_b)
    } else {
        (0u64, &SUB_FLIP0, f0_a, f0_b)
    };

    let q5_0 = avg0.map(|c| (c * 31 + 127) / 255);
    let q5_1 = avg1.map(|c| (c * 31 + 127) / 255);
    let dr = q5_1[0] - q5_0[0];
    let dg = q5_1[1] - q5_0[1];
    let db = q5_1[2] - q5_0[2];
    let use_diff = (-4..=3).contains(&dr) && (-4..=3).contains(&dg) && (-4..=3).contains(&db);

    let (color_bits, diff_bit, base0, base1) = if use_diff {
        let b0 = q5_0.map(|q| (q << 3) | (q >> 2));
        let b1 = q5_1.map(|q| (q << 3) | (q >> 2));
        let r_field = ((q5_0[0] as u64) << 3) | ((dr as u8 & 0x7) as u64);
        let g_field = ((q5_0[1] as u64) << 3) | ((dg as u8 & 0x7) as u64);
        let b_field = ((q5_0[2] as u64) << 3) | ((db as u8 & 0x7) as u64);
        ((r_field << 16) | (g_field << 8) | b_field, 1u64, b0, b1)
    } else {
        let q4_0 = avg0.map(|c| (c * 15 + 127) / 255);
        let q4_1 = avg1.map(|c| (c * 15 + 127) / 255);
        let b0 = q4_0.map(|q| (q << 4) | q);
        let b1 = q4_1.map(|q| (q << 4) | q);
        let r_field = ((q4_0[0] as u64) << 4) | (q4_1[0] as u64);
        let g_field = ((q4_0[1] as u64) << 4) | (q4_1[1] as u64);
        let b_field = ((q4_0[2] as u64) << 4) | (q4_1[2] as u64);
        ((r_field << 16) | (g_field << 8) | b_field, 0u64, b0, b1)
    };

    let (t0, msb0, lsb0) = fit_subblock(pixels, &subs[0], base0);
    let (t1, msb1, lsb1) = fit_subblock(pixels, &subs[1], base1);
    let block = (color_bits << 40)
        | (t0 << 37)
        | (t1 << 34)
        | (diff_bit << 33)
        | (flip << 32)
        | ((msb0 | msb1) << 16)
        | (lsb0 | lsb1);
    block.to_be_bytes()
}

/// Encode a 4x4 block's alpha channel into an 8-byte EAC 8-bit alpha block.
/// Constant and {0, 255} blocks are encoded losslessly; other blocks pick the candidate
/// header minimizing squared error plus penalties for crossing the shader cutout thresholds.
pub fn encode_eac_alpha_block(pixels: &[[u8; 4]; 16]) -> [u8; 8] {
    let mut min_a = 255i32;
    let mut max_a = 0i32;
    let mut binary_only = true;
    for p in pixels {
        let a = p[3] as i32;
        if a < min_a {
            min_a = a;
        }
        if a > max_a {
            max_a = a;
        }
        if a != 0 && a != 255 {
            binary_only = false;
        }
    }
    if min_a == max_a {
        // Table 13 entry 4 has modifier 0 -> exact lossless constant alpha.
        let word = ((min_a as u64) << 56) | (1u64 << 52) | (13u64 << 48) | 0x9249_2492_4924u64;
        return word.to_be_bytes();
    }
    if binary_only {
        // Table 0 with mult 15 and base 225: selector 3 -> 225 - 15*15 = 0, selector 7 -> 435 -> 255.
        let mut indices = 0u64;
        for (k, p) in pixels.iter().enumerate() {
            let sel = if p[3] == 255 { 7u64 } else { 3u64 };
            indices |= sel << ((15 - k) * 3);
        }
        let word = (225u64 << 56) | (15u64 << 52) | indices;
        return word.to_be_bytes();
    }

    const CAND_TABLES: [usize; 3] = [11, 13, 15];
    let span = max_a - min_a;
    let mut sa_arr = [0i32; 16];
    let mut src_cls = [0usize; 16];
    for k in 0..16 {
        let a = pixels[k][3] as usize;
        sa_arr[k] = a as i32;
        src_cls[k] = CLASS_OF_ALPHA[a] as usize;
    }
    let mut best_cost = i32::MAX;
    let mut best_base = 0i32;
    let mut best_mult = 1i32;
    let mut best_table = 11usize;
    for t in CAND_TABLES {
        let row = &EAC_TABLES[t];
        let mlo = EAC_MIN[t];
        let mhi = EAC_MAX[t];
        let mr = mhi - mlo;
        let me = ((span * 2 + mr) / (2 * mr)).clamp(1, 15);
        for mi in 0..2 {
            let mult = if mi == 0 { me } else { (me + 1).min(15) };
            if mi == 1 && mult == me {
                continue;
            }
            let b1 = (min_a - mlo * mult).clamp(0, 255);
            let b2 = (max_a - mhi * mult).clamp(0, 255);
            for (bi, &base) in [b1, b2].iter().enumerate() {
                if bi == 1 && b2 == b1 {
                    continue;
                }
                let mut vals = [0i32; 8];
                let mut vc = [0usize; 8];
                for i in 0..8 {
                    let v = (base + row[i] * mult).clamp(0, 255);
                    vals[i] = v;
                    vc[i] = CLASS_OF_ALPHA[v as usize] as usize;
                }
                let mut cost = 0i32;
                for k in 0..16 {
                    let sa = sa_arr[k];
                    let pc = &CUT_PEN[src_cls[k]];
                    let mut be = i32::MAX;
                    for i in 0..8 {
                        let d = vals[i] - sa;
                        let c = d * d + pc[vc[i]];
                        if c < be {
                            be = c;
                        }
                    }
                    cost += be;
                    if cost >= best_cost {
                        break;
                    }
                }
                if cost < best_cost {
                    best_cost = cost;
                    best_base = base;
                    best_mult = mult;
                    best_table = t;
                }
            }
        }
    }

    let row = &EAC_TABLES[best_table];
    let mut indices = 0u64;
    for k in 0..16 {
        let sa = sa_arr[k];
        let pc = &CUT_PEN[src_cls[k]];
        let mut best_idx = 0u64;
        let mut best_e = i32::MAX;
        for (idx, &m) in row.iter().enumerate() {
            let val = (best_base + m * best_mult).clamp(0, 255);
            let e = (val - sa) * (val - sa) + pc[CLASS_OF_ALPHA[val as usize] as usize];
            if e < best_e {
                best_e = e;
                best_idx = idx as u64;
            }
        }
        indices |= best_idx << ((15 - k) * 3);
    }
    let word = ((best_base as u64) << 56)
        | ((best_mult as u64) << 52)
        | ((best_table as u64) << 48)
        | indices;
    word.to_be_bytes()
}

/// Whether this material stage draws through an opaque cutout (`GT0`, `GE128` or `<0.35`) that
/// always discards `alpha == 0` texels. For those stages the RGB under fully transparent matte
/// is never drawn directly, so filling it from nearby opaque texels and weighting downsampled
/// RGB by alpha keeps skirt lace / cutout edges blue instead of white without affecting blends.
pub fn stage_uses_alpha_cutout(stage: &crate::materials::Stage) -> bool {
    stage.blend == crate::materials::Blend::Opaque && matches!(stage.alpha_test, 1 | 2 | 4)
}

/// Replace RGB of `alpha == 0` texels with the RGB of the nearest seed texel (preferring
/// `alpha >= 90`, falling back to `alpha > 0`) via 4-connected multi-source BFS. Alpha itself
/// is never modified, so cutout shaders and EAC alpha encoding see identical coverage.
fn dilate_transparent_rgb(width: u16, height: u16, rgba: &mut [u8]) {
    let w = width as usize;
    let h = height as usize;
    let n = w * h;
    if w == 0 || h == 0 || rgba.len() < n * 4 {
        return;
    }
    if !rgba[..n * 4].chunks_exact(4).any(|p| p[3] == 0) {
        return;
    }
    for min_alpha in [90u8, 1u8] {
        let mut src = vec![u32::MAX; n];
        let mut queue = Vec::with_capacity(n);
        for i in 0..n {
            if rgba[i * 4 + 3] >= min_alpha {
                src[i] = i as u32;
                queue.push(i as u32);
            }
        }
        if queue.is_empty() {
            continue;
        }
        let mut head = 0usize;
        while head < queue.len() {
            let cur = queue[head] as usize;
            head += 1;
            let cx = cur % w;
            let cy = cur / w;
            let from = src[cur];
            if cx + 1 < w && src[cur + 1] == u32::MAX {
                src[cur + 1] = from;
                queue.push((cur + 1) as u32);
            }
            if cx > 0 && src[cur - 1] == u32::MAX {
                src[cur - 1] = from;
                queue.push((cur - 1) as u32);
            }
            if cy + 1 < h && src[cur + w] == u32::MAX {
                src[cur + w] = from;
                queue.push((cur + w) as u32);
            }
            if cy > 0 && src[cur - w] == u32::MAX {
                src[cur - w] = from;
                queue.push((cur - w) as u32);
            }
        }
        for i in 0..n {
            if rgba[i * 4 + 3] == 0 {
                let s = src[i];
                if s != u32::MAX {
                    let s = (s as usize) * 4;
                    let (r, g, b) = (rgba[s], rgba[s + 1], rgba[s + 2]);
                    rgba[i * 4] = r;
                    rgba[i * 4 + 1] = g;
                    rgba[i * 4 + 2] = b;
                }
            }
        }
        return;
    }
}

pub fn compress_etc2_level(
    width: u16,
    height: u16,
    rgba: &[u8],
    has_alpha: bool,
    cutout_alpha: bool,
) -> Vec<u8> {
    let work: std::borrow::Cow<'_, [u8]> = if cutout_alpha {
        let mut v = rgba.to_vec();
        dilate_transparent_rgb(width, height, &mut v);
        std::borrow::Cow::Owned(v)
    } else {
        std::borrow::Cow::Borrowed(rgba)
    };
    let data = work.as_ref();
    let w = width as usize;
    let h = height as usize;
    let bx_count = w.div_ceil(4);
    let by_count = h.div_ceil(4);
    let bytes_per_block = if has_alpha { 16 } else { 8 };
    let mut out = Vec::with_capacity(bx_count * by_count * bytes_per_block);
    let mut block_pixels = [[0u8; 4]; 16];
    for by in 0..by_count {
        for bx in 0..bx_count {
            for x in 0..4 {
                let px = (bx * 4 + x).min(w - 1);
                for y in 0..4 {
                    let py = (by * 4 + y).min(h - 1);
                    let src = (py * w + px) * 4;
                    block_pixels[x * 4 + y] = [data[src], data[src + 1], data[src + 2], data[src + 3]];
                }
            }
            if has_alpha {
                out.extend_from_slice(&encode_eac_alpha_block(&block_pixels));
            }
            out.extend_from_slice(&encode_etc2_rgb8_block(&block_pixels));
        }
    }
    out
}

pub fn downsample_2x(
    width: u16,
    height: u16,
    rgba: &[u8],
    alpha_weighted: bool,
) -> (u16, u16, Vec<u8>) {
    let nw = (width / 2).max(1);
    let nh = (height / 2).max(1);
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![0u8; nw as usize * nh as usize * 4];
    for y in 0..nh as usize {
        let y0 = (y * 2).min(h - 1);
        let y1 = (y * 2 + 1).min(h - 1);
        for x in 0..nw as usize {
            let x0 = (x * 2).min(w - 1);
            let x1 = (x * 2 + 1).min(w - 1);
            let i00 = (y0 * w + x0) * 4;
            let i10 = (y0 * w + x1) * 4;
            let i01 = (y1 * w + x0) * 4;
            let i11 = (y1 * w + x1) * 4;
            let dst = (y * nw as usize + x) * 4;
            let a00 = rgba[i00 + 3] as u32;
            let a10 = rgba[i10 + 3] as u32;
            let a01 = rgba[i01 + 3] as u32;
            let a11 = rgba[i11 + 3] as u32;
            let wsum = a00 + a10 + a01 + a11;
            for c in 0..3 {
                out[dst + c] = if alpha_weighted && wsum > 0 {
                    ((rgba[i00 + c] as u32 * a00
                        + rgba[i10 + c] as u32 * a10
                        + rgba[i01 + c] as u32 * a01
                        + rgba[i11 + c] as u32 * a11
                        + wsum / 2)
                        / wsum) as u8
                } else {
                    ((rgba[i00 + c] as u32
                        + rgba[i10 + c] as u32
                        + rgba[i01 + c] as u32
                        + rgba[i11 + c] as u32
                        + 2)
                        >> 2) as u8
                };
            }
            out[dst + 3] = ((wsum + 2) >> 2) as u8;
        }
    }
    (nw, nh, out)
}

pub fn build_etc2_mipchain(
    image: RgbaImage,
    max_dim: u16,
    mipmaps: bool,
    cutout_alpha: bool,
) -> Etc2Mipchain {
    let orig_width = image.width;
    let orig_height = image.height;
    let has_alpha = image.pixels.chunks_exact(4).any(|p| p[3] < 255);
    let mut w = image.width;
    let mut h = image.height;
    let mut pixels = image.pixels;
    if has_alpha && cutout_alpha {
        // Clean white matte out of transparent texels before pre-scaling and mipmap generation
        // so plain-RGB fallback averages (all 4 texels alpha == 0) stay skirt-blue too.
        dilate_transparent_rgb(w, h, &mut pixels);
    }
    while (w > max_dim || h > max_dim) && (w > 1 || h > 1) {
        let (nw, nh, next) = downsample_2x(w, h, &pixels, cutout_alpha);
        w = nw;
        h = nh;
        pixels = next;
    }
    let mut levels = Vec::new();
    loop {
        levels.push(Etc2Level {
            width: w,
            height: h,
            bytes: compress_etc2_level(w, h, &pixels, has_alpha, cutout_alpha),
        });
        if !mipmaps || (w == 1 && h == 1) {
            break;
        }
        let (nw, nh, next) = downsample_2x(w, h, &pixels, cutout_alpha);
        w = nw;
        h = nh;
        pixels = next;
    }
    Etc2Mipchain {
        orig_width,
        orig_height,
        has_alpha,
        levels,
    }
}

fn cache_file_path(
    key: &str,
    max_dim: u16,
    mipmaps: bool,
    cutout_alpha: bool,
) -> Option<std::path::PathBuf> {
    let dir = crate::android::etc2_cache_dir()?;
    let mut hash = 0xcbf29ce484222325u64;
    for &b in key.as_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash ^= ((max_dim as u64) << 2) | ((u64::from(mipmaps)) << 1) | u64::from(cutout_alpha);
    hash = hash.wrapping_mul(0x100000001b3);
    Some(dir.join(format!("{hash:016x}.etc2")))
}

const GL_COMPRESSED_RGB8_ETC2: u32 = 0x9274;
const GL_COMPRESSED_RGBA8_ETC2_EAC: u32 = 0x9278;
const GL_TEXTURE_BINDING_2D: u32 = 0x8069;

fn upload_etc2_mipchain(
    chain: &Etc2Mipchain,
    repeat: bool,
) -> Option<macroquad::prelude::Texture2D> {
    use macroquad::prelude::*;
    unsafe {
        let gl = get_internal_gl();
        let wrap = if repeat {
            macroquad::miniquad::TextureWrap::Repeat
        } else {
            macroquad::miniquad::TextureWrap::Clamp
        };
        let id = gl.quad_context.new_texture(
            macroquad::miniquad::TextureAccess::Static,
            macroquad::miniquad::TextureSource::Empty,
            macroquad::miniquad::TextureParams {
                format: macroquad::miniquad::TextureFormat::RGBA8,
                wrap,
                min_filter: FilterMode::Linear,
                mag_filter: FilterMode::Linear,
                mipmap_filter: if chain.levels.len() > 1 {
                    macroquad::miniquad::MipmapFilterMode::Linear
                } else {
                    macroquad::miniquad::MipmapFilterMode::None
                },
                width: chain.orig_width as u32,
                height: chain.orig_height as u32,
                ..Default::default()
            },
        );
        let macroquad::miniquad::RawId::OpenGl(raw) = gl.quad_context.texture_raw_id(id);
        let mut prev_tex: i32 = 0;
        macroquad::miniquad::gl::glGetIntegerv(GL_TEXTURE_BINDING_2D, &mut prev_tex);
        macroquad::miniquad::gl::glBindTexture(macroquad::miniquad::gl::GL_TEXTURE_2D, raw);
        while macroquad::miniquad::gl::glGetError() != 0 {}

        let internal_format = if chain.has_alpha {
            GL_COMPRESSED_RGBA8_ETC2_EAC
        } else {
            GL_COMPRESSED_RGB8_ETC2
        };
        let last_level = (chain.levels.len() - 1) as i32;
        macroquad::miniquad::gl::glTexParameteri(
            macroquad::miniquad::gl::GL_TEXTURE_2D,
            macroquad::miniquad::gl::GL_TEXTURE_BASE_LEVEL,
            0,
        );
        macroquad::miniquad::gl::glTexParameteri(
            macroquad::miniquad::gl::GL_TEXTURE_2D,
            macroquad::miniquad::gl::GL_TEXTURE_MAX_LEVEL,
            last_level,
        );
        for (idx, level) in chain.levels.iter().enumerate() {
            macroquad::miniquad::gl::glCompressedTexImage2D(
                macroquad::miniquad::gl::GL_TEXTURE_2D,
                idx as i32,
                internal_format,
                level.width as i32,
                level.height as i32,
                0,
                level.bytes.len() as i32,
                level.bytes.as_ptr() as *const _,
            );
        }
        let err = macroquad::miniquad::gl::glGetError();
        macroquad::miniquad::gl::glBindTexture(
            macroquad::miniquad::gl::GL_TEXTURE_2D,
            prev_tex as u32,
        );
        if err != 0 {
            gl.quad_context.delete_texture(id);
            return None;
        }
        Some(Texture2D::from_miniquad_texture(id))
    }
}

fn upload_rgba8_fallback(
    image: &RgbaImage,
    repeat: bool,
    mipmaps: bool,
) -> macroquad::prelude::Texture2D {
    use macroquad::prelude::*;
    let t = Texture2D::from_rgba8(image.width, image.height, &image.pixels);
    t.set_filter(FilterMode::Linear);
    unsafe {
        let gl = get_internal_gl();
        if repeat {
            gl.quad_context.texture_set_wrap(
                t.raw_miniquad_id(),
                macroquad::miniquad::TextureWrap::Repeat,
                macroquad::miniquad::TextureWrap::Repeat,
            );
        }
        if mipmaps {
            gl.quad_context.texture_generate_mipmaps(t.raw_miniquad_id());
            gl.quad_context.texture_set_min_filter(
                t.raw_miniquad_id(),
                FilterMode::Linear,
                macroquad::miniquad::MipmapFilterMode::Linear,
            );
        }
    }
    t
}

/// Upload a decoded image to OpenGL at its exact dimensions (no preset downscaling), using hardware ETC2 on Android.
pub fn upload_gpu_unscaled(
    cache_key: &str,
    image: RgbaImage,
    repeat: bool,
    mipmaps: bool,
) -> macroquad::prelude::Texture2D {
    upload_gpu_with_limit(
        cache_key,
        image,
        repeat,
        mipmaps,
        if crate::android::is_android() { 8192 } else { 4096 },
        false,
    )
}

/// Upload a decoded image to OpenGL, using hardware ETC2 + precomputed mipmaps + disk cache on Android.
pub fn upload_gpu(
    cache_key: &str,
    image: RgbaImage,
    repeat: bool,
    mipmaps: bool,
    cutout_alpha: bool,
) -> macroquad::prelude::Texture2D {
    let max_dim = crate::android::active_preset().max_texture_size();
    upload_gpu_with_limit(cache_key, image, repeat, mipmaps, max_dim, cutout_alpha)
}

fn upload_gpu_with_limit(
    cache_key: &str,
    image: RgbaImage,
    repeat: bool,
    mipmaps: bool,
    max_dim: u16,
    cutout_alpha: bool,
) -> macroquad::prelude::Texture2D {
    if !crate::android::is_android() || (image.width < 4 && image.height < 4) {
        return upload_rgba8_fallback(&image, repeat, mipmaps);
    }
    let cache_path = (!cache_key.is_empty())
        .then(|| cache_file_path(cache_key, max_dim, mipmaps, cutout_alpha))
        .flatten();
    if let Some(path) = &cache_path {
        if let Ok(bytes) = std::fs::read(path) {
            if let Some(chain) = Etc2Mipchain::from_bytes(&bytes) {
                if let Some(tex) = upload_etc2_mipchain(&chain, repeat) {
                    return tex;
                }
            }
        }
    }
    let fallback_copy = RgbaImage {
        width: image.width,
        height: image.height,
        pixels: image.pixels.clone(),
    };
    let chain = build_etc2_mipchain(image, max_dim, mipmaps, cutout_alpha);
    if let Some(path) = &cache_path {
        let _ = std::fs::write(path, chain.to_bytes());
    }
    upload_etc2_mipchain(&chain, repeat)
        .unwrap_or_else(|| upload_rgba8_fallback(&fallback_copy, repeat, mipmaps))
}

thread_local! {
    static GPU_CACHE: std::cell::RefCell<BTreeMap<(String, u16, bool, bool, bool), macroquad::prelude::Texture2D>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
}

/// Load and upload a 3D texture by asset path, checking the in-memory and on-disk `.etc2` caches first on Android
/// so cached textures skip `.pk3` reading and image decoding entirely.
pub fn load_gpu(
    assets: &mut Assets,
    path: &str,
    repeat: bool,
    mipmaps: bool,
    cutout_alpha: bool,
) -> Result<macroquad::prelude::Texture2D> {
    if crate::android::is_android() {
        let max_dim = crate::android::active_preset().max_texture_size();
        let mem_key = (path.to_owned(), max_dim, repeat, mipmaps, cutout_alpha);
        if let Some(tex) = GPU_CACHE.with(|c| c.borrow().get(&mem_key).cloned()) {
            return Ok(tex);
        }
        if let Some(cache_path) = cache_file_path(path, max_dim, mipmaps, cutout_alpha) {
            if let Ok(bytes) = std::fs::read(&cache_path) {
                if let Some(chain) = Etc2Mipchain::from_bytes(&bytes) {
                    if let Some(tex) = upload_etc2_mipchain(&chain, repeat) {
                        GPU_CACHE.with(|c| {
                            let mut map = c.borrow_mut();
                            if map.len() < 1536 {
                                map.insert(mem_key, tex.clone());
                            }
                        });
                        return Ok(tex);
                    }
                }
            }
        }
        let image = decode(assets, path)?;
        let tex = upload_gpu(path, image, repeat, mipmaps, cutout_alpha);
        GPU_CACHE.with(|c| {
            let mut map = c.borrow_mut();
            if map.len() < 1536 {
                map.insert(mem_key, tex.clone());
            }
        });
        return Ok(tex);
    }
    let image = decode(assets, path)?;
    Ok(upload_gpu(path, image, repeat, mipmaps, cutout_alpha))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ftx_preserves_rgba_and_rejects_bad_sizes() {
        let mut b = Vec::new();
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&[17, 23, 42, 255]);
        let image = decode_ftx(&b).unwrap();
        assert_eq!(image.pixels, [17, 23, 42, 255]);
        b.pop();
        assert!(decode_ftx(&b).is_err());
        b[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_ftx(&b).is_err());
        assert!(decode_ftx(&[]).is_err());
    }

    #[test]
    fn etc2_mipchain_compresses_and_roundtrips_binary_cache() {
        let mut pixels = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16u8 {
            for x in 0..16u8 {
                pixels.extend_from_slice(&[x * 16, y * 16, 128, 255]);
            }
        }
        let chain = build_etc2_mipchain(
            RgbaImage {
                width: 16,
                height: 16,
                pixels,
            },
            8,
            true,
            false,
        );
        assert!(!chain.has_alpha);
        assert_eq!(chain.orig_width, 16);
        assert_eq!(chain.orig_height, 16);
        assert_eq!(chain.levels.len(), 4); // 8x8, 4x4, 2x2, 1x1
        assert_eq!(chain.levels[0].width, 8);
        assert_eq!(chain.levels[0].bytes.len(), 4 * 8); // 2x2 blocks * 8 bytes
        assert_eq!(chain.levels[3].width, 1);
        assert_eq!(chain.levels[3].bytes.len(), 8); // 1x1 block * 8 bytes

        let encoded = chain.to_bytes();
        let decoded = Etc2Mipchain::from_bytes(&encoded).expect("valid etc2 cache");
        assert_eq!(chain, decoded);

        // Alpha block test (constant and gradient)
        let const_block = [[10, 20, 30, 173]; 16];
        let eac_const = u64::from_be_bytes(encode_eac_alpha_block(&const_block));
        assert_eq!((eac_const >> 56) as u8, 173);
        assert_eq!((eac_const >> 48) & 0xF, 13);
    }

    fn decode_eac_test_block(block: &[u8]) -> [u8; 16] {
        let word = u64::from_be_bytes(block.try_into().unwrap());
        let base = ((word >> 56) & 0xff) as i32;
        let mult = ((word >> 52) & 0xf) as i32;
        let table = ((word >> 48) & 0xf) as usize;
        let mut out = [0u8; 16];
        for k in 0..16 {
            let sel = ((word >> ((15 - k) * 3)) & 7) as usize;
            let v = base + EAC_TABLES[table][sel] * mult;
            out[k] = v.clamp(0, 255) as u8;
        }
        out
    }

    fn decode_etc2_test_rgb8_block(block: &[u8]) -> [[u8; 3]; 16] {
        let w = u64::from_be_bytes(block.try_into().unwrap());
        let diff = ((w >> 33) & 1) != 0;
        let flip = ((w >> 32) & 1) != 0;
        let mut base = [[0i32; 3]; 2];
        if diff {
            let r = ((w >> 59) & 0x1f) as i32;
            let g = ((w >> 51) & 0x1f) as i32;
            let b = ((w >> 43) & 0x1f) as i32;
            let se = |v: i32| if v & 4 != 0 { v - 8 } else { v };
            let dr = se(((w >> 56) & 7) as i32);
            let dg = se(((w >> 48) & 7) as i32);
            let db = se(((w >> 40) & 7) as i32);
            for (c, (v, d)) in [(r, dr), (g, dg), (b, db)].into_iter().enumerate() {
                let q1 = v + d;
                base[0][c] = (v << 3) | (v >> 2);
                base[1][c] = (q1 << 3) | (q1 >> 2);
            }
        } else {
            for c in 0..3 {
                let shift = 56 - c * 8;
                let q0 = ((w >> (shift + 4)) & 0xf) as i32;
                let q1 = ((w >> shift) & 0xf) as i32;
                base[0][c] = (q0 << 4) | q0;
                base[1][c] = (q1 << 4) | q1;
            }
        }
        let t0 = ((w >> 37) & 7) as usize;
        let t1 = ((w >> 34) & 7) as usize;
        let msb = (w >> 16) & 0xffff;
        let lsb = w & 0xffff;
        let mut out = [[0u8; 3]; 16];
        for x in 0..4usize {
            for y in 0..4usize {
                let k = x * 4 + y;
                let si = if !flip {
                    if x < 2 {
                        0
                    } else {
                        1
                    }
                } else if y < 2 {
                    0
                } else {
                    1
                };
                let sel = (((msb >> k) & 1) << 1) | ((lsb >> k) & 1);
                let tb = if si == 0 { t0 } else { t1 };
                let modv = match sel {
                    0 => ETC_MODS[tb][0],
                    1 => ETC_MODS[tb][1],
                    2 => -ETC_MODS[tb][0],
                    _ => -ETC_MODS[tb][1],
                };
                for c in 0..3 {
                    out[k][c] = (base[si][c] + modv).clamp(0, 255) as u8;
                }
            }
        }
        out
    }

    #[test]
    fn eac_alpha_lossless_const_and_binary_cutout() {
        for a in [0u8, 1, 44, 89, 90, 128, 173, 254, 255] {
            let block = [[17u8, 29, 133, a]; 16];
            let dec = decode_eac_test_block(&encode_eac_alpha_block(&block));
            assert_eq!(dec, [a; 16], "constant alpha {a} must be exact");
        }
        let mut bin = [[0u8; 4]; 16];
        for (k, p) in bin.iter_mut().enumerate() {
            p[3] = if (k / 4 + k % 4) % 2 == 0 { 255 } else { 0 };
        }
        let enc = encode_eac_alpha_block(&bin);
        let dec = decode_eac_test_block(&enc);
        for k in 0..16 {
            assert_eq!(dec[k], bin[k][3], "binary cutout texel {k} must be exact");
        }
    }

    #[test]
    fn eac_alpha_preserves_cutout_thresholds_on_mixed_alpha() {
        let vals = [0u8, 25, 45, 85, 96, 120, 145, 200, 255];
        let mut block = [[30u8, 22, 140, 0]; 16];
        for y in 0..4 {
            for x in 0..4 {
                block[x * 4 + y][3] = vals[(x + y * 2) % vals.len()];
            }
        }
        let dec = decode_eac_test_block(&encode_eac_alpha_block(&block));
        for k in 0..16 {
            let s = block[k][3];
            assert_eq!(dec[k] >= 90, s >= 90, "cutout 90 flip at texel {k}");
            assert_eq!(dec[k] >= 128, s >= 128, "cutout 128 flip at texel {k}");
            assert_eq!(dec[k] > 0, s > 0, "cutout 0 flip at texel {k}");
        }
    }

    #[test]
    fn cutout_encoding_dilates_white_matte_and_weights_downsample_by_alpha() {
        assert_eq!(Etc2Mipchain::MAGIC, b"LGETC2V2");
        let (w, h) = (16usize, 16usize);
        let mut px = Vec::with_capacity(w * h * 4);
        for _y in 0..h {
            for x in 0..w {
                if x < 5 {
                    px.extend_from_slice(&[255, 255, 255, 0]);
                } else {
                    px.extend_from_slice(&[28, 24, 132, 255]);
                }
            }
        }

        let clean = compress_etc2_level(w as u16, h as u16, &px, true, true);
        assert_eq!(clean.len(), (w / 4) * (h / 4) * 16);
        for by in 0..(h / 4) {
            for bx in 0..(w / 4) {
                let off = (by * (w / 4) + bx) * 16;
                let da = decode_eac_test_block(&clean[off..off + 8]);
                let dr = decode_etc2_test_rgb8_block(&clean[off + 8..off + 16]);
                for x in 0..4 {
                    let src_alpha = if bx * 4 + x < 5 { 0 } else { 255 };
                    for y in 0..4 {
                        let k = x * 4 + y;
                        assert_eq!(da[k], src_alpha);
                        assert!(
                            dr[k][0] < 80 && dr[k][2] > 100,
                            "RGB near cutout must stay skirt blue, got {:?}",
                            dr[k]
                        );
                    }
                }
            }
        }

        let plain = compress_etc2_level(w as u16, h as u16, &px, true, false);
        let matte_rgb = decode_etc2_test_rgb8_block(&plain[8..16])[0];
        assert!(matte_rgb[0] > 200, "plain path keeps authored matte RGB: {matte_rgb:?}");

        // Direct dilation helper keeps alpha unchanged and handles seedless images safely.
        
        let mut small = Vec::new();
        small.extend_from_slice(&[255, 255, 255, 0]);
        small.extend_from_slice(&[20, 30, 200, 255]);
        small.extend_from_slice(&[255, 255, 255, 0]);
        small.extend_from_slice(&[255, 255, 255, 0]);
        dilate_transparent_rgb(2, 2, &mut small);
        assert_eq!(small, vec![20, 30, 200, 0, 20, 30, 200, 255, 20, 30, 200, 0, 20, 30, 200, 0]);
        let all_zero_a = vec![255u8, 255, 255, 0, 200, 200, 200, 0, 150, 150, 150, 0, 100, 100, 100, 0];
        let mut az = all_zero_a.clone();
        dilate_transparent_rgb(2, 2, &mut az);
        assert_eq!(az, all_zero_a);

        // Alpha-weighted 2x downsample ignores white alpha=0 RGB when another texel has alpha.
        let quad = [
            20u8, 40, 200, 255, 255, 255, 255, 0, 255, 255, 255, 0, 255, 255, 255, 0,
        ];
        let (nw, nh, w_out) = downsample_2x(2, 2, &quad, true);
        assert_eq!((nw, nh), (1, 1));
        assert_eq!(w_out, vec![20, 40, 200, 64]);
        let (_, _, plain_down) = downsample_2x(2, 2, &quad, false);
        assert_eq!(plain_down, vec![196, 201, 241, 64]);

        // Full alpha mipchain + v2 cache roundtrip.
        let chain = build_etc2_mipchain(
            RgbaImage {
                width: w as u16,
                height: h as u16,
                pixels: px.clone(),
            },
            8,
            true,
            true,
        );
        assert!(chain.has_alpha);
        assert!(chain.levels.len() >= 4);
        for lv in chain.levels.iter().take(3) {
            for chunk in lv.bytes.chunks_exact(16) {
                let da = decode_eac_test_block(&chunk[..8]);
                let dr = decode_etc2_test_rgb8_block(&chunk[8..]);
                for k in 0..16 {
                    if da[k] == 0 {
                        assert!(dr[k][0] < 100, "mip alpha=0 texel should have blue RGB: {:?}", dr[k]);
                    }
                }
            }
        }
        let encoded = chain.to_bytes();
        assert_eq!(&encoded[..8], b"LGETC2V2");
        assert_eq!(Etc2Mipchain::from_bytes(&encoded), Some(chain));
        let mut v1 = encoded.clone();
        v1[..8].copy_from_slice(b"LGETC2V1");
        assert!(Etc2Mipchain::from_bytes(&v1).is_none());
    }

    #[test]
    fn stage_alpha_cutout_scope_excludes_blends_and_non_discarding_alpha_tests() {
        use crate::materials::{Blend, Stage};
        for test in [1u8, 2, 4] {
            let st = Stage {
                blend: Blend::Opaque,
                alpha_test: test,
                ..Default::default()
            };
            assert!(stage_uses_alpha_cutout(&st));
        }
        for test in [0u8, 3, 5, 7] {
            let st = Stage {
                blend: Blend::Opaque,
                alpha_test: test,
                ..Default::default()
            };
            assert!(!stage_uses_alpha_cutout(&st));
        }
        for b in [Blend::Add, Blend::Filter, Blend::Alpha, Blend::AlphaAdd] {
            let st = Stage {
                blend: b,
                alpha_test: 4,
                ..Default::default()
            };
            assert!(!stage_uses_alpha_cutout(&st));
        }
    }
}

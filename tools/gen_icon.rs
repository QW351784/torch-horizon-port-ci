//! Rust port of `tools/gen_icon.py`.
//! Generates the Windows/Android sources' shared launcher icon plus the
//! Chromebook/web icons from the Android vector drawable, without Pillow.

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const VIEWPORT: usize = 108;
const SAFE_MIN: usize = 18;
const SAFE_SIZE: usize = 72;
const SCALE: usize = 16;
const WEB_SIZES: &[usize] = &[192, 512];
const ICO_SIZES: &[usize] = &[16, 24, 32, 48, 64, 128, 256];

#[derive(Clone)]
struct Image {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Image {
    fn new(w: usize, h: usize, rgba: [u8; 4]) -> Self {
        let mut px = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h {
            px.extend_from_slice(&rgba);
        }
        Image { w, h, px }
    }

    fn get(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.w + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    fn set(&mut self, x: usize, y: usize, c: [u8; 4]) {
        let i = (y * self.w + x) * 4;
        self.px[i..i + 4].copy_from_slice(&c);
    }
}

fn root() -> PathBuf {
    env::var_os("TORCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn find_tag_end(s: &str, start: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = start;
    let mut quote = 0u8;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn attr(tag: &str, key: &str) -> Option<String> {
    let b = tag.as_bytes();
    let k = key.as_bytes();
    let mut i = 0;
    while i + k.len() <= b.len() {
        let ok = &b[i..i + k.len()] == k
            && (i == 0 || b[i - 1].is_ascii_whitespace())
            && i + k.len() < b.len()
            && (b[i + k.len()] == b'=' || b[i + k.len()].is_ascii_whitespace());
        if ok {
            let mut j = i + k.len();
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= b.len() || b[j] != b'=' {
                i += 1;
                continue;
            }
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= b.len() || (b[j] != b'"' && b[j] != b'\'') {
                return None;
            }
            let q = b[j];
            j += 1;
            let start = j;
            while j < b.len() && b[j] != q {
                j += 1;
            }
            if j <= b.len() {
                return Some(tag[start..j].to_string());
            }
            return None;
        }
        i += 1;
    }
    None
}

fn skip_other_markup(s: &str, mut i: usize) -> Option<usize> {
    if s[i..].starts_with("<!--") {
        i += 4;
        return s[i..].find("-->").map(|p| i + p + 3);
    }
    if s[i..].starts_with("<![CDATA[") {
        i += 9;
        return s[i..].find("]]>").map(|p| i + p + 3);
    }
    if s[i..].starts_with("<?") {
        i += 2;
        return s[i..].find("?>").map(|p| i + p + 2);
    }
    if s[i..].starts_with("</") {
        return s[i..].find('>').map(|p| i + p + 1);
    }
    Some(i)
}

fn background(path: &Path) -> Result<[u8; 4], String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let mut i = 0usize;
    while let Some(rel) = text[i..].find("<color") {
        let start = i + rel;
        let end = find_tag_end(&text, start + 1).ok_or("unterminated <color> tag")?;
        let tag = &text[start..=end];
        if attr(tag, "name").as_deref() == Some("ic_launcher_background") {
            if tag.trim_end().ends_with("/>") {
                return Err("ic_launcher_background not found in colors.xml".to_string());
            }
            let close = text[end + 1..]
                .find("</color>")
                .ok_or("unterminated <color> element")?;
            let raw = text[end + 1..end + 1 + close].trim();
            return parse_color(raw)
                .ok_or_else(|| format!("unsupported color {raw:?}"));
        }
        i = end + 1;
    }
    Err("ic_launcher_background not found in colors.xml".to_string())
}

fn parse_color(s: &str) -> Option<[u8; 4]> {
    let h = s.trim().strip_prefix('#')?;
    if !h.is_ascii() {
        return None;
    }
    let nib = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    let b = h.as_bytes();
    let mut vals = Vec::new();
    match b.len() {
        3 | 4 => {
            for &c in b {
                let v = nib(c)?;
                vals.push(v * 17);
            }
        }
        6 | 8 => {
            for pair in b.chunks(2) {
                vals.push(nib(pair[0])? * 16 + nib(pair[1])?);
            }
        }
        _ => return None,
    }
    let a = if vals.len() == 4 { vals[3] } else { 255 };
    Some([vals[0], vals[1], vals[2], a])
}

fn parse_path_data(data: &str) -> Result<(i64, i64, i64, i64), String> {
    let err = || format!("unsupported pathData '{data}'");
    let b = data.as_bytes();
    if b.first() != Some(&b'M') {
        return Err(err());
    }
    let mut i = 1usize;
    let read_num = |i: &mut usize| -> Option<i64> {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i == start {
            None
        } else {
            data[start..*i].parse::<i64>().ok()
        }
    };
    let x = read_num(&mut i).ok_or_else(err)?;
    if b.get(i) != Some(&b',') {
        return Err(err());
    }
    i += 1;
    let y = read_num(&mut i).ok_or_else(err)?;
    if b.get(i) != Some(&b'h') {
        return Err(err());
    }
    i += 1;
    let w = read_num(&mut i).ok_or_else(err)?;
    if b.get(i) != Some(&b'v') {
        return Err(err());
    }
    i += 1;
    let h = read_num(&mut i).ok_or_else(err)?;
    if b.get(i) != Some(&b'h') {
        return Err(err());
    }
    i += 1;
    if b.get(i) != Some(&b'-') {
        return Err(err());
    }
    i += 1;
    let _neg_w = read_num(&mut i).ok_or_else(err)?;
    if b.get(i) != Some(&b'z') || i + 1 != b.len() {
        return Err(err());
    }
    Ok((x, y, w, h))
}

fn rects(path: &Path) -> Result<Vec<([u8; 4], i64, i64, i64, i64)>, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(rel) = text[i..].find('<') {
        let start = i + rel;
        if let Some(next) = skip_other_markup(&text, start) {
            if next != start {
                i = next;
                continue;
            }
        }
        if text[start..].starts_with("<path") {
            let after = start + 5;
            if after < text.len()
                && (text.as_bytes()[after].is_ascii_whitespace()
                    || text.as_bytes()[after] == b'/'
                    || text.as_bytes()[after] == b'>')
            {
                let end = find_tag_end(&text, start + 1).ok_or("unterminated <path> tag")?;
                let tag = &text[start..=end];
                let data = attr(tag, "android:pathData").unwrap_or_default();
                let (x, y, w, h) = parse_path_data(&data)?;
                let fill_raw = attr(tag, "android:fillColor");
                let fill = match fill_raw {
                    Some(raw) => parse_color(&raw)
                        .ok_or_else(|| format!("unsupported color {raw:?}"))?,
                    None => [0, 0, 0, 0],
                };
                out.push((fill, x, y, w, h));
                i = end + 1;
                continue;
            }
        }
        i = start + 1;
    }
    Ok(out)
}

fn render_full(bg: [u8; 4], rects: &[([u8; 4], i64, i64, i64, i64)]) -> Image {
    let mut full = Image::new(VIEWPORT, VIEWPORT, bg);
    for &(fill, x, y, w, h) in rects {
        for yy in y..(y + h) {
            if yy < 0 || yy >= VIEWPORT as i64 {
                continue;
            }
            for xx in x..(x + w) {
                if xx < 0 || xx >= VIEWPORT as i64 {
                    continue;
                }
                full.set(xx as usize, yy as usize, fill);
            }
        }
    }
    full
}

fn crop(img: &Image, x: usize, y: usize, w: usize, h: usize) -> Image {
    let mut out = Image::new(w, h, [0, 0, 0, 0]);
    for yy in 0..h {
        for xx in 0..w {
            out.set(xx, yy, img.get(x + xx, y + yy));
        }
    }
    out
}

fn resize_nearest(src: &Image, dw: usize, dh: usize) -> Image {
    let mut out = Image::new(dw, dh, [0, 0, 0, 0]);
    for y in 0..dh {
        let sy = (((y as f64 + 0.5) * src.h as f64 / dh as f64).floor() as usize)
            .min(src.h.saturating_sub(1));
        for x in 0..dw {
            let sx = (((x as f64 + 0.5) * src.w as f64 / dw as f64).floor() as usize)
                .min(src.w.saturating_sub(1));
            out.set(x, y, src.get(sx, sy));
        }
    }
    out
}

fn resize_scale_nearest(src: &Image, factor: usize) -> Image {
    let dw = src.w * factor;
    let dh = src.h * factor;
    let mut out = Image::new(dw, dh, [0, 0, 0, 0]);
    for y in 0..dh {
        let sy = y / factor;
        for x in 0..dw {
            let sx = x / factor;
            out.set(x, y, src.get(sx, sy));
        }
    }
    out
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let p = std::f64::consts::PI * x;
        p.sin() / p
    }
}

fn lanczos3(x: f64) -> f64 {
    let x = x.abs();
    if x < 3.0 {
        sinc(x) * sinc(x / 3.0)
    } else {
        0.0
    }
}

struct AxisWeights {
    xmin: Vec<usize>,
    weights: Vec<Vec<f64>>,
}

fn precompute(src_len: usize, dst_len: usize) -> AxisWeights {
    let scale = src_len as f64 / dst_len as f64;
    let filterscale = scale.max(1.0);
    let support = 3.0 * filterscale;
    let ss = 1.0 / filterscale;
    let mut xmin = Vec::with_capacity(dst_len);
    let mut weights = Vec::with_capacity(dst_len);
    for xx in 0..dst_len {
        let center = (xx as f64 + 0.5) * scale;
        let mut lo = (center - support + 0.5) as i64;
        if lo < 0 {
            lo = 0;
        }
        let mut hi = (center + support + 0.5) as i64;
        if hi > src_len as i64 {
            hi = src_len as i64;
        }
        if hi < lo {
            hi = lo;
        }
        let mut w = Vec::with_capacity((hi - lo) as usize);
        let mut sum = 0.0;
        for sx in lo..hi {
            let v = lanczos3((sx as f64 - center + 0.5) * ss);
            w.push(v);
            sum += v;
        }
        if sum != 0.0 {
            for v in &mut w {
                *v /= sum;
            }
        }
        xmin.push(lo as usize);
        weights.push(w);
    }
    AxisWeights { xmin, weights }
}

fn clip8(v: f64) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        (v + 0.5) as u8
    }
}

fn resize_lanczos(src: &Image, dw: usize, dh: usize) -> Image {
    let hx = precompute(src.w, dw);
    let mut tmp = Image::new(dw, src.h, [0, 0, 0, 0]);
    for x in 0..dw {
        let lo = hx.xmin[x];
        let w = &hx.weights[x];
        for y in 0..src.h {
            let mut acc = [0.0f64; 4];
            for (k, &wv) in w.iter().enumerate() {
                let p = src.get(lo + k, y);
                for c in 0..4 {
                    acc[c] += p[c] as f64 * wv;
                }
            }
            tmp.set(x, y, [clip8(acc[0]), clip8(acc[1]), clip8(acc[2]), clip8(acc[3])]);
        }
    }
    let hy = precompute(src.h, dh);
    let mut out = Image::new(dw, dh, [0, 0, 0, 0]);
    for y in 0..dh {
        let lo = hy.xmin[y];
        let w = &hy.weights[y];
        for x in 0..dw {
            let mut acc = [0.0f64; 4];
            for (k, &wv) in w.iter().enumerate() {
                let p = tmp.get(x, lo + k);
                for c in 0..4 {
                    acc[c] += p[c] as f64 * wv;
                }
            }
            out.set(x, y, [clip8(acc[0]), clip8(acc[1]), clip8(acc[2]), clip8(acc[3])]);
        }
    }
    out
}

// --- PNG encoder (RGBA 8-bit, fixed-Huffman DEFLATE with hash-chain LZ77) ---

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    nbits: u8,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter { out: Vec::new(), acc: 0, nbits: 0 }
    }
    fn bit(&mut self, b: u8) {
        if b != 0 {
            self.acc |= 1 << self.nbits;
        }
        self.nbits += 1;
        if self.nbits == 8 {
            self.out.push(self.acc as u8);
            self.acc = 0;
            self.nbits = 0;
        }
    }
    fn bits_lsb(&mut self, val: u32, n: u8) {
        for i in 0..n {
            self.bit(((val >> i) & 1) as u8);
        }
    }
    fn huff(&mut self, code: u32, n: u8) {
        for i in (0..n).rev() {
            self.bit(((code >> i) & 1) as u8);
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.nbits != 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

fn fixed_litlen(sym: u32) -> (u32, u8) {
    if sym <= 143 {
        (0x30 + sym, 8)
    } else if sym <= 255 {
        (0x190 + (sym - 144), 9)
    } else if sym <= 279 {
        (sym - 256, 7)
    } else {
        (0xC0 + (sym - 280), 8)
    }
}

fn emit_literal(bw: &mut BitWriter, byte: u8) {
    let (code, n) = fixed_litlen(byte as u32);
    bw.huff(code, n);
}

const LEN_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99,
    115, 131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5,
    0,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025,
    1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12,
    12, 13, 13,
];

fn emit_match(bw: &mut BitWriter, len: usize, dist: usize) {
    let mut li = 28usize;
    while li > 0 && LEN_BASE[li] > len {
        li -= 1;
    }
    let (code, n) = fixed_litlen(257 + li as u32);
    bw.huff(code, n);
    bw.bits_lsb((len - LEN_BASE[li]) as u32, LEN_EXTRA[li]);
    let mut di = 29usize;
    while di > 0 && DIST_BASE[di] > dist {
        di -= 1;
    }
    bw.huff(di as u32, 5);
    bw.bits_lsb((dist - DIST_BASE[di]) as u32, DIST_EXTRA[di]);
}

fn hash3(data: &[u8], i: usize) -> usize {
    ((((data[i] as usize) * 251 + data[i + 1] as usize) * 251 + data[i + 2] as usize)
        & 0xffff) as usize
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.bits_lsb(1, 1);
    bw.bits_lsb(1, 2);
    let n = data.len();
    let mut head = vec![-1i32; 65536];
    let mut prev = vec![-1i32; n];
    let mut i = 0usize;
    while i < n {
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        if i + 3 <= n {
            let h = hash3(data, i);
            let mut cand = head[h];
            let mut tries = 0usize;
            let max_len = (n - i).min(258);
            while cand >= 0 && i - cand as usize <= 32768 && tries < 64 {
                let c = cand as usize;
                if data[c] == data[i] && data[c + 1] == data[i + 1] && data[c + 2] == data[i + 2] {
                    let mut l = 3usize;
                    while l < max_len && data[c + l] == data[i + l] {
                        l += 1;
                    }
                    if l > best_len {
                        best_len = l;
                        best_dist = i - c;
                        if l == max_len {
                            break;
                        }
                    }
                }
                cand = prev[c];
                tries += 1;
            }
            prev[i] = head[h];
            head[h] = i as i32;
        }
        if best_len >= 3 {
            emit_match(&mut bw, best_len, best_dist);
            for j in 1..best_len {
                let p = i + j;
                if p + 3 <= n {
                    let h = hash3(data, p);
                    prev[p] = head[h];
                    head[h] = p as i32;
                }
            }
            i += best_len;
        } else {
            emit_literal(&mut bw, data[i]);
            i += 1;
        }
    }
    let (eob_code, eob_n) = fixed_litlen(256);
    bw.huff(eob_code, eob_n);
    let deflated = bw.finish();
    let mut out = Vec::with_capacity(2 + deflated.len() + 4);
    out.push(0x78);
    out.push(0x9c);
    out.extend_from_slice(&deflated);
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn encode_png(img: &Image) -> Vec<u8> {
    let mut raw = Vec::with_capacity(img.h * (1 + img.w * 4));
    for y in 0..img.h {
        raw.push(0u8);
        let start = y * img.w * 4;
        raw.extend_from_slice(&img.px[start..start + img.w * 4]);
    }
    let z = deflate(&raw);
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(img.w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(img.h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(&mut out, b"IDAT", &z);
    png_chunk(&mut out, b"IEND", &[]);
    out
}

fn encode_ico(images: &[Vec<u8>], sizes: &[usize]) -> Vec<u8> {
    let count = sizes.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset = 6 + 16 * sizes.len();
    for (blob, &size) in images.iter().zip(sizes) {
        let dim = if size >= 256 { 0u8 } else { size as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += blob.len();
    }
    for blob in images {
        out.extend_from_slice(blob);
    }
    out
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| format!("failed to write {}: {e}", path.display()))
}

fn run() -> Result<(), String> {
    let root = root();
    let res = root.join("android").join("res");
    let out_dir = root.join("windows");
    let web_dir = root.join("web").join("chromebook");

    let bg = background(&res.join("values").join("colors.xml"))?;
    let rs = rects(&res.join("drawable").join("ic_launcher_foreground.xml"))?;
    let full = render_full(bg, &rs);
    let safe = crop(&full, SAFE_MIN, SAFE_MIN, SAFE_SIZE, SAFE_SIZE);
    let big = resize_scale_nearest(&safe, SCALE);

    fs::create_dir_all(&out_dir)
        .map_err(|e| format!("failed to create {}: {e}", out_dir.display()))?;
    let png256 = resize_lanczos(&big, 256, 256);
    write_file(&out_dir.join("icon.png"), &encode_png(&png256))?;
    let mut ico_blobs = Vec::new();
    for &size in ICO_SIZES {
        let small = resize_lanczos(&big, size, size);
        ico_blobs.push(encode_png(&small));
    }
    write_file(&out_dir.join("icon.ico"), &encode_ico(&ico_blobs, ICO_SIZES))?;
    println!(
        "wrote {} and {}",
        out_dir.join("icon.png").display(),
        out_dir.join("icon.ico").display()
    );

    fs::create_dir_all(&web_dir)
        .map_err(|e| format!("failed to create {}: {e}", web_dir.display()))?;
    for &size in WEB_SIZES {
        let web_icon = resize_lanczos(&big, size, size);
        write_file(
            &web_dir.join(format!("icon-{size}.png")),
            &encode_png(&web_icon),
        )?;
    }
    let maskable = resize_nearest(&full, 512, 512);
    write_file(
        &web_dir.join("icon-maskable-512.png"),
        &encode_png(&maskable),
    )?;
    println!("wrote the web icons into {}", web_dir.display());
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        let _ = writeln!(std::io::stderr(), "{e}");
        std::process::exit(1);
    }
}
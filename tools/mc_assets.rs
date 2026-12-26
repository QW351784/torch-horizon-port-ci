//! Rust port of `tools/mc_assets.py`.
//! Downloads Minecraft asset objects (manifest -> version -> asset index) and
//! verifies their SHA-1 hashes. HTTPS transport uses the system `curl` binary.

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

const VERSION_MANIFEST: &str = "https://launchermeta.mojang.com/mc/game/version_manifest.json";
const ASSET_BASE: &str = "https://resources.download.minecraft.net";

// --- Generic ordered JSON parser / Python-compatible pretty serializer ---

#[derive(Clone, Debug)]
enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }
    fn as_obj(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Obj(o) => Some(o),
            _ => None,
        }
    }
}

struct Jp<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
}

impl<'a> Jp<'a> {
    fn new(s: &'a str) -> Self {
        Jp { s, b: s.as_bytes(), i: 0 }
    }
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn parse(&mut self) -> Result<Json, String> {
        self.ws();
        let v = self.value()?;
        self.ws();
        if self.i != self.b.len() {
            return Err(format!("trailing data at byte {}", self.i));
        }
        Ok(v)
    }
    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        match self.b.get(self.i).copied() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') => {
                self.lit("true")?;
                Ok(Json::Bool(true))
            }
            Some(b'f') => {
                self.lit("false")?;
                Ok(Json::Bool(false))
            }
            Some(b'n') => {
                self.lit("null")?;
                Ok(Json::Null)
            }
            Some(c) if c == b'-' || c.is_ascii_digit() => self.number(),
            Some(c) => Err(format!("unexpected byte '{}' at {}", c as char, self.i)),
            None => Err("unexpected end of JSON".into()),
        }
    }
    fn lit(&mut self, lit: &str) -> Result<(), String> {
        if self.s[self.i..].starts_with(lit) {
            self.i += lit.len();
            Ok(())
        } else {
            Err(format!("invalid literal at byte {}", self.i))
        }
    }
    fn hex4(&mut self) -> Result<u32, String> {
        if self.i + 4 > self.b.len() {
            return Err("truncated \\u escape".into());
        }
        let mut v = 0u32;
        for _ in 0..4 {
            let c = self.b[self.i];
            self.i += 1;
            let d = match c {
                b'0'..=b'9' => (c - b'0') as u32,
                b'a'..=b'f' => (c - b'a' + 10) as u32,
                b'A'..=b'F' => (c - b'A' + 10) as u32,
                _ => return Err("invalid \\u escape".into()),
            };
            v = v * 16 + d;
        }
        Ok(v)
    }
    fn string(&mut self) -> Result<String, String> {
        if self.b.get(self.i) != Some(&b'"') {
            return Err("expected string".into());
        }
        self.i += 1;
        let mut out = String::new();
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if c == b'"' {
                self.i += 1;
                return Ok(out);
            }
            if c == b'\\' {
                self.i += 1;
                let e = *self.b.get(self.i).ok_or("truncated escape")?;
                self.i += 1;
                match e {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let u = self.hex4()?;
                        if (0xD800..=0xDBFF).contains(&u)
                            && self.b.get(self.i) == Some(&b'\\')
                            && self.b.get(self.i + 1) == Some(&b'u')
                        {
                            self.i += 2;
                            let lo = self.hex4()?;
                            if (0xDC00..=0xDFFF).contains(&lo) {
                                let cp = 0x10000 + ((u - 0xD800) << 10) + (lo - 0xDC00);
                                out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                            } else {
                                out.push('\u{fffd}');
                                out.push(char::from_u32(lo).unwrap_or('\u{fffd}'));
                            }
                        } else {
                            out.push(char::from_u32(u).unwrap_or('\u{fffd}'));
                        }
                    }
                    _ => return Err("invalid escape".into()),
                }
            } else {
                let ch = self.s[self.i..].chars().next().ok_or("invalid utf-8")?;
                out.push(ch);
                self.i += ch.len_utf8();
            }
        }
        Err("unterminated string".into())
    }
    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.b.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
            self.i += 1;
        }
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        if matches!(self.b.get(self.i), Some(b'e') | Some(b'E')) {
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+') | Some(b'-')) {
                self.i += 1;
            }
            while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        if self.i == start {
            return Err(format!("invalid number at byte {}", self.i));
        }
        Ok(Json::Num(self.s[start..self.i].to_string()))
    }
    fn object(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut entries: Vec<(String, Json)> = Vec::new();
        self.ws();
        if self.b.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(Json::Obj(entries));
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            if self.b.get(self.i) != Some(&b':') {
                return Err("expected ':'".into());
            }
            self.i += 1;
            let val = self.value()?;
            if let Some(e) = entries.iter_mut().find(|(k, _)| *k == key) {
                e.1 = val;
            } else {
                entries.push((key, val));
            }
            self.ws();
            match self.b.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(entries));
                }
                _ => return Err("expected ',' or '}'".into()),
            }
        }
    }
    fn array(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.ws();
        if self.b.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            let val = self.value()?;
            items.push(val);
            self.ws();
            match self.b.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err("expected ',' or ']'".into()),
            }
        }
    }
}

fn json_parse(s: &str) -> Result<Json, String> {
    Jp::new(s).parse()
}

fn json_escape(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x7f => out.push(c),
            c => {
                let cp = c as u32;
                if cp <= 0xffff {
                    out.push_str(&format!("\\u{:04x}", cp));
                } else {
                    let v = cp - 0x10000;
                    let hi = 0xd800 + (v >> 10);
                    let lo = 0xdc00 + (v & 0x3ff);
                    out.push_str(&format!("\\u{:04x}\\u{:04x}", hi, lo));
                }
            }
        }
    }
    out.push('"');
}

fn indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push(' ');
    }
}

fn json_dump(v: &Json, level: usize, out: &mut String) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => out.push_str(n),
        Json::Str(s) => json_escape(s, out),
        Json::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (idx, item) in items.iter().enumerate() {
                indent(out, level + 2);
                json_dump(item, level + 2, out);
                if idx + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(out, level);
            out.push(']');
        }
        Json::Obj(entries) => {
            if entries.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (idx, (k, val)) in entries.iter().enumerate() {
                indent(out, level + 2);
                json_escape(k, out);
                out.push_str(": ");
                json_dump(val, level + 2, out);
                if idx + 1 < entries.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(out, level);
            out.push('}');
        }
    }
}

fn json_pretty(v: &Json) -> String {
    let mut out = String::new();
    json_dump(v, 0, &mut out);
    out
}

// --- SHA-1 ---

fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = if i < 20 {
                ((b & c) | ((!b) & d), 0x5a827999u32)
            } else if i < 40 {
                (b ^ c ^ d, 0x6ed9eba1)
            } else if i < 60 {
                ((b & c) | (b & d) | (c & d), 0x8f1bbcdc)
            } else {
                (b ^ c ^ d, 0xca62c1d6)
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut s = String::new();
    for x in h {
        s.push_str(&format!("{:08x}", x));
    }
    s
}

// --- Network via curl ---

fn curl_get(url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location", url])
        .output()
        .map_err(|e| format!("failed to run curl for {url}: {e}"))?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if msg.is_empty() {
            format!("curl failed for {url}: {}", out.status)
        } else {
            msg
        });
    }
    Ok(out.stdout)
}

fn fetch_json(url: &str) -> Result<Json, String> {
    let bytes = curl_get(url)?;
    let text = String::from_utf8(bytes).map_err(|e| format!("response is not UTF-8: {e}"))?;
    json_parse(&text)
}

fn download_file(url: &str, dest: &Path, expected: &str) -> Result<bool, String> {
    if dest.exists() {
        let data = fs::read(dest)
            .map_err(|e| format!("failed to read {}: {e}", dest.display()))?;
        if sha1_hex(&data) == expected {
            return Ok(true);
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let data = curl_get(url)?;
    let actual = sha1_hex(&data);
    if actual != expected {
        return Err(format!(
            "Hash mismatch for {}: expected {}, got {}",
            dest.display(),
            expected,
            actual
        ));
    }
    fs::write(dest, &data)
        .map_err(|e| format!("failed to write {}: {e}", dest.display()))?;
    Ok(false)
}

fn run() -> Result<i32, String> {
    let argv: Vec<String> = env::args().skip(1).collect();
    if argv.is_empty() {
        println!("Usage: python mc_assets.py <version_id> [output_dir] [workers]");
        println!("Example: python mc_assets.py 26.2");
        return Ok(1);
    }
    let version = argv[0].clone();
    let output = PathBuf::from(argv.get(1).cloned().unwrap_or_else(|| "minecraft_assets".into()));
    let workers: usize = if let Some(w) = argv.get(2) {
        w.parse::<usize>()
            .map_err(|_| format!("invalid workers value: {w}"))?
    } else {
        16
    };
    if workers == 0 {
        return Err("workers must be greater than 0".into());
    }

    println!("Fetching version manifest...");
    let manifest = fetch_json(VERSION_MANIFEST)?;
    let versions = manifest
        .get("versions")
        .and_then(|v| v.as_arr())
        .ok_or("manifest has no versions array")?;
    let mut version_entry: Option<&Json> = None;
    for v in versions {
        if v.get("id").and_then(|x| x.as_str()) == Some(version.as_str()) {
            version_entry = Some(v);
            break;
        }
    }
    let Some(version_entry) = version_entry else {
        let available: Vec<String> = versions
            .iter()
            .take(20)
            .filter_map(|v| v.get("id").and_then(|x| x.as_str()).map(|s| s.to_string()))
            .collect();
        let repr = format!(
            "[{}]",
            available
                .iter()
                .map(|s| format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")))
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!("Version '{version}' not found. Recent versions: {repr}");
        return Ok(1);
    };

    println!("Fetching version JSON for {version}...");
    let version_url = version_entry
        .get("url")
        .and_then(|x| x.as_str())
        .ok_or("version entry has no url")?;
    let version_json = fetch_json(version_url)?;
    let asset_index_info = version_json
        .get("assetIndex")
        .ok_or("version JSON has no assetIndex")?;
    let index_id = asset_index_info
        .get("id")
        .and_then(|x| x.as_str())
        .ok_or("assetIndex has no id")?;
    let index_url = asset_index_info
        .get("url")
        .and_then(|x| x.as_str())
        .ok_or("assetIndex has no url")?;
    println!("Fetching asset index '{index_id}'...");
    let asset_index = fetch_json(index_url)?;
    let objects = asset_index
        .get("objects")
        .and_then(|x| x.as_obj())
        .ok_or("asset index has no objects")?;
    println!(
        "Found {} assets. Downloading to '{}'...",
        objects.len(),
        output.display()
    );

    struct Task {
        url: String,
        dest: PathBuf,
        hash: String,
        name: String,
    }
    let mut tasks: Vec<Task> = Vec::new();
    for (name, info) in objects {
        let hash = info
            .get("hash")
            .and_then(|x| x.as_str())
            .ok_or_else(|| format!("asset {name} has no hash"))?
            .to_string();
        let prefix = &hash[..hash.len().min(2)];
        let url = format!("{ASSET_BASE}/{prefix}/{hash}");
        let dest = output.join("objects").join(prefix).join(&hash);
        tasks.push(Task { url, dest, hash, name: name.clone() });
    }

    let total = tasks.len();
    let mut queue_vec: Vec<(usize, Task)> = tasks.into_iter().enumerate().collect();
    queue_vec.reverse();
    let queue: Arc<Mutex<Vec<(usize, Task)>>> = Arc::new(Mutex::new(queue_vec));
    let results: Arc<Mutex<Vec<(usize, String, Result<bool, String>)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let nworkers = workers.min(total.max(1));
    let mut handles = Vec::new();
    for _ in 0..nworkers {
        let queue = Arc::clone(&queue);
        let results = Arc::clone(&results);
        handles.push(thread::spawn(move || loop {
            let item = {
                let mut guard = match queue.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                guard.pop()
            };
            let Some((idx, task)) = item else { break };
            let res = download_file(&task.url, &task.dest, &task.hash);
            if let Ok(mut g) = results.lock() {
                g.push((idx, task.name, res));
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }

    let mut done = results.lock().map_err(|_| "result lock poisoned")?.clone();
    done.sort_by_key(|(idx, _, _)| *idx);
    let mut cached = 0usize;
    let mut downloaded = 0usize;
    let mut errors: Vec<(String, String)> = Vec::new();
    for (i, (_idx, name, res)) in done.into_iter().enumerate() {
        match res {
            Ok(true) => cached += 1,
            Ok(false) => downloaded += 1,
            Err(e) => errors.push((name, e)),
        }
        let count = i + 1;
        if count % 500 == 0 || count == total {
            println!(
                "  {count}/{total} — {downloaded} downloaded, {cached} cached, {} errors",
                errors.len()
            );
        }
    }
    if total == 0 {
        // Python's loop does not print a progress line when tasks is empty.
    }

    let index_dest = output.join("indexes").join(format!("{index_id}.json"));
    if let Some(parent) = index_dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    fs::write(&index_dest, json_pretty(&asset_index).as_bytes())
        .map_err(|e| format!("failed to write {}: {e}", index_dest.display()))?;

    println!("\nDone. {downloaded} downloaded, {cached} already cached.");
    if !errors.is_empty() {
        println!("{} errors:", errors.len());
        for (name, err) in errors.iter().take(10) {
            println!("  {name}: {err}");
        }
    }
    Ok(0)
}

fn main() {
    match run() {
        Ok(code) => {
            let _ = std::io::stdout().flush();
            if code != 0 {
                std::process::exit(code);
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
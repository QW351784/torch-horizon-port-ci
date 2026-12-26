//! Rust port of `tools/gen_items.py`.
//! Generates Rust item metadata and creative-tab tables from vanilla Minecraft
//! assets and Java sources.

use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const COLOR_ORDER: &[&str] = &[
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray",
    "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
];
const COPPER_STATES: &[&str] = &["", "exposed_", "weathered_", "oxidized_"];
const RARITIES: &[&str] = &["common", "uncommon", "rare", "epic"];
const SPECIAL_TABS: &[&str] = &["hotbar", "search", "inventory", "op_blocks"];
const WEATHER_PREFIX: &[(&str, &str)] = &[
    ("unaffected", ""),
    ("exposed", "exposed_"),
    ("weathered", "weathered_"),
    ("oxidized", "oxidized_"),
    ("waxed", "waxed_"),
    ("waxedExposed", "waxed_exposed_"),
    ("waxedWeathered", "waxed_weathered_"),
    ("waxedOxidized", "waxed_oxidized_"),
];
const HELPER_BASE_ITEM: &[(&str, &str)] = &[
    ("generateFireworksAllDurations", "firework_rocket"),
    ("generateSuspiciousStews", "suspicious_stew"),
    ("generateOminousBottles", "ominous_bottle"),
    ("generateEnchantmentBookTypesOnlyMaxLevel", "enchanted_book"),
    ("generateEnchantmentBookTypesAllLevels", "enchanted_book"),
    ("generatePresetPaintings", "painting"),
];
const HELPER_ITEM_ARG: &[&str] = &["generatePotionEffectTypes", "generateInstrumentTypes"];

// --- Minimal JSON parser (objects/strings plus skipped values) ---

#[derive(Clone, Debug)]
enum JVal {
    Str(String),
    Obj(Vec<(String, JVal)>),
    Other,
}

fn j_skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && matches!(b[*i], b' ' | b'\t' | b'\n' | b'\r') {
        *i += 1;
    }
}

fn j_hex4(b: &[u8], i: &mut usize) -> Result<u32, String> {
    if *i + 4 > b.len() {
        return Err("truncated \\u escape".into());
    }
    let mut v = 0u32;
    for k in 0..4 {
        let d = match b[*i + k] {
            b'0'..=b'9' => (b[*i + k] - b'0') as u32,
            b'a'..=b'f' => (b[*i + k] - b'a' + 10) as u32,
            b'A'..=b'F' => (b[*i + k] - b'A' + 10) as u32,
            _ => return Err("invalid \\u escape".into()),
        };
        v = v * 16 + d;
    }
    *i += 4;
    Ok(v)
}

fn j_string(s: &str, i: &mut usize) -> Result<String, String> {
    let b = s.as_bytes();
    if b.get(*i) != Some(&b'"') {
        return Err(format!("expected string at byte {i}"));
    }
    *i += 1;
    let mut out = String::new();
    while *i < b.len() {
        let c = b[*i];
        if c == b'"' {
            *i += 1;
            return Ok(out);
        }
        if c == b'\\' {
            *i += 1;
            let e = *b.get(*i).ok_or("truncated escape")?;
            *i += 1;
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
                    let u = j_hex4(b, i)?;
                    if (0xD800..=0xDBFF).contains(&u) {
                        if b.get(*i) == Some(&b'\\') && b.get(*i + 1) == Some(&b'u') {
                            *i += 2;
                            let lo = j_hex4(b, i)?;
                            if (0xDC00..=0xDFFF).contains(&lo) {
                                let cp = 0x10000 + ((u - 0xD800) << 10) + (lo - 0xDC00);
                                out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                            } else {
                                out.push('\u{fffd}');
                                out.push(char::from_u32(lo).unwrap_or('\u{fffd}'));
                            }
                        } else {
                            out.push('\u{fffd}');
                        }
                    } else {
                        out.push(char::from_u32(u).unwrap_or('\u{fffd}'));
                    }
                }
                _ => out.push(char::from_u32(e as u32).unwrap_or('\u{fffd}')),
            }
        } else {
            let ch = s[*i..].chars().next().ok_or("invalid utf-8")?;
            out.push(ch);
            *i += ch.len_utf8();
        }
    }
    Err("unterminated string".into())
}

fn j_skip_value(s: &str, i: &mut usize) -> Result<(), String> {
    let b = s.as_bytes();
    j_skip_ws(b, i);
    match b.get(*i).copied() {
        Some(b'"') => {
            j_string(s, i)?;
            Ok(())
        }
        Some(b'{') => {
            *i += 1;
            loop {
                j_skip_ws(b, i);
                if b.get(*i) == Some(&b'}') {
                    *i += 1;
                    return Ok(());
                }
                j_string(s, i)?;
                j_skip_ws(b, i);
                if b.get(*i) != Some(&b':') {
                    return Err("expected ':'".into());
                }
                *i += 1;
                j_skip_value(s, i)?;
                j_skip_ws(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b'}') => {
                        *i += 1;
                        return Ok(());
                    }
                    _ => return Err("expected ',' or '}'".into()),
                }
            }
        }
        Some(b'[') => {
            *i += 1;
            loop {
                j_skip_ws(b, i);
                if b.get(*i) == Some(&b']') {
                    *i += 1;
                    return Ok(());
                }
                j_skip_value(s, i)?;
                j_skip_ws(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b']') => {
                        *i += 1;
                        return Ok(());
                    }
                    _ => return Err("expected ',' or ']'".into()),
                }
            }
        }
        Some(_) => {
            while *i < b.len()
                && !matches!(b[*i], b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
            {
                *i += 1;
            }
            Ok(())
        }
        None => Err("unexpected end of JSON".into()),
    }
}

#[allow(unused_assignments)]
fn j_parse(s: &str) -> Result<JVal, String> {
    let mut i = 0usize;
    let b = s.as_bytes();
    j_skip_ws(b, &mut i);
    let v = match b.get(i) {
        Some(b'{') => {
            i += 1;
            let mut entries: Vec<(String, JVal)> = Vec::new();
            loop {
                j_skip_ws(b, &mut i);
                if b.get(i) == Some(&b'}') {
                    i += 1;
                    break;
                }
                let key = j_string(s, &mut i)?;
                j_skip_ws(b, &mut i);
                if b.get(i) != Some(&b':') {
                    return Err("expected ':'".into());
                }
                i += 1;
                j_skip_ws(b, &mut i);
                let val = if b.get(i) == Some(&b'"') {
                    JVal::Str(j_string(s, &mut i)?)
                } else if b.get(i) == Some(&b'{') {
                    j_parse_at(s, &mut i)?
                } else {
                    j_skip_value(s, &mut i)?;
                    JVal::Other
                };
                if let Some(existing) = entries.iter_mut().find(|(k, _)| *k == key) {
                    existing.1 = val;
                } else {
                    entries.push((key, val));
                }
                j_skip_ws(b, &mut i);
                match b.get(i) {
                    Some(b',') => i += 1,
                    Some(b'}') => {
                        i += 1;
                        break;
                    }
                    _ => return Err("expected ',' or '}'".into()),
                }
            }
            JVal::Obj(entries)
        }
        _ => return Err("top-level JSON value must be an object".into()),
    };
    Ok(v)
}

fn j_parse_at(s: &str, i: &mut usize) -> Result<JVal, String> {
    // Parse a nested object starting at *i (used only after seeing '{').
    let b = s.as_bytes();
    if b.get(*i) != Some(&b'{') {
        j_skip_value(s, i)?;
        return Ok(JVal::Other);
    }
    *i += 1;
    let mut entries: Vec<(String, JVal)> = Vec::new();
    loop {
        j_skip_ws(b, i);
        if b.get(*i) == Some(&b'}') {
            *i += 1;
            return Ok(JVal::Obj(entries));
        }
        let key = j_string(s, i)?;
        j_skip_ws(b, i);
        if b.get(*i) != Some(&b':') {
            return Err("expected ':'".into());
        }
        *i += 1;
        j_skip_ws(b, i);
        let val = if b.get(*i) == Some(&b'"') {
            JVal::Str(j_string(s, i)?)
        } else if b.get(*i) == Some(&b'{') {
            j_parse_at(s, i)?
        } else {
            j_skip_value(s, i)?;
            JVal::Other
        };
        if let Some(existing) = entries.iter_mut().find(|(k, _)| *k == key) {
            existing.1 = val;
        } else {
            entries.push((key, val));
        }
        j_skip_ws(b, i);
        match b.get(*i) {
            Some(b',') => *i += 1,
            Some(b'}') => {
                *i += 1;
                return Ok(JVal::Obj(entries));
            }
            _ => return Err("expected ',' or '}'".into()),
        }
    }
}

fn j_obj(v: &JVal) -> Option<&Vec<(String, JVal)>> {
    match v {
        JVal::Obj(o) => Some(o),
        _ => None,
    }
}

fn j_str(v: &JVal) -> Option<&str> {
    match v {
        JVal::Str(s) => Some(s),
        _ => None,
    }
}

fn json_file(path: &Path) -> Result<JVal, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    j_parse(&text).map_err(|e| format!("failed to parse {}: {e}", path.display()))
}

fn root() -> PathBuf {
    env::var_os("TORCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn read_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))
}

fn take_const(s: &str) -> Option<(&str, &str)> {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_uppercase() {
        return None;
    }
    let mut i = 1;
    while i < b.len() && (b[i].is_ascii_uppercase() || b[i].is_ascii_digit() || b[i] == b'_') {
        i += 1;
    }
    Some((&s[..i], &s[i..]))
}

fn take_word(s: &str) -> Option<(&str, &str)> {
    let b = s.as_bytes();
    if b.is_empty() || !(b[0].is_ascii_alphanumeric() || b[0] == b'_') {
        return None;
    }
    let mut i = 1;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
        i += 1;
    }
    Some((&s[..i], &s[i..]))
}

fn take_id(s: &str) -> Option<(&str, &str)> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len()
        && (b[i].is_ascii_lowercase() || b[i].is_ascii_digit() || b[i] == b'_')
    {
        i += 1;
    }
    if i == 0 {
        None
    } else {
        Some((&s[..i], &s[i..]))
    }
}

fn take_digits(s: &str) -> Option<(&str, &str)> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 {
        None
    } else {
        Some((&s[..i], &s[i..]))
    }
}

fn camel_to_snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push('_');
        } else if ch.is_numeric() && i > 0 && !chars[i - 1].is_numeric() {
            out.push('_');
        }
        for lc in ch.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

fn title_case(item_id: &str) -> String {
    item_id
        .split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn py_lower(s: &str) -> String {
    s.to_lowercase()
}

fn load_item_ids(assets: &Path) -> Result<Vec<String>, String> {
    let items_dir = assets.join("items");
    let mut ids = Vec::new();
    let rd = match fs::read_dir(&items_dir) {
        Ok(rd) => rd,
        Err(_) => return Err(format!("Error: no item JSONs under {}", items_dir.display())),
    };
    for ent in rd {
        let ent = ent.map_err(|e| format!("failed to list {}: {e}", items_dir.display()))?;
        let p = ent.path();
        if p.extension().and_then(|x| x.to_str()) == Some("json") {
            if let Some(stem) = p.file_stem().and_then(|x| x.to_str()) {
                ids.push(stem.to_string());
            }
        }
    }
    ids.sort();
    if ids.is_empty() {
        return Err(format!("Error: no item JSONs under {}", items_dir.display()));
    }
    Ok(ids)
}

fn load_block_ids(assets: &Path) -> BTreeSet<String> {
    let dir = assets.join("blockstates");
    let mut out = BTreeSet::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|x| x.to_str()) == Some("json") {
                if let Some(stem) = p.file_stem().and_then(|x| x.to_str()) {
                    out.insert(stem.to_string());
                }
            }
        }
    }
    out
}

fn load_names(assets: &Path, item_ids: &[String]) -> Result<(HashMap<String, String>, Vec<String>), String> {
    let mut lang: Vec<(String, String)> = Vec::new();
    let lang_path = assets.join("lang").join("en_us.json");
    if let JVal::Obj(entries) = json_file(&lang_path)? {
        for (k, v) in entries {
            if let JVal::Str(s) = v {
                if let Some(e) = lang.iter_mut().find(|(ek, _)| *ek == k) {
                    e.1 = s;
                } else {
                    lang.push((k, s));
                }
            }
        }
    }
    let deprecated = assets.join("lang").join("deprecated.json");
    if deprecated.exists() {
        let j = json_file(&deprecated)?;
        if let Some(entries) = j_obj(&j) {
            if let Some((_, JVal::Obj(renamed))) = entries.iter().find(|(k, _)| k == "renamed") {
                for (old, new) in renamed {
                    let new = match j_str(new) {
                        Some(s) => s.to_string(),
                        None => continue,
                    };
                    if let Some(pos) = lang.iter().position(|(k, _)| *k == *old) {
                        let val = lang.remove(pos).1;
                        if let Some(e) = lang.iter_mut().find(|(k, _)| *k == new) {
                            e.1 = val;
                        } else {
                            lang.push((new, val));
                        }
                    }
                }
            }
        }
    }
    let mut names = HashMap::new();
    let mut fallbacks = Vec::new();
    for item_id in item_ids {
        let a = lang
            .iter()
            .find(|(k, _)| *k == format!("item.minecraft.{item_id}"))
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty());
        let b = if a.is_none() {
            lang.iter()
                .find(|(k, _)| *k == format!("block.minecraft.{item_id}"))
                .map(|(_, v)| v.as_str())
                .filter(|v| !v.is_empty())
        } else {
            None
        };
        let name = match a.or(b) {
            Some(s) => s.to_string(),
            None => {
                fallbacks.push(item_id.clone());
                title_case(item_id)
            }
        };
        names.insert(item_id.clone(), name);
    }
    Ok((names, fallbacks))
}

fn load_item_kind_order(azalea: &Path) -> Result<Vec<String>, String> {
    let text = read_text(&azalea.join("azalea-registry").join("src").join("builtin.rs"))?;
    let start = text
        .find("enum ItemKind {")
        .ok_or_else(|| "enum ItemKind not found".to_string())?;
    let rel = text[start..]
        .find("\n}")
        .ok_or_else(|| "enum ItemKind not closed".to_string())?;
    let end = start + rel;
    let body = &text[start..end];
    let mut out = Vec::new();
    for line in body.lines() {
        let line = line.trim_start();
        let Some((_variant, rest)) = line.split_once("=>") else { continue };
        let _variant = _variant.trim_end();
        if !_variant.chars().all(|c| c.is_alphanumeric() || c == '_') || _variant.is_empty() {
            continue;
        }
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else { continue };
        let Some(q) = rest.find('"') else { continue };
        let id = &rest[..q];
        let tail = &rest[q + 1..];
        if tail.starts_with(',') && !id.is_empty()
            && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            out.push(id.to_string());
        }
    }
    Ok(out)
}

fn rust_match_block<'a>(text: &'a str, header: &str) -> Result<&'a str, String> {
    let start = text
        .find(header)
        .ok_or_else(|| format!("{header} not found"))?;
    let b = text.as_bytes();
    let mut depth = 0i32;
    let mut i = start + header.len() - 1;
    while i < b.len() {
        if b[i] == b'{' {
            depth += 1;
        } else if b[i] == b'}' {
            depth -= 1;
            if depth == 0 {
                return Ok(&text[start..i]);
            }
        }
        i += 1;
    }
    Ok(&text[start..])
}

fn load_stack_and_damage(
    azalea: &Path,
    order: &[String],
) -> Result<(HashMap<String, i64>, HashMap<String, i64>), String> {
    let path = azalea
        .join("azalea-inventory")
        .join("src")
        .join("default_components")
        .join("generated.rs");
    let text = read_text(&path)?;
    let marker = "static MAX_STACK_SIZE_VALUES: [i32; ";
    let Some(start) = text.find(marker) else {
        return Err(format!("Error: MAX_STACK_SIZE_VALUES not found in {}", path.display()));
    };
    let rest = &text[start + marker.len()..];
    let Some((count_s, rest2)) = take_digits(rest) else {
        return Err(format!("Error: MAX_STACK_SIZE_VALUES not found in {}", path.display()));
    };
    let _ = count_s;
    let Some(rest2) = rest2.strip_prefix("] = [") else {
        return Err(format!("Error: MAX_STACK_SIZE_VALUES not found in {}", path.display()));
    };
    let after = rest2;
    let Some(e) = after.find("];") else {
        return Err(format!("Error: MAX_STACK_SIZE_VALUES not found in {}", path.display()));
    };
    let values: Vec<i64> = after[..e]
        .split(',')
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| v.parse::<i64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| format!("invalid MAX_STACK_SIZE_VALUES in {}", path.display()))?;
    if values.len() != order.len() {
        return Err(format!(
            "Error: MAX_STACK_SIZE_VALUES has {} entries but ItemKind has {}",
            values.len(),
            order.len()
        ));
    }
    let mut max_stack = HashMap::new();
    for (k, v) in order.iter().zip(values.iter()) {
        max_stack.insert(k.clone(), *v);
    }

    let mut max_damage = HashMap::new();
    let block = rust_match_block(&text, "impl DefaultableComponent for MaxDamage {")?;
    for part in block.split("ItemKind::").skip(1) {
        let Some((variant, rest)) = take_word(part) else { continue };
        let Some(rest) = rest.strip_prefix(" => ") else { continue };
        let Some((num, _tail)) = take_digits(rest) else { continue };
        // Match requires trailing comma after digits.
        let tail = &rest[num.len()..];
        if !tail.starts_with(',') {
            continue;
        }
        if let Ok(v) = num.parse::<i64>() {
            max_damage.insert(camel_to_snake(variant), v);
        }
    }
    Ok((max_stack, max_damage))
}

fn load_azalea_rarity(azalea: &Path) -> Result<HashMap<String, String>, String> {
    let path = azalea
        .join("azalea-inventory")
        .join("src")
        .join("default_components")
        .join("generated.rs");
    let text = read_text(&path)?;
    let block = rust_match_block(&text, "impl DefaultableComponent for Rarity {")?;
    let mut out = HashMap::new();
    for part in block.split("ItemKind::").skip(1) {
        let Some((variant, rest)) = take_word(part) else { continue };
        let Some(rest) = rest.strip_prefix(" => Rarity::") else { continue };
        let Some((rarity, tail)) = take_word(rest) else { continue };
        if !tail.starts_with(',') {
            continue;
        }
        out.insert(camel_to_snake(variant), py_lower(rarity));
    }
    Ok(out)
}

fn load_constant_ids(source: &Path) -> Result<(HashMap<String, String>, HashMap<String, String>), String> {
    let blocks_src = read_text(&source.join("world").join("level").join("block").join("Blocks.java"))?;
    let mut blocks: HashMap<String, String> = HashMap::new();
    for line in blocks_src.lines() {
        let b = line.as_bytes();
        if b.len() <= 6 || &b[..6] != b"      " {
            continue;
        }
        let rest = &line[6..];
        let Some((const_, rest)) = take_const(rest) else { continue };
        let Some(rest) = rest.strip_prefix(" = register") else { continue };
        let mut k = 0;
        let rb = rest.as_bytes();
        while k < rb.len() && (rb[k].is_ascii_alphanumeric() || rb[k] == b'_') {
            k += 1;
        }
        let rest = &rest[k..];
        let Some(rest) = rest.strip_prefix("(\"") else { continue };
        let Some((id, _tail)) = take_id(rest) else { continue };
        blocks.insert(const_.to_string(), id.to_string());
    }

    let items_src = read_text(&source.join("world").join("item").join("Items.java"))?;
    let mut items: HashMap<String, String> = HashMap::new();
    for line in items_src.lines() {
        let b = line.as_bytes();
        if b.len() <= 6 || &b[..6] != b"      " {
            continue;
        }
        let rest = &line[6..];
        let Some((const_, rest)) = take_const(rest) else { continue };
        let Some(rest) = rest.strip_prefix(" = registerItem(\"") else { continue };
        let Some((id, _tail)) = take_id(rest) else { continue };
        items.insert(const_.to_string(), id.to_string());
    }
    for line in items_src.lines() {
        let b = line.as_bytes();
        if b.len() <= 6 || &b[..6] != b"      " {
            continue;
        }
        let rest = &line[6..];
        let Some((const_, rest)) = take_const(rest) else { continue };
        let Some(rest) = rest.strip_prefix(" = registerBlock(Blocks.") else { continue };
        let Some((block_const, _tail)) = take_const(rest) else { continue };
        if let Some(id) = blocks.get(block_const) {
            items.insert(const_.to_string(), id.clone());
        }
    }

    let mut id_of: HashMap<String, String> = HashMap::new();
    for name in ["BlockItemIds.java", "ItemIds.java"] {
        let path = source.join("references").join(name);
        if path.exists() {
            let text = read_text(&path)?;
            for line in text.lines() {
                let trimmed = line.trim_start();
                let Some(rest) = trimmed.strip_prefix("public static final ") else { continue };
                let Some(eq) = rest.find(" = ") else { continue };
                let before = &rest[..eq];
                let Some((_pre, const_)) = before.rsplit_once(' ') else { continue };
                if !const_.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false)
                    || !const_.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                {
                    continue;
                }
                let after = &rest[eq + 3..];
                let after = after
                    .strip_prefix("BlockItemId.create(\"")
                    .or_else(|| after.strip_prefix("create(\""));
                let Some(after) = after else { continue };
                let Some((first, tail)) = take_id(after) else { continue };
                if tail.starts_with("\");") {
                    id_of.insert(const_.to_string(), first.to_string());
                } else if let Some(tail) = tail.strip_prefix("\", \"") {
                    let Some((second, tail2)) = take_id(tail) else { continue };
                    if tail2.starts_with("\");") {
                        id_of.insert(const_.to_string(), second.to_string());
                    }
                }
            }
        }
    }
    for line in items_src.lines() {
        let b = line.as_bytes();
        if b.len() <= 6 || &b[..6] != b"      " {
            continue;
        }
        let rest = &line[6..];
        let Some((const_, rest)) = take_const(rest) else { continue };
        let rest = rest
            .strip_prefix(" = registerItem(")
            .or_else(|| rest.strip_prefix(" = registerBlock("));
        let Some(rest) = rest else { continue };
        let rest = rest
            .strip_prefix("BlockItemIds.")
            .or_else(|| rest.strip_prefix("ItemIds."));
        let Some(rest) = rest else { continue };
        let Some((ref_const, _tail)) = take_const(rest) else { continue };
        if let Some(id) = id_of.get(ref_const) {
            items.insert(const_.to_string(), id.clone());
        }
    }
    Ok((blocks, items))
}

fn load_collections(source: &Path) -> Result<(HashMap<String, String>, HashMap<String, Vec<String>>), String> {
    let mut colors: HashMap<String, String> = HashMap::new();
    let mut copper: HashMap<String, Vec<String>> = HashMap::new();
    for name in ["BlockItemIds.java", "ItemIds.java"] {
        let path = source.join("references").join(name);
        if !path.exists() {
            continue;
        }
        let text = read_text(&path)?;
        scan_assign_id(&text, " = createSimpleColored(\"", |const_, val| {
            colors.insert(const_.to_string(), val.to_string());
        });
        scan_assign_id(&text, " = createSimpleCopper(\"", |const_, val| {
            copper.insert(const_.to_string(), vec![val.to_string(); 4]);
        });
        let marker = "COPPER_BLOCK_SPECIAL_NAMES = new WeatheringCopperCollection.ByState(\"";
        if let Some(pos) = text.find(marker) {
            let mut rest = &text[pos + marker.len()..];
            let mut vals = Vec::new();
            for k in 0..4 {
                let Some((val, tail)) = take_word(rest) else { vals.clear(); break };
                if k < 3 {
                    if let Some(t) = tail.strip_prefix("\", \"") {
                        vals.push(val.to_string());
                        rest = t;
                    } else {
                        vals.clear();
                        break;
                    }
                } else if let Some(_t) = tail.strip_prefix("\")") {
                    vals.push(val.to_string());
                } else {
                    vals.clear();
                    break;
                }
            }
            if vals.len() == 4 {
                copper.insert("COPPER_BLOCK".to_string(), vals);
            }
        }
    }
    Ok((colors, copper))
}

fn scan_assign_id(text: &str, marker: &str, mut f: impl FnMut(&str, &str)) {
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(marker) {
        let pos = from + rel;
        // Find the constant immediately preceding the marker: \b([A-Z][A-Z0-9_]*) marker
        let before = &text[..pos];
        let bytes = before.as_bytes();
        let mut end = bytes.len();
        let mut start = end;
        while start > 0
            && (bytes[start - 1].is_ascii_uppercase()
                || bytes[start - 1].is_ascii_digit()
                || bytes[start - 1] == b'_')
        {
            start -= 1;
        }
        if start < end && bytes[start].is_ascii_uppercase() {
            // Python re.findall with \b consumes the whole match, so advance past the closing `")`.
            let after = &text[pos + marker.len()..];
            if let Some((val, tail)) = take_word(after) {
                if tail.starts_with("\")") {
                    f(&before[start..end], val);
                    let consumed = pos + marker.len() + val.len() + 2 - from;
                    from += consumed;
                    continue;
                }
            }
        }
        let _ = &mut end;
        from = pos + 1;
    }
}

fn load_rarity_colors(source: &Path) -> Result<HashMap<String, i64>, String> {
    let rarity_src = read_text(&source.join("world").join("item").join("Rarity.java"))?;
    let mut fmt_of: HashMap<String, String> = HashMap::new();
    for rar in ["COMMON", "UNCOMMON", "RARE", "EPIC"] {
        let mut from = 0usize;
        while let Some(rel) = rarity_src[from..].find(&format!("{rar}(")) {
            let pos = from + rel;
            let rest = &rarity_src[pos + rar.len() + 1..];
            let Some((_num, rest)) = take_digits(rest) else { from = pos + rar.len(); continue };
            let Some(rest) = rest.strip_prefix(", \"") else { from = pos + rar.len(); continue };
            let Some((_word, rest)) = take_word(rest) else { from = pos + rar.len(); continue };
            let Some(rest) = rest.strip_prefix("\", ChatFormatting.") else { from = pos + rar.len(); continue };
            if let Some((fmt, tail)) = take_word(rest) {
                if tail.starts_with(')') {
                    fmt_of.insert(rar.to_lowercase(), fmt.to_string());
                    break;
                }
            }
            from = pos + rar.len();
        }
    }
    let color_src = read_text(&source.join("network").join("chat").join("TextColor.java"))?;
    let mut rgb_of: HashMap<String, i64> = HashMap::new();
    for line in color_src.lines() {
        let trimmed = line.trim_start();
        let Some((fmt, rest)) = take_word(trimmed) else { continue };
        let Some(rest) = rest.strip_prefix(" = named(\"") else { continue };
        let Some((_name, rest)) = take_word(rest) else { continue };
        let Some(rest) = rest.strip_prefix("\", ") else { continue };
        let Some((num, tail)) = take_digits(rest) else { continue };
        if tail.starts_with(");") {
            if let Ok(v) = num.parse::<i64>() {
                rgb_of.insert(fmt.to_string(), v);
            }
        }
    }
    let mut colors = HashMap::new();
    for rarity in RARITIES {
        let Some(fmt) = fmt_of.get(*rarity) else {
            return Err(format!("Error: no ChatFormatting colour for rarity {rarity}"));
        };
        let Some(&rgb) = rgb_of.get(fmt) else {
            return Err(format!("Error: no ChatFormatting colour for rarity {rarity}"));
        };
        colors.insert(rarity.to_string(), rgb);
    }
    Ok(colors)
}

fn load_rarities(
    source: &Path,
    item_ids: &BTreeSet<String>,
    items_map: &HashMap<String, String>,
) -> Result<(HashMap<String, String>, Vec<String>), String> {
    let text = read_text(&source.join("world").join("item").join("Items.java"))?;
    let mut rarities: HashMap<String, String> = HashMap::new();
    let mut unresolved = Vec::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        let b = line.as_bytes();
        if b.len() > 6 && &b[..6] == b"      " {
            let rest = &line[6..];
            if let Some((const_, rest)) = take_const(rest) {
                if rest.starts_with(" = ") {
                    current = Some(items_map.get(const_).cloned().unwrap_or_else(|| py_lower(const_)));
                }
            }
        }
        if let Some(pos) = line.find(".rarity(Rarity.") {
            let rest = &line[pos + ".rarity(Rarity.".len()..];
            let mut found = None;
            for r in ["COMMON", "UNCOMMON", "RARE", "EPIC"] {
                if rest.starts_with(r) && rest[r.len()..].starts_with(')') {
                    found = Some(r.to_lowercase());
                    break;
                }
            }
            if let Some(r) = found {
                if let Some(cur) = &current {
                    if item_ids.contains(cur) {
                        rarities.insert(cur.clone(), r);
                    } else {
                        unresolved.push(cur.clone());
                    }
                }
            }
        }
    }
    Ok((rarities, unresolved))
}

#[derive(Clone)]
struct Tab {
    id: String,
    title_key: String,
    icon: String,
    row: String,
    column: i64,
    items: Vec<String>,
}

impl Tab {
    fn add(&mut self, item_id: &str) {
        if !self.items.iter().any(|x| x == item_id) {
            self.items.push(item_id.to_string());
        }
    }
}

fn resolve(holder: &str, const_: &str, blocks_map: &HashMap<String, String>, items_map: &HashMap<String, String>) -> String {
    let table = if holder == "Blocks" { blocks_map } else { items_map };
    table
        .get(const_)
        .cloned()
        .unwrap_or_else(|| py_lower(const_))
}

fn find_assign_items(line: &str) -> Option<(String, Option<String>)> {
    let rest = line.strip_suffix(';')?;
    let mut rest = rest;
    if !rest.starts_with("var") {
        let mut i = 0;
        let b = rest.as_bytes();
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
            i += 1;
        }
        if i == 0 || b.get(i) != Some(&b' ') {
            return None;
        }
        rest = &rest[i + 1..];
    }
    let rest = rest.strip_prefix("var")?;
    let (_digits, rest) = take_digits(rest)?;
    let rest = rest.strip_prefix(" = Items.")?;
    let (const_, rest) = take_const(rest)?;
    let part = if rest.is_empty() {
        None
    } else if rest == ".waxed()" {
        Some("waxed".to_string())
    } else if rest == ".weathering()" {
        Some("weathering".to_string())
    } else {
        return None;
    };
    Some((const_.to_string(), part))
}

fn find_assign_family(line: &str) -> Option<String> {
    let rest = line.strip_suffix(';')?;
    let mut rest = rest;
    if !rest.starts_with("var") {
        let mut i = 0;
        let b = rest.as_bytes();
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
            i += 1;
        }
        if i == 0 || b.get(i) != Some(&b' ') {
            return None;
        }
        rest = &rest[i + 1..];
    }
    let rest = rest.strip_prefix("var")?;
    let (_digits, rest) = take_digits(rest)?;
    let rest = rest.strip_prefix(" = family.")?;
    if rest == "waxed()" {
        Some("waxed".into())
    } else if rest == "weathering()" {
        Some("weathering".into())
    } else {
        None
    }
}

fn starts_var_foreach(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("var") else { return false };
    let Some((_d, rest)) = take_digits(rest) else { return false };
    rest.starts_with(".forEach(")
}

fn parse_header(line: &str) -> Option<(String, String, i64, String)> {
    let marker = "Registry.register(registry, (ResourceKey)";
    let pos = line.find(marker)?;
    let rest = &line[pos + marker.len()..];
    let (const_, rest) = take_word(rest)?;
    let rest = rest.strip_prefix(", CreativeModeTab.builder(CreativeModeTab.Row.")?;
    let (row, rest) = if let Some(r) = rest.strip_prefix("TOP") {
        ("TOP", r)
    } else if let Some(r) = rest.strip_prefix("BOTTOM") {
        ("BOTTOM", r)
    } else {
        return None;
    };
    let rest = rest.strip_prefix(", ")?;
    let (col, rest) = take_digits(rest)?;
    let rest = rest.strip_prefix(").title(Component.translatable(\"")?;
    let mut k = 0usize;
    let b = rest.as_bytes();
    while k < b.len() && (b[k].is_ascii_alphanumeric() || b[k] == b'_' || b[k] == b'.') {
        k += 1;
    }
    if k == 0 {
        return None;
    }
    let title_key = &rest[..k];
    let close = [b'"', b')', b')', b'.', b'i', b'c', b'o', b'n', b'('];
    let rest = rest[k..].strip_prefix(std::str::from_utf8(&close).unwrap())?;
    let _ = rest;
    Some((
        const_.to_string(),
        row.to_string(),
        col.parse::<i64>().ok()?,
        title_key.to_string(),
    ))
}

fn parse_return_icon(line: &str) -> Option<(String, String, Option<String>)> {
    let marker = "return new ItemStack(";
    let mut from = 0usize;
    while let Some(rel) = line[from..].find(marker) {
        let pos = from + rel;
        let mut rest = &line[pos + marker.len()..];
        if let Some(r) = rest.strip_prefix("(ItemLike)") {
            rest = r;
        }
        let holder = if let Some(r) = rest.strip_prefix("Items.") {
            ("Items", r)
        } else if let Some(r) = rest.strip_prefix("Blocks.") {
            ("Blocks", r)
        } else {
            from = pos + marker.len();
            continue;
        };
        if let Some((const_, tail)) = take_const(holder.1) {
            if tail.starts_with(");") {
                return Some((holder.0.into(), const_.into(), None));
            }
            if let Some(tail2) = tail.strip_prefix('.') {
                if let Some((accessor, tail3)) = take_word(tail2) {
                    if tail3.starts_with("());") {
                        return Some((holder.0.into(), const_.into(), Some(accessor.into())));
                    }
                }
            }
        }
        from = pos + marker.len();
    }
    None
}

fn parse_creative_tabs(
    source: &Path,
    item_ids: &BTreeSet<String>,
    blocks_map: &HashMap<String, String>,
    items_map: &HashMap<String, String>,
) -> Result<(Vec<Tab>, Vec<String>), String> {
    let path = source.join("world").join("item").join("CreativeModeTabs.java");
    let text = read_text(&path)?;
    let lines: Vec<&str> = text.lines().collect();
    let mut warnings: Vec<String> = Vec::new();
    let (colors, copper) = load_collections(source)?;
    let full_text = lines.join("\n");

    let gameplay: Vec<String> = match full_text.find("gameplayColorOrder = List.of(") {
        Some(pos) => {
            let rest = &full_text[pos + "gameplayColorOrder = List.of(".len()..];
            let end = rest.find(';').unwrap_or(rest.len());
            let mut out = Vec::new();
            let mut scan = &rest[..end];
            while let Some(p) = scan.find("DyeColor.") {
                let after = &scan[p + "DyeColor.".len()..];
                let mut k = 0;
                let bb = after.as_bytes();
                while k < bb.len() && (bb[k].is_ascii_uppercase() || bb[k] == b'_') {
                    k += 1;
                }
                if k > 0 {
                    out.push(after[..k].to_lowercase());
                    scan = &after[k..];
                } else {
                    scan = &after[..];
                }
            }
            out
        }
        None => COLOR_ORDER.iter().map(|s| s.to_string()).collect(),
    };

    let mut families = Vec::new();
    {
        let marker = "output.accept(Items.";
        let mut from = 0usize;
        while let Some(rel) = full_text[from..].find(marker) {
            let pos = from + rel;
            let rest = &full_text[pos + marker.len()..];
            if let Some((const_, tail)) = take_const(rest) {
                if tail.starts_with(");") {
                    families.push(const_.to_string());
                    from = pos + marker.len() + const_.len() + 2;
                    continue;
                }
            }
            from = pos + marker.len();
        }
    }

    let copper_ids = |const_: &str, part: &str| -> Option<Vec<String>> {
        let (prefix, states): (&str, &[&str]) = match part {
            "weathering" => ("", &COPPER_STATES[..]),
            "waxed" => ("waxed_", &COPPER_STATES[..]),
            _ => return None,
        };
        let names = copper.get(const_)?;
        let mut out = Vec::new();
        for (i, st) in states.iter().enumerate() {
            if let Some(name) = names.get(i) {
                out.push(format!("{prefix}{st}{name}"));
            }
        }
        Some(out)
    };

    let collection_ids = |const_: &str, part: Option<&str>| -> Option<Vec<String>> {
        if let Some(base) = colors.get(const_) {
            return Some(
                COLOR_ORDER
                    .iter()
                    .map(|c| format!("{c}_{base}"))
                    .collect(),
            );
        }
        if copper.contains_key(const_) {
            let parts: &[&str] = match part {
                Some(p) => {
                    if p == "weathering" {
                        &["weathering"]
                    } else {
                        &["waxed"]
                    }
                }
                None => &["weathering", "waxed"],
            };
            let mut out = Vec::new();
            for pt in parts {
                if let Some(v) = copper_ids(const_, pt) {
                    out.extend(v);
                }
            }
            return Some(out);
        }
        None
    };

    let camel_to_color = |name: &str| -> String {
        let mut out = String::new();
        for ch in name.chars() {
            if ch.is_uppercase() {
                out.push('_');
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            } else {
                out.push(ch);
            }
        }
        out
    };

    let mut key_of_const: HashMap<String, String> = HashMap::new();
    {
        let marker = "ResourceKey<CreativeModeTab> ";
        let mut from = 0usize;
        while let Some(rel) = full_text[from..].find(marker) {
            let pos = from + rel;
            let rest = &full_text[pos + marker.len()..];
            if let Some((const_, rest)) = take_word(rest) {
                if let Some(rest) = rest.strip_prefix(" = createKey(\"") {
                    if let Some((id, tail)) = take_id(rest) {
                        if let Some(_tail) = tail.strip_prefix("\");") {
                            key_of_const.insert(const_.to_string(), id.to_string());
                            from = pos + marker.len() + const_.len() + 12 + id.len() + 3;
                            continue;
                        }
                        let _ = tail;
                    }
                }
            }
            from = pos + marker.len();
        }
    }

    let mut tabs: Vec<Tab> = Vec::new();
    let mut current_idx: Option<usize> = None;
    let mut pending: Option<Vec<String>> = None;
    let mut pending_family: Option<String> = None;

    for raw in &lines {
        let line = raw.trim();
        if let Some((const_, row, column, title_key)) = parse_header(line) {
            let Some(tab_id) = key_of_const.get(&const_) else {
                warnings.push(format!("unknown tab constant {const_}"));
                current_idx = None;
                continue;
            };
            let tab = Tab {
                id: tab_id.clone(),
                title_key,
                icon: String::new(),
                row: row.to_lowercase(),
                column,
                items: Vec::new(),
            };
            tabs.push(tab);
            current_idx = Some(tabs.len() - 1);
            continue;
        }
        let Some(ci) = current_idx else { continue };

        if tabs[ci].icon.is_empty() {
            if let Some((holder, const_, accessor)) = parse_return_icon(line) {
                let icon = match accessor {
                    Some(acc) if colors.contains_key(&const_) => {
                        format!("{}_{}", camel_to_color(&acc), colors[&const_])
                    }
                    _ => resolve(&holder, &const_, blocks_map, items_map),
                };
                tabs[ci].icon = icon;
                continue;
            }
        }

        // registerColoredItems(\w+, \w+, Items.CONST);
        if let Some(rest) = line.strip_prefix("registerColoredItems(") {
            if let Some((_a, rest)) = take_word(rest) {
                if let Some(rest) = rest.strip_prefix(", ") {
                    if let Some((_b, rest)) = take_word(rest) {
                        if let Some(rest) = rest.strip_prefix(", Items.") {
                            if let Some((const_, rest)) = take_const(rest) {
                                if rest.starts_with(");") {
                                    if let Some(base) = colors.get(const_) {
                                        for color in &gameplay {
                                            tabs[ci].add(&format!("{color}_{base}"));
                                        }
                                    } else {
                                        warnings.push(format!(
                                            "registerColoredItems on unknown {const_} in {}",
                                            tabs[ci].id
                                        ));
                                    }
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
        }

        // Items.CONST.forEach(
        if let Some(rest) = line.strip_prefix("Items.") {
            if let Some((const_, rest)) = take_const(rest) {
                if rest.starts_with(".forEach(") {
                    match collection_ids(const_, None) {
                        Some(ids) => {
                            for i in ids {
                                tabs[ci].add(&i);
                            }
                        }
                        None => warnings.push(format!(
                            "forEach on unknown collection {const_} in {}",
                            tabs[ci].id
                        )),
                    }
                    continue;
                }
            }
        }

        if let Some((const_, part)) = find_assign_items(line) {
            pending = collection_ids(&const_, part.as_deref());
            if pending.is_none() {
                warnings.push(format!("unknown collection {const_} in {}", tabs[ci].id));
            }
            continue;
        }
        if let Some(part) = find_assign_family(line) {
            pending_family = Some(part);
            continue;
        }
        if starts_var_foreach(line) {
            if let Some(fam) = pending_family.take() {
                for const_ in &families {
                    if copper.contains_key(const_) {
                        if let Some(ids) = copper_ids(const_, &fam) {
                            for i in ids {
                                tabs[ci].add(&i);
                            }
                        }
                    }
                }
            } else if let Some(p) = pending.take() {
                for i in p {
                    tabs[ci].add(&i);
                }
            } else {
                warnings.push(format!(
                    "forEach with no pending collection in {}",
                    tabs[ci].id
                ));
            }
            continue;
        }

        // .accept((ItemLike)Items.CONST.(waxed|weathering)().STATE())
        if let Some(pos) = line.find(".accept((ItemLike)Items.") {
            let rest = &line[pos + ".accept((ItemLike)Items.".len()..];
            if let Some((const_, rest)) = take_const(rest) {
                if let Some(rest) = rest.strip_prefix('.') {
                    let part = if let Some(r) = rest.strip_prefix("waxed().") {
                        Some(("waxed", r))
                    } else if let Some(r) = rest.strip_prefix("weathering().") {
                        Some(("weathering", r))
                    } else {
                        None
                    };
                    if let Some((part, rest)) = part {
                        if let Some((state, rest)) = take_word(rest) {
                            if rest.starts_with("())") {
                                let ok_state = ["unaffected", "exposed", "weathered", "oxidized"]
                                    .contains(&state);
                                if copper.contains_key(const_) && ok_state {
                                    let full_state = if state == "unaffected" {
                                        String::new()
                                    } else {
                                        format!("{state}_")
                                    };
                                    if let Some(idx) = COPPER_STATES.iter().position(|s| *s == full_state) {
                                        if let Some(ids) = copper_ids(const_, part) {
                                            if let Some(id) = ids.get(idx) {
                                                tabs[ci].add(id);
                                            }
                                        }
                                    }
                                } else {
                                    warnings.push(format!(
                                        "unknown accessor {const_}.{part}().{state}() in {}",
                                        tabs[ci].id
                                    ));
                                }
                                continue;
                            }
                        }
                    }
                }
            }
        }

        // .accept((ItemLike)(Items|Blocks).CONST.STATE())
        if let Some(pos) = line.find(".accept((ItemLike)") {
            let rest = &line[pos + ".accept((ItemLike)".len()..];
            let holder_rest = if let Some(r) = rest.strip_prefix("Items.") {
                Some(("Items", r))
            } else if let Some(r) = rest.strip_prefix("Blocks.") {
                Some(("Blocks", r))
            } else {
                None
            };
            if let Some((_holder, rest)) = holder_rest {
                if let Some((base, rest)) = take_const(rest) {
                    if let Some(rest) = rest.strip_prefix('.') {
                        if let Some((state, rest)) = take_word(rest) {
                            if rest.starts_with("())") {
                                if let Some(cbase) = colors.get(base) {
                                    tabs[ci].add(&format!("{}_{cbase}", camel_to_color(state)));
                                } else if let Some((_, pref)) =
                                    WEATHER_PREFIX.iter().find(|(k, _)| *k == state)
                                {
                                    tabs[ci].add(&format!("{pref}{}", py_lower(base)));
                                } else {
                                    warnings.push(format!(
                                        "unknown weathering accessor {base}.{state}() in {}",
                                        tabs[ci].id
                                    ));
                                }
                                continue;
                            }
                        }
                    }
                }
            }
        }

        // .accept((ItemLike)(Items|Blocks).CONST)
        if let Some(pos) = line.find(".accept((ItemLike)") {
            let rest = &line[pos + ".accept((ItemLike)".len()..];
            let holder_rest = if let Some(r) = rest.strip_prefix("Items.") {
                Some(("Items", r))
            } else if let Some(r) = rest.strip_prefix("Blocks.") {
                Some(("Blocks", r))
            } else {
                None
            };
            if let Some((holder, rest)) = holder_rest {
                if let Some((const_, rest)) = take_const(rest) {
                    if rest.starts_with(')') {
                        tabs[ci].add(&resolve(holder, const_, blocks_map, items_map));
                        continue;
                    }
                }
            }
        }

        if line.contains("Raid.getOminousBannerInstance") {
            tabs[ci].add("white_banner");
            continue;
        }

        // \w+\.set\w+OnStack\(new ItemStack\((Items|Blocks)\.CONST\)
        if let Some(pos) = line.find("OnStack(new ItemStack(") {
            let before = &line[..pos];
            let mut valid_method = false;
            if let Some(dot) = before.rfind('.') {
                let receiver = &before[..dot];
                let method = &before[dot + 1..];
                let word = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_alphanumeric() || c == '_');
                if word(receiver) && method.starts_with("set") && method.len() > 3 && word(method) {
                    valid_method = true;
                }
            }
            if valid_method {
                let rest = &line[pos + "OnStack(new ItemStack(".len()..];
                let holder_rest = if let Some(r) = rest.strip_prefix("Items.") {
                    Some(("Items", r))
                } else if let Some(r) = rest.strip_prefix("Blocks.") {
                    Some(("Blocks", r))
                } else {
                    None
                };
                if let Some((holder, rest)) = holder_rest {
                    if let Some((const_, rest)) = take_const(rest) {
                        if rest.starts_with(')') {
                            tabs[ci].add(&resolve(holder, const_, blocks_map, items_map));
                            continue;
                        }
                    }
                }
            }
        }

        if let Some(rest) = line.strip_prefix("generate") {
            // recover full helper name including prefix
            let helper_line = line;
            let mut k = 0usize;
            let b = helper_line.as_bytes();
            while k < b.len() && (b[k].is_ascii_alphanumeric() || b[k] == b'_') {
                k += 1;
            }
            let helper = &helper_line[..k];
            if k > 0 && b.get(k) == Some(&b'(') && helper.starts_with("generate") {
                if let Some((_, item)) = HELPER_BASE_ITEM.iter().find(|(h, _)| *h == helper) {
                    tabs[ci].add(item);
                } else if HELPER_ITEM_ARG.contains(&helper) {
                    match find_items_or_blocks_arg(helper_line) {
                        Some((holder, const_)) => {
                            tabs[ci].add(&resolve(holder, &const_, blocks_map, items_map))
                        }
                        None => warnings.push(format!(
                            "no Items argument for {helper} in {}",
                            tabs[ci].id
                        )),
                    }
                } else {
                    warnings.push(format!("unhandled helper {helper} in {}", tabs[ci].id));
                }
                continue;
            }
            let _ = rest;
        }
    }

    for tab in &mut tabs {
        if tab.icon.is_empty() {
            warnings.push(format!("tab {} has no icon", tab.id));
        }
        let mut filtered = Vec::new();
        for item_id in &tab.items {
            if item_ids.contains(item_id) {
                filtered.push(item_id.clone());
            } else {
                warnings.push(format!(
                    "tab {} references unknown item {item_id}",
                    tab.id
                ));
            }
        }
        tab.items = filtered;
    }
    Ok((tabs, warnings))
}

fn find_items_or_blocks_arg(line: &str) -> Option<(&'static str, String)> {
    let pi = line.find("Items.");
    let pb = line.find("Blocks.");
    let (holder, pos) = match (pi, pb) {
        (Some(a), Some(b)) => if a <= b { ("Items", a) } else { ("Blocks", b) },
        (Some(a), None) => ("Items", a),
        (None, Some(b)) => ("Blocks", b),
        (None, None) => return None,
    };
    let marker = if holder == "Items" { "Items." } else { "Blocks." };
    let rest = &line[pos + marker.len()..];
    let (const_, _) = take_const(rest)?;
    Some((holder, const_.to_string()))
}

fn rust_str(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"")
    )
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn generate_rust(
    defs: &[(String, String, i64, i64, String, bool)],
    tabs: &[Tab],
    titles: &HashMap<String, String>,
    colors: &HashMap<String, i64>,
) -> String {
    let mut out = String::new();
    out.push_str("// @generated by tools/gen_items.py — do not edit\n");
    out.push_str("//\n");
    out.push_str("// Item metadata and creative-tab contents extracted from the vanilla\n");
    out.push_str("// assets and Java source under reference/minecraft-26.3/.\n");
    out.push_str("// Regenerate with `python3 tools/gen_items.py`.\n");
    out.push_str("#![allow(dead_code)]\n\n");

    out.push_str("#[derive(Clone, Copy, PartialEq, Eq, Debug)]\n");
    out.push_str("pub enum Rarity {\n");
    for r in RARITIES {
        out.push_str(&format!("    {},\n", capitalize(r)));
    }
    out.push_str("}\n\n");

    out.push_str("impl Rarity {\n");
    out.push_str("    /// 0xRRGGBB, from the ChatFormatting each rarity names.\n");
    out.push_str("    pub fn color(self) -> u32 {\n");
    out.push_str("        match self {\n");
    for r in RARITIES {
        out.push_str(&format!(
            "            Rarity::{} => 0x{:06X},\n",
            capitalize(r),
            colors[*r]
        ));
    }
    out.push_str("        }\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    out.push_str("pub struct ItemDef {\n");
    out.push_str("    /// Registry id without namespace, e.g. \"diamond_sword\".\n");
    out.push_str("    pub id: &'static str,\n");
    out.push_str("    /// Localised display name from en_us.json, e.g. \"Diamond Sword\".\n");
    out.push_str("    pub name: &'static str,\n");
    out.push_str("    pub max_stack: u8,\n");
    out.push_str("    /// 0 = not damageable.\n");
    out.push_str("    pub max_damage: u16,\n");
    out.push_str("    pub rarity: Rarity,\n");
    out.push_str("    /// True if the item places a block (has a matching blockstate).\n");
    out.push_str("    pub is_block: bool,\n");
    out.push_str("}\n\n");

    out.push_str("/// Sorted by `id`.\n");
    out.push_str("#[rustfmt::skip]\n");
    out.push_str("pub static ITEMS: &[ItemDef] = &[\n");
    for (id, name, max_stack, max_damage, rarity, is_block) in defs {
        out.push_str(&format!(
            "    ItemDef {{ id: {}, name: {}, max_stack: {}, max_damage: {}, rarity: Rarity::{}, is_block: {} }},\n",
            rust_str(id),
            rust_str(name),
            max_stack,
            max_damage,
            capitalize(rarity),
            if *is_block { "true" } else { "false" }
        ));
    }
    out.push_str("];\n\n");

    out.push_str("pub fn item(id: &str) -> Option<&'static ItemDef> {\n");
    out.push_str("    ITEMS\n");
    out.push_str("        .binary_search_by_key(&id, |d| d.id)\n");
    out.push_str("        .ok()\n");
    out.push_str("        .map(|i| &ITEMS[i])\n");
    out.push_str("}\n\n");

    out.push_str("#[derive(Clone, Copy, PartialEq, Eq, Debug)]\n");
    out.push_str("pub enum TabRow {\n");
    out.push_str("    Top,\n");
    out.push_str("    Bottom,\n");
    out.push_str("}\n\n");

    out.push_str("pub struct CreativeTab {\n");
    out.push_str("    /// e.g. \"building_blocks\"\n");
    out.push_str("    pub id: &'static str,\n");
    out.push_str("    /// Localised tab title from en_us.json, e.g. \"Building Blocks\".\n");
    out.push_str("    pub title: &'static str,\n");
    out.push_str("    /// Item id of the tab icon.\n");
    out.push_str("    pub icon: &'static str,\n");
    out.push_str("    pub row: TabRow,\n");
    out.push_str("    /// 0-based column within the row.\n");
    out.push_str("    pub column: u8,\n");
    out.push_str("    /// Item ids in vanilla creative order.\n");
    out.push_str("    pub items: &'static [&'static str],\n");
    out.push_str("}\n\n");

    for tab in tabs {
        out.push_str("#[rustfmt::skip]\n");
        out.push_str(&format!("static TAB_{}: &[&str] = &[\n", tab.id.to_uppercase()));
        let mut line = "   ".to_string();
        for item_id in &tab.items {
            let entry = format!(" {},", rust_str(item_id));
            if line.chars().count() + entry.chars().count() > 120 {
                out.push_str(&line);
                out.push('\n');
                line = "   ".into();
            }
            line.push_str(&entry);
        }
        if !line.trim().is_empty() {
            out.push_str(&line);
            out.push('\n');
        }
        out.push_str("];\n\n");
    }

    out.push_str("/// In vanilla display order. Does NOT include the special `hotbar`,\n");
    out.push_str("/// `inventory`, `search` or `op_blocks` tabs; the screen adds those itself.\n");
    out.push_str("pub static CREATIVE_TABS: &[CreativeTab] = &[\n");
    for tab in tabs {
        out.push_str("    CreativeTab {\n");
        out.push_str(&format!("        id: {},\n", rust_str(&tab.id)));
        let title = titles.get(&tab.id).cloned().unwrap_or_default();
        out.push_str(&format!("        title: {},\n", rust_str(&title)));
        out.push_str(&format!("        icon: {},\n", rust_str(&tab.icon)));
        out.push_str(&format!(
            "        row: TabRow::{},\n",
            if tab.row == "top" { "Top" } else { "Bottom" }
        ));
        out.push_str(&format!("        column: {},\n", tab.column));
        out.push_str(&format!("        items: TAB_{},\n", tab.id.to_uppercase()));
        out.push_str("    },\n");
    }
    out.push_str("];\n");

    out.push_str(&tests_template(defs.len(), tabs.len()));
    out
}

fn tests_template(defs: usize, tabs: usize) -> String {
    let raw = r#"
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_sorted_and_complete() {
        assert_eq!(ITEMS.len(), __DEFS__);
        for pair in ITEMS.windows(2) {
            assert!(pair[0].id < pair[1].id, "unsorted at {}", pair[0].id);
        }
    }

    #[test]
    fn known_items() {
        let sword = item("diamond_sword").unwrap();
        assert_eq!(sword.max_stack, 1);
        assert!(sword.max_damage > 0);
        assert_eq!(sword.name, "Diamond Sword");
        assert!(!sword.is_block);

        let stone = item("stone").unwrap();
        assert_eq!(stone.max_stack, 64);
        assert_eq!(stone.max_damage, 0);
        assert!(stone.is_block);

        // Vanilla 26.1.1 gives plain golden apples Common rarity; only the
        // enchanted variant carries `.rarity(Rarity.RARE)` in Items.java.
        assert_eq!(item("golden_apple").unwrap().rarity, Rarity::Common);
        assert_eq!(item("enchanted_golden_apple").unwrap().rarity, Rarity::Rare);
        assert_eq!(item("totem_of_undying").unwrap().rarity, Rarity::Uncommon);
        assert_eq!(item("dragon_egg").unwrap().rarity, Rarity::Epic);

        assert!(item("not_a_real_item").is_none());
    }

    #[test]
    fn rarity_colors() {
        assert_eq!(Rarity::Common.color(), 0xFFFFFF);
        assert_eq!(Rarity::Uncommon.color(), 0xFFFF55);
        assert_eq!(Rarity::Rare.color(), 0x55FFFF);
        assert_eq!(Rarity::Epic.color(), 0xFF55FF);
    }

    #[test]
    fn tabs_well_formed() {
        assert_eq!(CREATIVE_TABS.len(), __TABS__);
        let building = CREATIVE_TABS
            .iter()
            .find(|t| t.id == "building_blocks")
            .unwrap();
        assert_eq!(building.title, "Building Blocks");
        assert_eq!(building.row, TabRow::Top);
        assert_eq!(building.column, 0);
        assert_eq!(
            &building.items[..4],
            &["oak_log", "oak_wood", "stripped_oak_log", "stripped_oak_wood"]
        );

        for tab in CREATIVE_TABS {
            assert!(item(tab.icon).is_some(), "bad icon {}", tab.icon);
            assert!(!tab.items.is_empty(), "empty tab {}", tab.id);
            for id in tab.items {
                assert!(item(id).is_some(), "tab {} has unknown item {}", tab.id, id);
            }
        }
    }
}
"#;
    raw.replace("__DEFS__", &defs.to_string())
        .replace("__TABS__", &tabs.to_string())
}

const EXPECTED_UNCOVERED: &[&str] = &[
    "air", "barrier", "chain_command_block", "command_block", "command_block_minecart",
    "debug_stick", "ender_dragon_spawn_egg", "filled_map", "jigsaw", "knowledge_book",
    "light", "petrified_oak_slab", "repeating_command_block", "structure_block",
    "structure_void", "test_block", "test_instance_block", "wither_spawn_egg",
    "written_book", "abandoned_camp_map", "buried_ancient_city_map", "buried_mineshaft_map",
    "buried_treasure_map", "buried_trial_chambers_map", "desert_pyramid_map",
    "desert_village_map", "jungle_pyramid_map", "ocean_monument_map",
    "plains_village_map", "savanna_village_map", "snowy_village_map",
    "swamp_hut_map", "taiga_village_map", "warm_ocean_ruins_map", "woodland_mansion_map",
];

struct Args {
    assets: PathBuf,
    source: PathBuf,
    azalea: PathBuf,
    output: PathBuf,
}

fn parse_args() -> Result<Args, String> {
    let crate_root = root();
    let assets_root = crate_root.join("reference").join("minecraft-26.3").join("assets").join("minecraft");
    let source_root = crate_root.join("reference").join("minecraft-26.3").join("net").join("minecraft");
    let azalea_root = crate_root.join("vendor").join("azalea");
    let output_root = crate_root.join("src").join("generated_items.rs");
    let mut args = Args {
        assets: env::var_os("MINECRAFT_ASSETS")
            .map(PathBuf::from)
            .unwrap_or(assets_root),
        source: source_root,
        azalea: azalea_root,
        output: output_root,
    };
    let argv: Vec<String> = env::args().skip(1).collect();
    let mut i = 0usize;
    while i < argv.len() {
        let a = &argv[i];
        let (flag, val, inline) = if let Some(eq) = a.find('=') {
            (&a[..eq], Some(a[eq + 1..].to_string()), true)
        } else {
            (a.as_str(), None, false)
        };
        if flag == "-h" || flag == "--help" {
            println!(
                "Generate Rust item metadata and creative-tab tables from vanilla Minecraft data.\n\n    python3 gen_items.py [--assets PATH] [--source PATH] [--azalea PATH] [--output PATH]\n    --assets <crate>/reference/minecraft-26.3/assets/minecraft\n    --source <crate>/reference/minecraft-26.3/net/minecraft\n    --azalea <crate>/vendor/azalea\n    --output <crate>/src/generated_items.rs\n    item id list      <assets>/items/*.json\n    display names     <assets>/lang/en_us.json\n    is_block          <assets>/blockstates/<id>.json\n    max_stack         <azalea>/azalea-inventory/src/default_components/generated.rs\n    max_damage        same\n    rarity            <source>/world/item/Items.java  (.rarity(Rarity.X))\n    rarity colours    <source>/world/item/Rarity.java + <source>/network/chat/TextColor.java\n    creative tabs     <source>/world/item/CreativeModeTabs.java"
            );
            std::process::exit(0);
        }
        let val = if inline {
            val.unwrap()
        } else if i + 1 < argv.len() {
            i += 1;
            argv[i].clone()
        } else {
            return Err(format!("argument {flag}: expected one argument"));
        };
        match flag {
            "--assets" => args.assets = PathBuf::from(val),
            "--source" => args.source = PathBuf::from(val),
            "--azalea" => args.azalea = PathBuf::from(val),
            "--output" => args.output = PathBuf::from(val),
            _ => return Err(format!("unrecognized arguments: {flag}")),
        }
        i += 1;
    }
    Ok(args)
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    for (path, what) in [
        (&args.assets, "assets"),
        (&args.source, "Java source"),
        (&args.azalea, "azalea"),
    ] {
        if !path.exists() {
            return Err(format!("Error: {what} directory not found: {}", path.display()));
        }
    }

    let item_ids = load_item_ids(&args.assets)?;
    let id_set: BTreeSet<String> = item_ids.iter().cloned().collect();
    let block_ids = load_block_ids(&args.assets);
    let (names, name_fallbacks) = load_names(&args.assets, &item_ids)?;

    let kind_order = load_item_kind_order(&args.azalea)?;
    let (max_stack, max_damage) = load_stack_and_damage(&args.azalea, &kind_order)?;
    let missing_stack: Vec<String> = item_ids
        .iter()
        .filter(|i| !max_stack.contains_key(*i))
        .cloned()
        .collect();

    let (blocks_map, items_map) = load_constant_ids(&args.source)?;
    let (rarities, unresolved_rarity) = load_rarities(&args.source, &id_set, &items_map)?;
    let colors = load_rarity_colors(&args.source)?;
    let azalea_rarity = load_azalea_rarity(&args.azalea)?;
    let mut rarity_mismatches: Vec<String> = item_ids
        .iter()
        .filter(|i| {
            let a = rarities.get(*i).map(|s| s.as_str()).unwrap_or("common");
            let b = azalea_rarity.get(*i).map(|s| s.as_str()).unwrap_or("common");
            a != b
        })
        .cloned()
        .collect();
    rarity_mismatches.sort();

    let mut defs = Vec::new();
    for item_id in &item_ids {
        let rarity = rarities
            .get(item_id)
            .cloned()
            .unwrap_or_else(|| "common".to_string());
        defs.push((
            item_id.clone(),
            names.get(item_id).cloned().unwrap_or_default(),
            *max_stack.get(item_id).unwrap_or(&64),
            *max_damage.get(item_id).unwrap_or(&0),
            rarity,
            block_ids.contains(item_id),
        ));
    }

    let (all_tabs, mut warnings) = parse_creative_tabs(&args.source, &id_set, &blocks_map, &items_map)?;
    let tabs: Vec<Tab> = all_tabs
        .iter()
        .filter(|t| !SPECIAL_TABS.contains(&t.id.as_str()))
        .cloned()
        .collect();

    let lang_j = json_file(&args.assets.join("lang").join("en_us.json"))?;
    let mut lang: HashMap<String, String> = HashMap::new();
    if let Some(entries) = j_obj(&lang_j) {
        for (k, v) in entries {
            if let Some(s) = j_str(v) {
                lang.insert(k.clone(), s.to_string());
            }
        }
    }
    let mut titles = HashMap::new();
    for tab in &tabs {
        let title = match lang.get(&tab.title_key) {
            Some(t) => t.clone(),
            None => {
                warnings.push(format!("no translation for {}", tab.title_key));
                tab.id
                    .replace('_', " ")
                    .split(' ')
                    .map(|w| {
                        let mut c = w.chars();
                        match c.next() {
                            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                            None => String::new(),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        };
        titles.insert(tab.id.clone(), title);
    }

    let mut covered: BTreeSet<String> = BTreeSet::new();
    for tab in &tabs {
        for i in &tab.items {
            covered.insert(i.clone());
        }
    }
    let uncovered: Vec<String> = id_set
        .iter()
        .filter(|i| !covered.contains(*i))
        .cloned()
        .collect();

    let code = generate_rust(&defs, &tabs, &titles, &colors);
    if let Some(parent) = args.output.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    fs::write(&args.output, code.as_bytes())
        .map_err(|e| format!("failed to write {}: {e}", args.output.display()))?;

    let mut out = String::new();
    out.push_str(&"=".repeat(70));
    out.push('\n');
    out.push_str("ITEM METADATA GENERATION REPORT\n");
    out.push_str(&"=".repeat(70));
    out.push('\n');
    out.push_str(&format!("\nItems:              {}\n", defs.len()));
    out.push_str(&format!(
        "Creative tabs:      {} (of {} parsed; {} special tabs dropped)\n",
        tabs.len(),
        all_tabs.len(),
        all_tabs.len() - tabs.len()
    ));
    out.push_str(&format!("Name fallbacks:     {}\n", name_fallbacks.len()));
    for i in &name_fallbacks {
        out.push_str(&format!("  • {i}\n"));
    }
    out.push_str(&format!(
        "max_stack source:   {}/azalea-inventory/.../generated.rs (missing: {})\n",
        args.azalea.display(),
        missing_stack.len()
    ));
    for i in &missing_stack {
        out.push_str(&format!("  • {i}\n"));
    }
    out.push_str(&format!(
        "Rarity overrides:   {} from Items.java ({} constants not registry ids)\n",
        rarities.len(),
        unresolved_rarity.len()
    ));
    let mut uniq_unresolved: Vec<String> = unresolved_rarity.clone();
    uniq_unresolved.sort();
    uniq_unresolved.dedup();
    for i in &uniq_unresolved {
        out.push_str(&format!("  • {i}\n"));
    }
    out.push_str(&format!(
        "Rarity vs azalea:   {} mismatches\n",
        rarity_mismatches.len()
    ));
    for i in &rarity_mismatches {
        out.push_str(&format!(
            "  • {}: Items.java={} azalea={}\n",
            i,
            rarities.get(i).map(|s| s.as_str()).unwrap_or("common"),
            azalea_rarity.get(i).map(|s| s.as_str()).unwrap_or("common")
        ));
    }
    out.push_str("\nTab contents:\n");
    for tab in &tabs {
        out.push_str(&format!(
            "  {:<20} row={:<6} col={} icon={:<20} items={}\n",
            tab.id,
            tab.row,
            tab.column,
            tab.icon,
            tab.items.len()
        ));
    }
    out.push_str(&format!(
        "\nCoverage: {}/{} item ids appear in at least one tab\n",
        covered.len(),
        item_ids.len()
    ));
    out.push_str(&format!("Uncovered ({}):\n", uncovered.len()));
    for i in &uncovered {
        out.push_str(&format!("  • {i}\n"));
    }
    let unexpected: Vec<String> = uncovered
        .iter()
        .filter(|i| !EXPECTED_UNCOVERED.contains(&i.as_str()))
        .cloned()
        .collect();
    if !unexpected.is_empty() {
        out.push_str(&format!(
            "\nUNEXPECTED uncovered ids ({}) — parser may be incomplete:\n",
            unexpected.len()
        ));
        for i in &unexpected {
            out.push_str(&format!("  • {i}\n"));
        }
    }
    if !warnings.is_empty() {
        out.push_str(&format!("\nWarnings ({}):\n", warnings.len()));
        for w in &warnings {
            out.push_str(&format!("  • {w}\n"));
        }
    }
    let size = code.len();
    let line_count = code.matches('\n').count();
    out.push_str(&format!("\nOutput: {}\n", args.output.display()));
    out.push_str(&format!("        {size} bytes, {line_count} lines\n"));
    print!("{out}");
    let _ = std::io::stdout().flush();
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
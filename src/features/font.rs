//! 字体按需映射；只读取字形轮廓，不复制整个字体到堆中。
use crate::config::FontConfig;
use memmap2::Mmap;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::{fs::File, path::Path, path::PathBuf, process::Command};
use tiny_skia::{PathBuilder, Transform};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemFont {
    pub family: String,
    pub zh_name: Option<String>,
}

impl SystemFont {
    pub fn display_label(&self) -> String {
        match &self.zh_name {
            Some(zh) => format!("{zh} · {}", self.family),
            None => self.family.clone(),
        }
    }
}

#[derive(Clone, Copy)]
struct GlyphInfo {
    face_idx: u8,
    glyph_id: u16,
    advance_units: u16,
    units_per_em: u16,
    ascender: i16,
}

#[derive(Clone)]
pub struct Fonts {
    config: FontConfig,
    faces: Vec<(Arc<Mmap>, u32)>,
    loaded: Vec<(PathBuf, u32)>,
    glyph_cache: HashMap<char, Option<GlyphInfo>>,
    primary_face: Option<usize>,
    primary_tried: bool,
    cjk_face: Option<usize>,
    cjk_tried: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FontMatch {
    path: PathBuf,
    index: u32,
    family: String,
}

impl Default for Fonts {
    fn default() -> Self {
        Self::new()
    }
}
impl Fonts {
    pub fn new() -> Self {
        Self::from_config(FontConfig::default())
    }

    pub fn from_config(config: FontConfig) -> Self {
        Self {
            config,
            faces: Vec::new(),
            loaded: Vec::new(),
            glyph_cache: HashMap::new(),
            primary_face: None,
            primary_tried: false,
            cjk_face: None,
            cjk_tried: false,
        }
    }

    pub fn from_system_config() -> Self {
        Self::from_config(crate::config::resolve_font_config().unwrap_or_default())
    }

    fn load_file(&mut self, path: PathBuf, index: u32) -> Option<usize> {
        if let Some(pos) = self.loaded.iter().position(|(p, i)| *p == path && *i == index) {
            return Some(pos);
        }
        let file = File::open(&path).ok()?;
        // SAFETY: 字体只读映射；运行期间不修改字体文件。
        let map = unsafe { Mmap::map(&file) }.ok()?;
        if ttf_parser::Face::parse(&map, index).is_ok() {
            let pos = self.faces.len();
            self.faces.push((Arc::new(map), index));
            self.loaded.push((path, index));
            self.glyph_cache.clear();
            Some(pos)
        } else {
            None
        }
    }

    fn load_spec(&mut self, spec: &str) -> Option<usize> {
        let expanded = expand_tilde(spec);
        if Path::new(&expanded).is_file() {
            return self.load_file(PathBuf::from(expanded), 0);
        }
        let matched = fc_match(&escape_fc_family(spec))?;
        self.load_file(matched.path, matched.index)
    }

    fn ensure_primary(&mut self) {
        if self.primary_tried {
            return;
        }
        self.primary_tried = true;
        if let Some(path) = std::env::var_os("BABRY_FONT").map(PathBuf::from) {
            let index = std::env::var("BABRY_FONT_INDEX")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            self.primary_face = self.load_file(path, index);
            return;
        }
        if let Some(en) = self.config.en.clone() {
            self.primary_face = self.load_spec(&en);
            return;
        }
        if let Some(matched) = fc_match("sans-serif") {
            let matched = resolve_cjk_match(matched, cjk_lang(), None);
            self.primary_face = self.load_file(matched.path, matched.index);
        }
    }

    fn ensure_cjk(&mut self) {
        if self.cjk_tried {
            return;
        }
        self.cjk_tried = true;
        if std::env::var_os("BABRY_FONT").is_some() {
            return;
        }
        if let Some(zh) = self.config.zh.clone() {
            self.cjk_face = self.load_spec(&zh);
        }
    }

    fn load_fallback(&mut self, ch: char) {
        let matched = match fallback_lang(ch) {
            Some(lang) => fc_match(&format!("sans-serif:lang={lang}:charset={:x}", ch as u32))
                .map(|m| resolve_cjk_match(m, lang, Some(ch))),
            None => fc_match(&format!("sans-serif:charset={:x}", ch as u32)),
        };
        if let Some(matched) = matched {
            self.load_file(matched.path, matched.index);
        }
    }

    fn face_glyph_info(&self, idx: usize, ch: char) -> Option<GlyphInfo> {
        let (map, face_index) = self.faces.get(idx)?;
        let face = ttf_parser::Face::parse(map, *face_index).ok()?;
        let id = face.glyph_index(ch)?;
        Some(GlyphInfo {
            face_idx: u8::try_from(idx).ok()?,
            glyph_id: id.0,
            advance_units: face.glyph_hor_advance(id).unwrap_or(0),
            units_per_em: face.units_per_em(),
            ascender: face.ascender(),
        })
    }

    fn find_any_glyph(&self, ch: char) -> Option<GlyphInfo> {
        (0..self.faces.len()).find_map(|i| self.face_glyph_info(i, ch))
    }

    fn resolve_glyph(&mut self, ch: char) -> Option<GlyphInfo> {
        if let Some(&cached) = self.glyph_cache.get(&ch) {
            return cached;
        }
        let info = if is_cjk_han_or_punct(ch) {
            let mut hit = None;
            if self.config.zh.is_some() {
                self.ensure_cjk();
                if let Some(idx) = self.cjk_face {
                    hit = self.face_glyph_info(idx, ch);
                }
            }
            if hit.is_none() {
                self.ensure_primary();
                hit = self.find_any_glyph(ch);
            }
            if hit.is_none() && self.faces.len() < 4 && !ch.is_whitespace() {
                self.load_fallback(ch);
                hit = self.find_any_glyph(ch);
            }
            hit
        } else {
            self.ensure_primary();
            let mut hit = self
                .primary_face
                .and_then(|idx| self.face_glyph_info(idx, ch));
            if hit.is_none() {
                hit = self.find_any_glyph(ch);
            }
            if hit.is_none() && self.faces.len() < 4 && !ch.is_whitespace() {
                self.load_fallback(ch);
                hit = self.find_any_glyph(ch);
            }
            hit
        };
        self.glyph_cache.insert(ch, info);
        info
    }

    /// 绘制文字，返回排版宽高。
    pub fn text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        wrap: f32,
        mut draw: impl FnMut(&tiny_skia::Path),
    ) -> (f32, f32) {
        let layout = self.layout(text, x, y, size, wrap, Some(&mut draw));
        (layout.0, layout.1)
    }

    /// 只测量文字：返回 (宽, 高, 光标 x, 光标 y)，坐标相对文字起点。
    pub fn measure(&mut self, text: &str, size: f32, wrap: f32) -> (f32, f32, f32, f32) {
        self.layout(text, 0.0, 0.0, size, wrap, None)
    }

    #[cfg(test)]
    fn face_for(&mut self, ch: char) -> Option<usize> {
        self.resolve_glyph(ch).map(|g| g.face_idx as usize)
    }

    fn layout(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        wrap: f32,
        mut draw: Option<&mut dyn FnMut(&tiny_skia::Path)>,
    ) -> (f32, f32, f32, f32) {
        let line_height = size * 1.25;
        let (mut cx, mut cy, mut max) = (x, y, x);
        if draw.is_none() {
            for ch in text.chars() {
                if ch == '\n' {
                    max = max.max(cx);
                    cx = x;
                    cy += line_height;
                    continue;
                }
                let Some(info) = self.resolve_glyph(ch) else {
                    cx += size * 0.6;
                    continue;
                };
                let scale = size / f32::from(info.units_per_em);
                let advance = f32::from(info.advance_units) * scale;
                if cx > x && cx + advance > x + wrap {
                    max = max.max(cx);
                    cx = x;
                    cy += line_height;
                }
                cx += advance;
            }
            return (max.max(cx) - x, cy - y + line_height, cx - x, cy - y);
        }

        // 先补齐全部字符的字形缓存，确保后续 self.faces 不再变更。
        for ch in text.chars() {
            if ch != '\n' {
                let _ = self.resolve_glyph(ch);
            }
        }
        let parsed: Vec<Option<ttf_parser::Face<'_>>> = self
            .faces
            .iter()
            .map(|(map, index)| ttf_parser::Face::parse(map, *index).ok())
            .collect();
        let draw = draw.as_mut().unwrap();
        for ch in text.chars() {
            if ch == '\n' {
                max = max.max(cx);
                cx = x;
                cy += line_height;
                continue;
            }
            let Some(info) = self.glyph_cache.get(&ch).copied().flatten() else {
                cx += size * 0.6;
                continue;
            };
            let scale = size / f32::from(info.units_per_em);
            let advance = f32::from(info.advance_units) * scale;
            if cx > x && cx + advance > x + wrap {
                max = max.max(cx);
                cx = x;
                cy += line_height;
            }
            if let Some(Some(face)) = parsed.get(info.face_idx as usize) {
                let mut outline = Outline(PathBuilder::new());
                if face
                    .outline_glyph(ttf_parser::GlyphId(info.glyph_id), &mut outline)
                    .is_some()
                    && let Some(path) = outline.0.finish()
                {
                    let baseline = cy + f32::from(info.ascender) * scale;
                    if let Some(path) =
                        path.transform(Transform::from_row(scale, 0.0, 0.0, -scale, cx, baseline))
                    {
                        draw(&path);
                    }
                }
            }
            cx += advance;
        }
        (max.max(cx) - x, cy - y + line_height, cx - x, cy - y)
    }
}
struct Outline(PathBuilder);
impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y)
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y)
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y)
    }
    fn close(&mut self) {
        self.0.close()
    }
}

fn fc_match(pattern: &str) -> Option<FontMatch> {
    static FC_MATCH_CACHE: OnceLock<Mutex<HashMap<String, Option<FontMatch>>>> = OnceLock::new();
    const MAX_ENTRIES: usize = 256;
    let cache = FC_MATCH_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(pattern)
    {
        return hit.clone();
    }
    let result = Command::new("fc-match")
        .args(["-f", "%{index}\n%{family}\n%{file}", pattern])
        .output()
        .ok()
        .filter(|r| r.status.success())
        .and_then(|output| parse_fc_match(&String::from_utf8_lossy(&output.stdout)));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_ENTRIES {
            guard.clear();
        }
        guard.insert(pattern.to_owned(), result.clone());
    }
    result
}

fn parse_fc_match(output: &str) -> Option<FontMatch> {
    let mut parts = output.splitn(3, '\n');
    let raw_index: u32 = parts.next()?.trim().parse().ok()?;
    let family = parts.next()?.trim().to_owned();
    let path_str = parts.next()?.trim();
    if path_str.is_empty() {
        return None;
    }
    Some(FontMatch {
        path: PathBuf::from(path_str),
        // fontconfig 将可变字体命名实例编码在 %{index} 高 16 位；ttf-parser 只需低 16 位 TTC 索引。
        index: raw_index & 0xFFFF,
        family,
    })
}

fn cjk_lang() -> &'static str {
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()));
    cjk_lang_from_locale(locale.as_deref())
}

fn cjk_lang_from_locale(locale: Option<&str>) -> &'static str {
    let Some(raw) = locale else {
        return "zh-cn";
    };
    let base = raw
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    if base.starts_with("zh-hk") || base.starts_with("zh-mo") {
        "zh-hk"
    } else if base.starts_with("zh-tw") || base.starts_with("zh-hant") {
        "zh-tw"
    } else if base == "ja" || base.starts_with("ja-") {
        "ja"
    } else if base == "ko" || base.starts_with("ko-") {
        "ko"
    } else {
        "zh-cn"
    }
}

fn is_cjk_han_or_punct(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2E80..=0x2EFF
            | 0x2F00..=0x2FDF
            | 0x3000..=0x303F
            | 0x31C0..=0x31EF
            | 0x3200..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE1F
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x20000..=0x3FFFF
    )
}

fn fallback_lang(ch: char) -> Option<&'static str> {
    if is_cjk_han_or_punct(ch) {
        Some(cjk_lang())
    } else if matches!(ch as u32, 0x3040..=0x30FF | 0x31F0..=0x31FF) {
        Some("ja")
    } else if matches!(ch as u32, 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF) {
        Some("ko")
    } else {
        None
    }
}

fn family_region(family: &str) -> Option<&'static str> {
    const ZH_CN_PREFIXES: &[&str] = &[
        "microsoft yahei",
        "simhei",
        "simsun",
        "nsimsun",
        "fangsong",
        "kaiti",
        "wenquanyi",
        "ar pl sungtil gb",
        "ar pl kaitim gb",
        "hiragino sans gb",
    ];
    const ZH_TW_PREFIXES: &[&str] = &[
        "microsoft jhenghei",
        "pmingliu",
        "mingliu",
        "dfkai",
        "ar pl mingti2l big5",
        "ar pl kaitim big5",
        "cwtex",
        "hiragino sans cns",
    ];
    const JA_PREFIXES: &[&str] = &[
        "ms gothic",
        "ms pgothic",
        "ms ui gothic",
        "ms mincho",
        "ms pmincho",
        "yu gothic",
        "yu mincho",
        "meiryo",
        "vl gothic",
        "vl pgothic",
        "ipagothic",
        "ipapgothic",
        "ipamincho",
        "ipapmincho",
        "ipaexgothic",
        "ipaexmincho",
        "takaogothic",
        "takaopgothic",
        "sazanami",
        "kochi gothic",
        "kochi mincho",
        "umeplus",
        "droid sans japanese",
        "hiragino kaku",
        "hiragino maru",
        "hiragino mincho",
        "biz udgothic",
        "biz udp",
    ];
    const KO_PREFIXES: &[&str] = &[
        "nanumgothic",
        "nanummyeongjo",
        "nanumbarun",
        "malgun gothic",
        "apple sd gothic",
        "un dotum",
        "undotum",
        "baekmuk",
    ];

    for raw_name in family.split(',') {
        let name = raw_name.trim().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let short_token_font = name.contains("source han") || name.contains("sarasa");
        for word in name.split(|c: char| c.is_ascii_whitespace() || c == '-' || c == '_') {
            match word {
                "sc" | "cn" => return Some("zh-cn"),
                "tc" | "tw" => return Some("zh-tw"),
                "hk" | "hc" => return Some("zh-hk"),
                "jp" => return Some("ja"),
                "kr" => return Some("ko"),
                "j" if short_token_font => return Some("ja"),
                "k" if short_token_font => return Some("ko"),
                "cl" if short_token_font => return Some("zh-tw"),
                _ => {}
            }
        }
        if ZH_CN_PREFIXES.iter().any(|p| name.starts_with(p)) {
            return Some("zh-cn");
        }
        if ZH_TW_PREFIXES.iter().any(|p| name.starts_with(p)) {
            return Some("zh-tw");
        }
        if JA_PREFIXES.iter().any(|p| name.starts_with(p))
            || name == "hiragino sans"
            || name == "hiragino sans pron"
        {
            return Some("ja");
        }
        if KO_PREFIXES.iter().any(|p| name.starts_with(p)) {
            return Some("ko");
        }
    }
    None
}

fn is_wrong_region(family: &str, target_lang: &str) -> bool {
    family_region(family).is_some_and(|r| r != target_lang)
}

fn cjk_candidates(matched_family: &str, target_lang: &str) -> String {
    let mut list = Vec::new();
    let primary = matched_family.split(',').next().unwrap_or("").trim();
    if let Some((base, suffix)) = primary.rsplit_once(' ') {
        let upper = suffix.to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "JP" | "KR" | "TC" | "HK" | "SC" | "CN" | "TW" | "HC" | "J" | "K" | "CL"
        ) {
            let base_lower = base.to_ascii_lowercase();
            let target_suffixes: &[&str] = if base_lower.contains("source han") {
                match target_lang {
                    "zh-cn" => &["CN", "SC"],
                    "zh-tw" => &["TW", "TC"],
                    "zh-hk" => &["HK"],
                    "ja" => &["JP"],
                    "ko" => &["KR", "K"],
                    _ => &["CN", "SC"],
                }
            } else if base_lower.contains("sarasa") {
                match target_lang {
                    "zh-cn" => &["SC"],
                    "zh-tw" => &["TC", "CL"],
                    "zh-hk" => &["HC"],
                    "ja" => &["J", "JP"],
                    "ko" => &["K", "KR"],
                    _ => &["SC"],
                }
            } else if base_lower.contains("noto") {
                match target_lang {
                    "zh-cn" => &["SC"],
                    "zh-tw" => &["TC"],
                    "zh-hk" => &["HK"],
                    "ja" => &["JP"],
                    "ko" => &["KR"],
                    _ => &["SC"],
                }
            } else {
                match target_lang {
                    "zh-cn" => &["SC", "CN"],
                    "zh-tw" => &["TC", "TW"],
                    "zh-hk" => &["HK", "HC"],
                    "ja" => &["JP", "J"],
                    "ko" => &["KR", "K"],
                    _ => &["SC", "CN"],
                }
            };
            for sfx in target_suffixes {
                list.push(format!("{base} {sfx}"));
            }
        }
    }

    let curated = match target_lang {
        "zh-tw" => {
            "Noto Sans CJK TC,Noto Sans TC,Source Han Sans TW,Source Han Sans TC,PingFang TC,Sarasa UI TC,Sarasa Gothic TC,Microsoft JhengHei"
        }
        "zh-hk" => {
            "Noto Sans CJK HK,Noto Sans HK,Source Han Sans HK,PingFang HK,Sarasa UI HC,Sarasa Gothic HC"
        }
        "ja" => {
            "Noto Sans CJK JP,Noto Sans JP,Source Han Sans JP,Hiragino Sans,Yu Gothic,Meiryo,IPAPGothic,VL PGothic"
        }
        "ko" => {
            "Noto Sans CJK KR,Noto Sans KR,Source Han Sans K,Apple SD Gothic Neo,Malgun Gothic,NanumGothic"
        }
        _ => {
            "Noto Sans CJK SC,Noto Sans SC,Source Han Sans CN,Source Han Sans SC,HarmonyOS Sans SC,PingFang SC,Sarasa UI SC,Sarasa Gothic SC,WenQuanYi Micro Hei,WenQuanYi Zen Hei,Microsoft YaHei"
        }
    };
    for name in curated.split(',') {
        if !list.iter().any(|existing| existing == name) {
            list.push(name.to_owned());
        }
    }
    list.join(",")
}

fn resolve_cjk_match(matched: FontMatch, target_lang: &str, ch: Option<char>) -> FontMatch {
    if !is_wrong_region(&matched.family, target_lang) {
        return matched;
    }
    let candidates = cjk_candidates(&matched.family, target_lang);
    let mut pattern = format!("{candidates}:lang={target_lang}");
    if let Some(c) = ch {
        pattern.push_str(&format!(":charset={:x}", c as u32));
    }
    if let Some(alt) = fc_match(&pattern)
        && !is_wrong_region(&alt.family, target_lang)
    {
        return alt;
    }
    matched
}

fn expand_tilde(spec: &str) -> String {
    if let Some(rest) = spec.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty())
    {
        return PathBuf::from(home).join(rest).to_string_lossy().into_owned();
    }
    spec.to_owned()
}

fn escape_fc_family(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(ch, '\\' | ':' | '-' | ',') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn parse_family_pair(families: &str, langs: &str) -> Option<SystemFont> {
    let mut lang_iter = langs.split(',').map(|l| l.trim().to_ascii_lowercase());
    let mut pairs = Vec::new();
    for raw_name in families.split(',') {
        let lang = lang_iter.next().unwrap_or_default();
        let name = raw_name.trim();
        if !name.is_empty() {
            pairs.push((name.to_owned(), lang));
        }
    }
    if pairs.is_empty() {
        return None;
    }
    let family = pairs
        .iter()
        .find(|(_, lang)| lang == "en" || lang.starts_with("en-"))
        .map(|(name, _)| name.clone())
        .unwrap_or_else(|| pairs[0].0.clone());
    let zh_name = pairs
        .iter()
        .find(|(name, lang)| {
            matches!(lang.as_str(), "zh-cn" | "zh-sg" | "zh" | "zh-hans") && name != &family
        })
        .map(|(name, _)| name.clone());
    Some(SystemFont { family, zh_name })
}

fn parse_fc_list(output: &str) -> Vec<SystemFont> {
    let mut by_family: HashMap<String, Option<String>> = HashMap::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (families, langs) = trimmed.split_once('\t').unwrap_or((trimmed, ""));
        let Some(parsed) = parse_family_pair(families, langs) else {
            continue;
        };
        let entry = by_family.entry(parsed.family).or_insert(None);
        if entry.is_none() && parsed.zh_name.is_some() {
            *entry = parsed.zh_name;
        }
    }
    let mut fonts: Vec<SystemFont> = by_family
        .into_iter()
        .map(|(family, zh_name)| SystemFont { family, zh_name })
        .collect();
    fonts.sort_by(|a, b| {
        a.family
            .to_ascii_lowercase()
            .cmp(&b.family.to_ascii_lowercase())
            .then_with(|| a.family.cmp(&b.family))
    });
    fonts
}

fn run_fc_list(filter: Option<&str>) -> Vec<SystemFont> {
    let mut cmd = Command::new("fc-list");
    if let Some(pattern) = filter {
        cmd.arg(pattern);
    }
    cmd.args(["-f", "%{family}\\t%{familylang}\\n"]);
    let Ok(output) = cmd.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_fc_list(&String::from_utf8_lossy(&output.stdout))
}

pub fn list_en_fonts() -> Vec<SystemFont> {
    run_fc_list(Some(":lang=en"))
}

pub fn list_zh_fonts() -> Vec<SystemFont> {
    let mut fonts = run_fc_list(Some(":lang=zh"));
    fonts.sort_by(|a, b| {
        let rank = |f: &SystemFont| match family_region(&f.family) {
            Some("zh-cn") | None => 0u8,
            _ => 1u8,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| {
                a.family
                    .to_ascii_lowercase()
                    .cmp(&b.family.to_ascii_lowercase())
            })
            .then_with(|| a.family.cmp(&b.family))
    });
    fonts
}

pub fn list_all_fonts() -> Vec<SystemFont> {
    run_fc_list(None)
}

pub fn default_en_family() -> Option<String> {
    let output = Command::new("fc-match")
        .args(["-f", "%{family}\\t%{familylang}", "sans-serif:lang=en"])
        .output()
        .ok()
        .filter(|r| r.status.success())?;
    let line = String::from_utf8_lossy(&output.stdout);
    let (families, langs) = line.trim().split_once('\t').unwrap_or((line.trim(), ""));
    parse_family_pair(families, langs).map(|f| f.family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fc_match_and_masks_variable_instance_bits() {
        assert_eq!(
            parse_fc_match("2\nNoto Sans CJK SC\n/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
            Some(FontMatch {
                path: PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
                index: 2,
                family: "Noto Sans CJK SC".into(),
            })
        );
        assert_eq!(
            parse_fc_match("65536\nAdwaita Sans\n/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf\n"),
            Some(FontMatch {
                path: PathBuf::from("/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf"),
                index: 0,
                family: "Adwaita Sans".into(),
            })
        );
        assert_eq!(
            parse_fc_match("65538\nSome Variable TTC\n/tmp/var.ttc"),
            Some(FontMatch {
                path: PathBuf::from("/tmp/var.ttc"),
                index: 2,
                family: "Some Variable TTC".into(),
            })
        );
        assert_eq!(parse_fc_match(""), None);
        assert_eq!(parse_fc_match("0\nNoto Sans\n"), None);
        assert_eq!(parse_fc_match("bad\nNoto Sans\n/tmp/a.ttf"), None);
    }

    #[test]
    fn maps_locale_to_cjk_lang() {
        assert_eq!(cjk_lang_from_locale(None), "zh-cn");
        assert_eq!(cjk_lang_from_locale(Some("C")), "zh-cn");
        assert_eq!(cjk_lang_from_locale(Some("en_US.UTF-8")), "zh-cn");
        assert_eq!(cjk_lang_from_locale(Some("zh_CN.UTF-8")), "zh-cn");
        assert_eq!(cjk_lang_from_locale(Some("zh_SG.UTF-8")), "zh-cn");
        assert_eq!(cjk_lang_from_locale(Some("zh_TW.UTF-8")), "zh-tw");
        assert_eq!(cjk_lang_from_locale(Some("zh_Hant")), "zh-tw");
        assert_eq!(cjk_lang_from_locale(Some("zh_HK.UTF-8")), "zh-hk");
        assert_eq!(cjk_lang_from_locale(Some("ja_JP.UTF-8")), "ja");
        assert_eq!(cjk_lang_from_locale(Some("ko_KR.UTF-8")), "ko");
    }

    #[test]
    fn detects_cjk_han_punct_and_fallback_lang() {
        assert!(is_cjk_han_or_punct('复'));
        assert!(is_cjk_han_or_punct('（'));
        assert!(is_cjk_han_or_punct('，'));
        assert!(!is_cjk_han_or_punct('A'));
        assert!(!is_cjk_han_or_punct('あ'));

        assert!(fallback_lang('复').is_some());
        assert!(fallback_lang('。').is_some());
        assert_eq!(fallback_lang('あ'), Some("ja"));
        assert_eq!(fallback_lang('ア'), Some("ja"));
        assert_eq!(fallback_lang('한'), Some("ko"));
        assert_eq!(fallback_lang('C'), None);
    }

    #[test]
    fn detects_family_region_and_wrong_region() {
        assert_eq!(family_region("Noto Sans CJK SC"), Some("zh-cn"));
        assert_eq!(family_region("Noto Sans CJK KR,Noto Sans CJK KR Medium"), Some("ko"));
        assert_eq!(family_region("Noto Serif CJK JP"), Some("ja"));
        assert_eq!(family_region("Source Han Sans JP"), Some("ja"));
        assert_eq!(family_region("Source Han Sans K"), Some("ko"));
        assert_eq!(family_region("Sarasa UI CL"), Some("zh-tw"));
        assert_eq!(family_region("文泉驿正黑,WenQuanYi Zen Hei,文泉驛正黑"), Some("zh-cn"));
        assert_eq!(family_region("VL Gothic"), Some("ja"));
        assert_eq!(family_region("Microsoft JhengHei"), Some("zh-tw"));
        assert_eq!(family_region("Microsoft YaHei"), Some("zh-cn"));
        assert_eq!(family_region("Hiragino Sans"), Some("ja"));
        assert_eq!(family_region("Hiragino Sans GB"), Some("zh-cn"));
        assert_eq!(family_region("MiSans"), None);
        assert_eq!(family_region("Noto Sans"), None);

        assert!(is_wrong_region("Noto Sans CJK KR", "zh-cn"));
        assert!(is_wrong_region("Noto Sans CJK JP", "zh-cn"));
        assert!(is_wrong_region("Microsoft JhengHei", "zh-cn"));
        assert!(!is_wrong_region("Noto Sans CJK SC", "zh-cn"));
        assert!(!is_wrong_region("WenQuanYi Zen Hei", "zh-cn"));
        assert!(!is_wrong_region("MiSans", "zh-cn"));
        assert!(!is_wrong_region("Noto Sans", "zh-cn"));
    }

    #[test]
    fn builds_sibling_first_cjk_candidates() {
        let noto = cjk_candidates("Noto Sans CJK KR", "zh-cn");
        assert!(noto.starts_with("Noto Sans CJK SC,"));

        let source_han = cjk_candidates("Source Han Sans JP", "zh-cn");
        assert!(source_han.starts_with("Source Han Sans CN,Source Han Sans SC,"));

        let sarasa = cjk_candidates("Sarasa UI J", "zh-cn");
        assert!(sarasa.starts_with("Sarasa UI SC,"));
    }

    #[test]
    fn resolves_noto_cjk_kr_to_sc_and_measures_without_duplicate_faces() {
        let noto = PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc");
        if noto.is_file() {
            let simulated = FontMatch {
                path: noto.clone(),
                index: 1,
                family: "Noto Sans CJK KR".into(),
            };
            let resolved = resolve_cjk_match(simulated, "zh-cn", Some('复'));
            assert_eq!(resolved.path, noto);
            assert_eq!(resolved.index, 2);
            assert_eq!(resolved.family, "Noto Sans CJK SC");
        }

        let mut fonts = Fonts::new();
        let (w, h, _, _) = fonts.measure("复制到剪贴板 (Ctrl+C)", 12.0, f32::INFINITY);
        assert!(w > 0.0 && h > 0.0);
        let mut unique = fonts.loaded.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), fonts.loaded.len());
    }

    #[test]
    fn parses_family_pair_and_deduplicates_fc_list() {
        assert_eq!(
            parse_family_pair("Noto Sans CJK SC,Noto Sans CJK SC Black", "en,en"),
            Some(SystemFont {
                family: "Noto Sans CJK SC".into(),
                zh_name: None,
            })
        );
        assert_eq!(
            parse_family_pair("文泉驿正黑,WenQuanYi Zen Hei,文泉驛正黑", "zh-cn,en,zh-tw"),
            Some(SystemFont {
                family: "WenQuanYi Zen Hei".into(),
                zh_name: Some("文泉驿正黑".into()),
            })
        );

        let parsed = parse_fc_list(
            "Noto Sans CJK SC,Noto Sans CJK SC Bold\ten,en\n\
             Noto Sans CJK SC\ten\n\
             文泉驿正黑,WenQuanYi Zen Hei\tzh-cn,en\n\
             WenQuanYi Zen Hei\ten\n",
        );
        assert_eq!(
            parsed,
            vec![
                SystemFont {
                    family: "Noto Sans CJK SC".into(),
                    zh_name: None,
                },
                SystemFont {
                    family: "WenQuanYi Zen Hei".into(),
                    zh_name: Some("文泉驿正黑".into()),
                },
            ]
        );
    }

    #[test]
    fn escapes_fontconfig_family_delimiters() {
        assert_eq!(escape_fc_family("DejaVu Sans"), "DejaVu Sans");
        assert_eq!(escape_fc_family("Sarasa-UI\\SC:1,2"), "Sarasa\\-UI\\\\SC\\:1\\,2");
    }

    #[test]
    fn dual_font_config_routes_en_and_zh_separately() {
        let mut fonts = Fonts::from_config(FontConfig {
            en: Some("DejaVu Sans".into()),
            zh: Some("Noto Serif CJK SC".into()),
        });
        let zh_idx = fonts.face_for('复').unwrap();
        let en_idx = fonts.face_for('C').unwrap();
        if Path::new("/usr/share/fonts/noto-cjk/NotoSerifCJK-Regular.ttc").is_file()
            && Path::new("/usr/share/fonts/TTF/DejaVuSans.ttf").is_file()
        {
            assert_ne!(zh_idx, en_idx);
            assert!(fonts.loaded[zh_idx].0.ends_with("NotoSerifCJK-Regular.ttc"));
            assert_eq!(fonts.loaded[zh_idx].1, 2);
            assert!(fonts.loaded[en_idx].0.ends_with("DejaVuSans.ttf"));
        }
    }

    #[test]
    fn lists_global_linux_fonts() {
        assert!(!list_en_fonts().is_empty());
        assert!(!list_zh_fonts().is_empty());
        assert!(!list_all_fonts().is_empty());
    }

    #[test]
    fn cached_measure_and_text_layout_match() {
        let mut fonts = Fonts::new();
        let sample = "Babry 截图 OCR 排版测试\nLine 2: 1234567890 中文混排";
        let m1 = fonts.measure(sample, 13.0, 140.0);
        let m2 = fonts.measure(sample, 13.0, 140.0);
        let mut paths = 0usize;
        let t = fonts.text(sample, 0.0, 0.0, 13.0, 140.0, |_| paths += 1);
        assert_eq!(m1, m2);
        assert_eq!((m1.0, m1.1), t);
        assert!(paths > 0);
    }
}

//! 只写 UI 实际改动的键。用编辑型 TOML 保留注释、未知配置及图形工具的继承规则。
pub use babry::config::{
    Appearance, FontConfig, ImageFormat, MAX_RENDER_PIXELS, MIN_RENDER_PIXELS, OcrMirrors,
    RenderPixels,
};
use babry::config::{self, NiriConfig, OcrAfterCopy, ToolSizeConfig, ToolsConfig};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, Item, Table, Value};

/// 列表与截图端的工具一一对应；不把继承得到的值误写成显式覆盖。
macro_rules! tools {
    ($(($field:ident, $title:literal, $mark:ident)),+ $(,)?) => {
        pub const NAMES: &[(&str, &str)] = &[$((stringify!($field), $title)),+];
        // 关联参数和对应的原生样张。强度用固定区域展示，避免被当前笔径限制。
        pub fn preview(tools: &ToolsConfig, key: &str) -> (u8, u32) {
            match key {
                $(stringify!($field) => (babry::marks::$mark, tools.$field.default),)+
                _ => unreachable!("内部工具名"),
            }
        }
        pub fn range<'a>(tools: &'a mut ToolsConfig, key: &str) -> &'a mut ToolSizeConfig {
            match key { $(stringify!($field) => &mut tools.$field,)+ _ => unreachable!("内部工具名") }
        }
    };
}
tools!(
    (pen, "画笔", PEN),
    (highlighter, "荧光笔", HIGHLIGHTER),
    (rectangle, "矩形", RECTANGLE),
    (square, "方形", SQUARE),
    (circle, "圆形", CIRCLE),
    (line, "直线", LINE),
    (arrow, "箭头", ARROW),
    (text, "文字", TEXT),
    (number, "序号", NUMBER),
    (mosaic, "马赛克", MOSAIC),
    (mosaic_strength, "马赛克块", MOSAIC_RECT),
    (blur, "模糊", BLUR),
    (blur_strength, "模糊度", BLUR_RECT),
    (eraser, "橡皮擦", ERASER)
);

/// 设置页「按日期分类保存」不单独存开关状态：只看 save_dir 尾部是否带日期
/// 占位符段。开/关与改格式都直接改写 save_dir，配置文件仍是唯一事实来源，
/// 手改配置写了占位符时设置页也能正确显示为开启。
pub const DATE_FORMAT_PRESETS: [(&str, &str); 3] =
    [("按天", "%Y-%m-%d"), ("按月", "%Y-%m"), ("年/月", "%Y/%m")];
pub const DEFAULT_DATE_FORMAT: &str = "%Y-%m-%d";
const DATE_PLACEHOLDERS: [char; 7] = ['Y', 'y', 'm', 'd', 'H', 'M', 'S'];

/// 一段路径是否纯由日期占位符与分隔符组成，如 `%Y-%m-%d`、`%Y`。
fn is_date_segment(segment: &str) -> bool {
    let mut chars = segment.chars();
    let mut found = false;
    while let Some(c) = chars.next() {
        match c {
            '%' => match chars.next() {
                Some(p) if DATE_PLACEHOLDERS.contains(&p) => found = true,
                Some('%') => {}
                _ => return false,
            },
            '-' | '_' | '.' | ' ' => {}
            c if c.is_ascii_digit() => {}
            _ => return false,
        }
    }
    found
}

/// 把 save_dir 拆成基础目录与尾部的日期格式（可跨多段，如 `%Y/%m`）。
pub fn split_date_format(dir: &str) -> (&str, Option<&str>) {
    let trimmed = dir.trim_end_matches('/');
    let mut base_end = trimmed.len();
    let mut format_start = None;
    for (start, segment) in trimmed
        .split('/')
        .scan(0usize, |pos, segment| {
            let start = *pos;
            *pos += segment.len() + 1;
            Some((start, segment))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if segment.is_empty() || !is_date_segment(segment) {
            break;
        }
        format_start = Some(start);
        base_end = start.saturating_sub(1);
    }
    match format_start {
        Some(start) => (&trimmed[..base_end], Some(&trimmed[start..])),
        None => (trimmed, None),
    }
}

/// 当前 save_dir 带的日期格式；没带（开关关）时为 None。
pub fn date_format(dir: Option<&str>) -> Option<&str> {
    dir.and_then(|dir| split_date_format(dir).1)
}

/// 把日期格式套到 save_dir 上：Some 追加/替换尾部格式段，None 去掉。
/// 基础目录未设置时开启分类会落到 ~/Pictures，与默认保存位置一致。
pub fn apply_date_format(dir: Option<&str>, format: Option<&str>) -> Option<String> {
    let base = dir.map(|dir| split_date_format(dir).0).unwrap_or("");
    match format {
        Some(format) => {
            let base = if base.is_empty() { "~/Pictures" } else { base };
            Some(format!("{base}/{format}"))
        }
        None if base.is_empty() => None,
        None => Some(base.to_owned()),
    }
}

/// 自定义格式校验：须含至少一个日期占位符，只能用占位符与分隔符，
/// 这样写回 save_dir 后设置页还能识别出来。
pub fn validate_date_format(format: &str) -> Result<String, String> {
    let format = format.trim().trim_matches('/');
    if format.is_empty()
        || format.split('/').any(|segment| !is_date_segment(segment))
    {
        return Err(
            "日期格式须由 %Y %y %m %d %H %M %S 与 - _ . / 组成，如 %Y-%m-%d".into(),
        );
    }
    Ok(format.to_owned())
}

/// 读取 `[gui].appearance` 配置；缺失时默认为跟随系统。
fn read_appearance(doc: &DocumentMut) -> Result<Appearance, String> {
    let Some(gui) = doc.get("gui") else {
        return Ok(Appearance::System);
    };
    let table = gui.as_table_like().ok_or("[gui] 必须是配置表")?;
    match table.get("appearance") {
        None => Ok(Appearance::System),
        Some(item) => item
            .as_str()
            .ok_or_else(|| "gui.appearance 必须为 system、light 或 dark".to_string())
            .and_then(Appearance::parse),
    }
}

/// 读取 `[gui].render_pixels` 配置；缺失时默认为 `Auto`。
fn read_render_pixels(doc: &DocumentMut) -> Result<RenderPixels, String> {
    let Some(gui) = doc.get("gui") else {
        return Ok(RenderPixels::Auto);
    };
    let table = gui.as_table_like().ok_or("[gui] 必须是配置表")?;
    match table.get("render_pixels") {
        None => Ok(RenderPixels::Auto),
        Some(item) => {
            if let Some(s) = item.as_str() {
                RenderPixels::parse_str(s)
            } else if let Some(n) = item.as_integer() {
                if n < 0 {
                    Err(format!(
                        "gui.render_pixels 必须在 {MIN_RENDER_PIXELS}..={MAX_RENDER_PIXELS} 之间"
                    ))
                } else {
                    RenderPixels::from_u64(n as u64)
                }
            } else {
                Err("gui.render_pixels 必须为 \"auto\" 或 500000..=16777216 之间的整数".into())
            }
        }
    }
}

/// 读取 `[gui].theme` 配置；缺失时默认为 `"default"`。
fn read_theme(doc: &DocumentMut) -> Result<String, String> {
    let Some(gui) = doc.get("gui") else {
        return Ok("default".into());
    };
    let table = gui.as_table_like().ok_or("[gui] 必须是配置表")?;
    match table.get("theme") {
        None => Ok("default".into()),
        Some(item) => item
            .as_str()
            .ok_or_else(|| "gui.theme 必须是字符串".to_string())
            .and_then(config::validate_theme_id),
    }
}

/// 读取 `[font]` 配置；缺失时均为跟随系统。
fn read_font(doc: &DocumentMut) -> Result<FontConfig, String> {
    let Some(font) = doc.get("font") else {
        return Ok(FontConfig::default());
    };
    let table = font.as_table_like().ok_or("[font] 必须是配置表")?;
    let parse_entry = |key: &str| -> Result<Option<String>, String> {
        let Some(item) = table.get(key) else {
            return Ok(None);
        };
        let raw = item
            .as_str()
            .ok_or_else(|| format!("font.{key} 必须是字符串"))?;
        if raw.contains('\n') || raw.contains('\r') {
            return Err(format!("font.{key} 不能包含换行符"));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_owned()))
        }
    };
    Ok(FontConfig {
        en: parse_entry("en")?,
        zh: parse_entry("zh")?,
    })
}

/// 读取顶层 `save_format` 配置；缺失时默认为 `png`。
fn read_save_format(doc: &DocumentMut) -> Result<ImageFormat, String> {
    match doc.get("save_format") {
        None => Ok(ImageFormat::default()),
        Some(item) => item
            .as_str()
            .ok_or_else(|| "save_format 必须为 png、jxl 或 jpg".to_string())
            .and_then(ImageFormat::parse),
    }
}

#[derive(Clone, PartialEq)]
pub struct Values {
    pub appearance: Appearance,
    pub theme: String,
    pub render_pixels: RenderPixels,
    pub font: FontConfig,
    pub save_format: ImageFormat,
    pub dir: Option<String>,
    pub niri: NiriConfig,
    pub tools: ToolsConfig,
    pub catalog: crate::profiles::Catalog,
    pub timeout_ms: u64,
    pub autostart: bool,
    pub ocr_enabled: Option<bool>,
    pub after_copy: OcrAfterCopy,
    pub mirrors: OcrMirrors,
    pub translate_catalog: crate::translate_profiles::TranslateCatalog,
    pub translate_enabled: Option<bool>,
    pub translate_auto: bool,
    pub translate_autostart: bool,
    pub translate_timeout_ms: u64,
    pub translate_target_lang: String,
    pub translate_mirrors: OcrMirrors,
}

impl Values {
    pub fn remove_ocr(&mut self, index: usize) {
        if self.catalog.active == Some(index) {
            self.ocr_enabled = Some(false);
            if self.translate_catalog.active.is_some() {
                self.translate_enabled = Some(false);
            }
        }
        self.catalog.remove(index);
    }

    pub fn remove_translate(&mut self, index: usize) {
        if self.translate_catalog.active == Some(index) {
            self.translate_enabled = Some(false);
        }
        self.translate_catalog.remove(index);
    }
}

pub struct Settings {
    pub path: PathBuf,
    source: Option<String>,
    original: Values,
    pub worker: Option<babry::ocr_worker::Worker>,
    pub translate_worker: Option<babry::translate_worker::Worker>,
    pub draft: Values,
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法读取 {}: {e}", path.display())),
    }
}

impl Settings {
    pub fn load(path: PathBuf) -> Result<Self, String> {
        let source = read(&path)?;
        let doc = source
            .as_deref()
            .unwrap_or("")
            .parse::<DocumentMut>()
            .map_err(|e| e.to_string())?;
        let (niri, tools, ocr, translate) = config::validate_file_with_translate(&path)?;
        let translate_catalog = crate::translate_profiles::TranslateCatalog::read(&doc)?;
        let original = Values {
            appearance: read_appearance(&doc)?,
            theme: read_theme(&doc)?,
            render_pixels: read_render_pixels(&doc)?,
            font: read_font(&doc)?,
            save_format: read_save_format(&doc)?,
            dir: doc
                .get("save_dir")
                .and_then(Item::as_str)
                .map(str::to_owned),
            niri,
            tools,
            catalog: crate::profiles::Catalog::read(&doc)?,
            timeout_ms: ocr.timeout_ms,
            autostart: ocr.autostart,
            ocr_enabled: ocr.enabled,
            after_copy: ocr.after_copy,
            mirrors: ocr.mirrors.clone(),
            translate_catalog,
            translate_enabled: translate.enabled,
            translate_auto: translate.auto_translate,
            translate_autostart: translate.autostart,
            translate_timeout_ms: translate.timeout_ms,
            translate_target_lang: translate.target_lang.clone(),
            translate_mirrors: translate.mirrors.clone(),
        };
        let tr_worker = babry::translate_worker::Worker::configured(&translate)
            .filter(babry::translate_worker::Worker::supports_daemon);
        Ok(Self {
            path,
            source,
            draft: original.clone(),
            original,
            worker: babry::ocr_worker::Worker::configured(&ocr),
            translate_worker: tr_worker,
        })
    }
    pub fn active_worker(&self) -> Option<babry::ocr_worker::Worker> {
        self.worker.clone().filter(|_| {
            self.original.ocr_enabled != Some(false) && self.original.catalog.active.is_some()
        })
    }
    pub fn ocr_enabled_in_draft(&self) -> bool {
        self.draft.catalog.active.is_some() && self.draft.ocr_enabled != Some(false)
    }
    pub fn ocr_enabled_saved(&self) -> bool {
        self.original.catalog.active.is_some() && self.original.ocr_enabled != Some(false)
    }
    pub fn active_translate_worker(&self) -> Option<babry::translate_worker::Worker> {
        self.translate_worker.clone().filter(|_| {
            self.ocr_enabled_saved()
                && self.original.translate_enabled != Some(false)
                && self.original.translate_catalog.active.is_some()
        })
    }
    pub fn dirty(&self) -> bool {
        self.draft != self.original
    }
    pub fn revert(&mut self) {
        self.draft = self.original.clone();
    }
    pub fn worker_pending(&self) -> bool {
        self.original.catalog.selected() != self.draft.catalog.selected()
            || self.original.ocr_enabled != self.draft.ocr_enabled
    }
    pub fn translate_worker_pending(&self) -> bool {
        self.original.translate_catalog.selected() != self.draft.translate_catalog.selected()
            || self.original.translate_enabled != self.draft.translate_enabled
            || self.ocr_enabled_saved() != self.ocr_enabled_in_draft()
    }
    pub fn autostart(&self) -> bool {
        self.original.autostart
    }
    pub fn translate_autostart(&self) -> bool {
        self.original.translate_autostart
    }
    pub fn save(&mut self) -> Result<(), String> {
        if !self.dirty() {
            return Ok(());
        }
        // 不把用户通过点文件管理器管理的符号链接替换成普通文件。
        let target = match fs::symlink_metadata(&self.path) {
            Ok(m) if m.is_symlink() => {
                return Err("配置文件是符号链接；为避免覆盖链接，请在其源文件中修改".into());
            }
            Ok(_) => &self.path,
            Err(e) if e.kind() == ErrorKind::NotFound => &self.path,
            Err(e) => return Err(e.to_string()),
        };
        let parent = target.parent().ok_or("配置缺少父目录")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut doc = self
            .source
            .as_deref()
            .unwrap_or("")
            .parse::<DocumentMut>()
            .map_err(|e| e.to_string())?;
        let a = &self.original;
        let b = &self.draft;
        if b.appearance != a.appearance {
            set(
                &mut doc,
                &["gui"],
                "appearance",
                Value::from(b.appearance.key()),
            )?;
        }
        if b.theme != a.theme {
            set(&mut doc, &["gui"], "theme", Value::from(b.theme.as_str()))?;
        }
        if b.render_pixels != a.render_pixels {
            set(
                &mut doc,
                &["gui"],
                "render_pixels",
                match b.render_pixels {
                    RenderPixels::Auto => Value::from("auto"),
                    RenderPixels::Manual(n) => Value::from(n as i64),
                },
            )?;
        }
        for (key, before, after) in [
            ("en", &a.font.en, &b.font.en),
            ("zh", &a.font.zh, &b.font.zh),
        ] {
            if after != before {
                match after {
                    Some(name) => set(&mut doc, &["font"], key, Value::from(name.as_str()))?,
                    None => {
                        if let Some(table) = doc.get_mut("font").and_then(Item::as_table_like_mut) {
                            table.remove(key);
                            if table.is_empty() {
                                doc.remove("font");
                            }
                        }
                    }
                }
            }
        }
        if b.save_format != a.save_format {
            set(&mut doc, &[], "save_format", Value::from(b.save_format.key()))?;
        }
        if b.dir != a.dir {
            match &b.dir {
                Some(dir) => set(&mut doc, &[], "save_dir", Value::from(dir.as_str()))?,
                None => {
                    doc.remove("save_dir");
                }
            }
        }
        if b.niri.include_border != a.niri.include_border {
            set(
                &mut doc,
                &["niri"],
                "include_border",
                Value::from(b.niri.include_border),
            )?;
        }
        if b.niri.border_width != a.niri.border_width {
            use config::NiriBorderWidth::*;
            set(
                &mut doc,
                &["niri"],
                "border_width",
                match b.niri.border_width {
                    Auto => Value::from("auto"),
                    LogicalPx(n) => Value::from(n),
                },
            )?;
        }
        if b.catalog != a.catalog {
            b.catalog.patch(&a.catalog, &mut doc)?;
        }
        if b.translate_catalog != a.translate_catalog {
            b.translate_catalog.patch(&a.translate_catalog, &mut doc)?;
        }
        if b.translate_enabled != a.translate_enabled
            && let Some(on) = b.translate_enabled
        {
            set(&mut doc, &["translate"], "enabled", Value::from(on))?;
        }
        if b.translate_auto != a.translate_auto {
            set(
                &mut doc,
                &["translate"],
                "auto_translate",
                Value::from(b.translate_auto),
            )?;
        }
        if b.translate_autostart != a.translate_autostart {
            set(
                &mut doc,
                &["translate"],
                "autostart",
                Value::from(b.translate_autostart),
            )?;
        }
        if b.translate_timeout_ms != a.translate_timeout_ms {
            set(
                &mut doc,
                &["translate"],
                "timeout_ms",
                Value::from(b.translate_timeout_ms as i64),
            )?;
        }
        if b.translate_target_lang != a.translate_target_lang {
            set(
                &mut doc,
                &["translate"],
                "target_lang",
                Value::from(b.translate_target_lang.as_str()),
            )?;
        }
        for (key, before, after) in [
            ("pip_mirror", &a.translate_mirrors.pip, &b.translate_mirrors.pip),
            ("hf_mirror", &a.translate_mirrors.hf, &b.translate_mirrors.hf),
        ] {
            if after != before {
                match after {
                    Some(url) => set(&mut doc, &["translate"], key, Value::from(url.as_str()))?,
                    None => {
                        if let Some(table) =
                            doc.get_mut("translate").and_then(Item::as_table_like_mut)
                        {
                            table.remove(key);
                            if table.is_empty() {
                                doc.remove("translate");
                            }
                        }
                    }
                }
            }
        }
        if b.autostart != a.autostart {
            set(&mut doc, &["ocr"], "autostart", Value::from(b.autostart))?;
            // 已有旧键时同步它，方便与 0.6.2 共用配置，同时保留注释。
            if doc.get("ocr").and_then(|o| o.get("background")).is_some() {
                set(&mut doc, &["ocr"], "background", Value::from(b.autostart))?;
            }
        }
        if b.timeout_ms != a.timeout_ms {
            set(
                &mut doc,
                &["ocr"],
                "timeout_ms",
                Value::from(b.timeout_ms as i64),
            )?;
        }
        if b.ocr_enabled != a.ocr_enabled
            && let Some(on) = b.ocr_enabled
        {
            set(&mut doc, &["ocr"], "enabled", Value::from(on))?;
        }
        if b.after_copy != a.after_copy {
            set(
                &mut doc,
                &["ocr"],
                "after_copy",
                Value::from(match b.after_copy {
                    OcrAfterCopy::Keep => "keep",
                    OcrAfterCopy::Close => "close",
                }),
            )?;
        }
        for (key, before, after) in [
            ("pip_mirror", &a.mirrors.pip, &b.mirrors.pip),
            ("pytorch_mirror", &a.mirrors.pytorch, &b.mirrors.pytorch),
            ("hf_mirror", &a.mirrors.hf, &b.mirrors.hf),
        ] {
            if after != before {
                match after {
                    Some(url) => set(&mut doc, &["ocr"], key, Value::from(url.as_str()))?,
                    None => {
                        if let Some(table) = doc.get_mut("ocr").and_then(Item::as_table_like_mut) {
                            table.remove(key);
                            if table.is_empty() {
                                doc.remove("ocr");
                            }
                        }
                    }
                }
            }
        }
        let (mut old, mut new) = (a.tools, b.tools);
        for &(key, _) in NAMES {
            let (before, after) = (range(&mut old, key), range(&mut new, key));
            for (field, a, b) in [
                ("min", before.min, after.min),
                ("max", before.max, after.max),
                ("default", before.default, after.default),
            ] {
                if a != b {
                    set(&mut doc, &["tools", key], field, Value::from(i64::from(b)))?;
                }
            }
        }
        let text = doc.to_string();
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        tmp.write_all(text.as_bytes())
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        let (_, _, ocr, translate) = config::validate_file_with_translate(tmp.path())?;
        if read(target)? != self.source {
            return Err("配置已被其他程序修改；请重新载入再编辑，未覆盖磁盘内容".into());
        }
        tmp.persist(target)
            .map_err(|e| format!("无法保存配置: {}", e.error))?;
        self.worker = babry::ocr_worker::Worker::configured(&ocr);
        self.translate_worker = babry::translate_worker::Worker::configured(&translate)
            .filter(babry::translate_worker::Worker::supports_daemon);
        self.source = Some(text);
        self.original = self.draft.clone();
        Ok(())
    }
}

pub(crate) fn set(
    doc: &mut DocumentMut,
    path: &[&str],
    key: &str,
    mut val: Value,
) -> Result<(), String> {
    let mut here = doc.as_item_mut();
    for &part in path {
        let inline = here.is_inline_table();
        let table = here
            .as_table_like_mut()
            .ok_or_else(|| format!("{part} 不是配置表"))?;
        if !table.contains_key(part) {
            table.insert(
                part,
                if inline {
                    Item::Value(Value::InlineTable(Default::default()))
                } else {
                    let mut t = Table::new();
                    t.set_implicit(true);
                    Item::Table(t)
                },
            );
        }
        here = table.get_mut(part).ok_or("无法更新配置表")?;
    }
    let table = here.as_table_like_mut().ok_or("无法更新配置表")?;
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        *val.decor_mut() = old.decor().clone();
        *old = val;
    } else {
        table.insert(key, Item::Value(val));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_patch_preserves_advanced_fields_comments_and_inheritance() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path,"# 旧设置\nother = 7\n[ocr]\ncommand = ['example', '{image}']\n[tools.shape]\ndefault = 8\n[tools.pen]\ndefault = 6 # keep me\n").unwrap();
        let mut prefs = Settings::load(path.clone()).unwrap();
        prefs.draft.tools.pen.default = 12;
        prefs.draft.after_copy = OcrAfterCopy::Close;
        prefs.draft.dir = Some("~/图片/Babry".into());
        prefs.draft.niri.include_border = false;
        prefs.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        for keep in [
            "# 旧设置",
            "other = 7",
            "['example', '{image}']",
            "12 # keep me",
        ] {
            assert!(text.contains(keep), "{text}");
        }
        assert!(!text.contains("rectangle"));
        let again = Settings::load(path).unwrap();
        assert_eq!(again.draft.tools.arrow.default, 8);
        assert_eq!(again.draft.tools.pen.default, 12);
        assert!(!again.draft.niri.include_border);
        assert_eq!(again.draft.after_copy, OcrAfterCopy::Close);
        assert_eq!(
            again.draft.catalog.selected().map(|p| p.kind()),
            Some("外部命令")
        );
    }
    #[test]
    fn autostart_is_editable_before_install_and_preserves_legacy_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut prefs = Settings::load(path.clone()).unwrap();
        assert!(prefs.draft.autostart);
        prefs.draft.autostart = false;
        prefs.revert();
        assert!(prefs.draft.autostart);
        assert!(!path.exists());
        prefs.draft.autostart = false;
        prefs.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("autostart = false"));
        assert!(!text.contains("background"));
        assert!(!config::validate_file(&path).unwrap().2.is_available());
        let legacy = "[ocr]\ncommand = 'read-image'\nbackground = false # previous choice\n";
        fs::write(&path, legacy).unwrap();
        let mut prefs = Settings::load(path.clone()).unwrap();
        assert!(!prefs.draft.autostart);
        prefs.draft.timeout_ms = 30_000;
        prefs.save().unwrap();
        assert!(fs::read_to_string(&path).unwrap().starts_with(legacy));
        prefs.draft.autostart = true;
        prefs.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("background = true # previous choice"));
        assert!(text.contains("autostart = true"));
        assert!(Settings::load(path).unwrap().draft.autostart);
    }
    #[test]
    fn custom_background_commands_follow_the_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(
            &path,
            r#"[ocr]
command = "local-reader {image}"
start_command = "systemctl --user start example-ocr"
kill_command = "systemctl --user stop example-ocr"
status_command = "systemctl --user is-active --quiet example-ocr"
"#,
        )
        .unwrap();
        let mut prefs = Settings::load(path.clone()).unwrap();
        let old = prefs.active_worker().unwrap();
        prefs.draft.autostart = false;
        assert!(!prefs.worker_pending());
        assert!(prefs.dirty());
        assert!(prefs.autostart());
        prefs.save().unwrap();
        assert!(!prefs.autostart());
        assert_eq!(prefs.active_worker().as_ref(), Some(&old));
        prefs.draft.catalog.edit(Some(3), "识别服务", "").unwrap();
        prefs.draft.catalog.active = Some(2);
        prefs.save().unwrap();
        assert!(config::validate_file(&path).unwrap().2.controls.is_none());
        let mut prefs = Settings::load(path.clone()).unwrap();
        prefs.draft.catalog.active = Some(3);
        prefs.save().unwrap();
        assert_eq!(prefs.active_worker(), Some(old));
        assert!(!prefs.autostart());
        assert!(!Settings::load(path.clone()).unwrap().draft.autostart);
        assert_eq!(
            Settings::load(path)
                .unwrap()
                .draft
                .catalog
                .selected()
                .unwrap()
                .name,
            "识别服务"
        );
    }
    #[test]
    fn ocr_profiles_switch_without_losing_socket_or_custom_commands() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path,"[ocr]\nsocket = './old.sock' # original path\nformat = 'text'\ninput = 'stdin'\nafter_copy='close'\n").unwrap();
        let mut prefs = Settings::load(path.clone()).unwrap();
        let c = &mut prefs.draft.catalog;
        assert_eq!(c.active, Some(3));
        c.edit(Some(3), "原服务", "").unwrap();
        c.edit(Some(0), "我的识别", "").unwrap();
        c.edit(None, "多语言", "my-tool {image}").unwrap();
        assert!(c.edit(None, "多语言", "echo").is_err());
        assert!(c.edit(None, " ", "echo").is_err());
        prefs.save().unwrap();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("# original path")
        );
        prefs.draft.catalog.active = Some(0);
        prefs.draft.timeout_ms = 30_000;
        prefs.save().unwrap();
        let cfg = config::validate_file(&path).unwrap().2;
        assert!(cfg.socket.is_none() && cfg.command.is_some());
        assert_eq!(cfg.format, config::OcrFormat::Json);
        assert_eq!(cfg.input, config::OcrInput::File);
        assert_eq!(cfg.timeout_ms, 30000);
        let mut next = Settings::load(path.clone()).unwrap();
        assert_eq!(next.draft.catalog.selected().unwrap().name, "我的识别");
        next.draft.catalog.active = Some(4);
        next.save().unwrap();
        let mut next = Settings::load(path.clone()).unwrap();
        assert_eq!(next.draft.catalog.selected().unwrap().name, "多语言");
        next.draft.catalog.active = Some(3);
        next.draft.catalog.remove(4);
        next.save().unwrap();
        let restored = config::validate_file(&path).unwrap().2;
        assert_eq!(restored.socket.unwrap(), dir.path().join("old.sock"));
        assert_eq!(restored.format, config::OcrFormat::Text);
        assert_eq!(restored.input, config::OcrInput::Stdin);
        assert_eq!(restored.after_copy, OcrAfterCopy::Close);
        assert!(restored.command.is_none());
        assert!(!fs::read_to_string(&path).unwrap().contains("my-tool"));
    }
    #[test]
    fn mobile_is_listed_and_keeps_its_own_command_after_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut prefs = Settings::load(path.clone()).unwrap();
        let catalog = &mut prefs.draft.catalog;
        let names: Vec<_> = catalog.entries.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["paddle-ocr-1.8", "PP-OCRv5 Mobile", "Tesseract"]);
        catalog.active = Some(1);
        prefs.draft.ocr_enabled = Some(true);
        prefs.save().unwrap();

        let reloaded = Settings::load(path.clone()).unwrap();
        assert_eq!(
            reloaded.draft.catalog.selected().unwrap().engine,
            Some(crate::installer::Engine::Mobile)
        );
        let config::OcrCommand::Args(args) =
            config::validate_file(&path).unwrap().2.command.unwrap()
        else {
            panic!("Mobile 应使用预设脚本");
        };
        assert!(args[0].ends_with("/ocr/pp-ocrv5-mobile/run.py"));
        assert_eq!(args[1], "{image}");
    }

    #[test]
    fn ocr_default_and_removal_preserve_other_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut prefs = Settings::load(path.clone()).unwrap();
        assert_eq!(prefs.draft.timeout_ms, 3000);
        assert_eq!(prefs.draft.catalog.entries[0].name, "paddle-ocr-1.8");
        assert_eq!(prefs.draft.catalog.active, None);
        prefs.draft.catalog.edit(None, "A", "echo abc").unwrap();
        prefs.draft.catalog.edit(None, "B", "echo def").unwrap();
        prefs.draft.catalog.active = Some(4);
        prefs.draft.catalog.remove(3);
        prefs.draft.ocr_enabled = Some(true);
        prefs.save().unwrap();
        let mut prefs = Settings::load(path.clone()).unwrap();
        assert_eq!(prefs.draft.catalog.selected().unwrap().name, "B");
        prefs.draft.remove_ocr(3);
        prefs.save().unwrap();
        let cfg = config::validate_file(&path).unwrap().2;
        assert!(!cfg.is_available());
        assert_eq!(Settings::load(path).unwrap().draft.catalog.entries.len(), 3);
    }
    #[test]
    fn appearance_is_optional_and_only_patched_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut s = Settings::load(path.clone()).unwrap();
        assert!(s.draft.appearance == Appearance::System);
        s.draft.appearance = Appearance::Light;
        s.revert();
        assert!(!path.exists());
        s.draft.appearance = Appearance::Dark;
        s.save().unwrap();
        assert!(Settings::load(path.clone()).unwrap().draft.appearance == Appearance::Dark);
        std::fs::write(&path, "[gui]\nappearance = 7\n").unwrap();
        assert!(Settings::load(path).is_err());
    }

    #[test]
    fn font_is_optional_and_only_patched_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut s = Settings::load(path.clone()).unwrap();
        assert_eq!(s.draft.font, FontConfig::default());
        s.draft.font.en = Some("DejaVu Sans".into());
        s.revert();
        assert!(!path.exists());

        s.draft.font.en = Some("DejaVu Sans".into());
        s.draft.font.zh = Some("Noto Sans CJK SC".into());
        s.save().unwrap();
        let loaded = Settings::load(path.clone()).unwrap();
        assert_eq!(loaded.draft.font.en.as_deref(), Some("DejaVu Sans"));
        assert_eq!(loaded.draft.font.zh.as_deref(), Some("Noto Sans CJK SC"));

        let mut s = loaded;
        s.draft.font.en = None;
        s.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("en ="), "{text}");
        assert!(text.contains("zh = \"Noto Sans CJK SC\""), "{text}");

        s.draft.font.zh = None;
        s.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("[font]"), "{text}");

        fs::write(&path, "[font]\nen = 7\n").unwrap();
        assert!(Settings::load(path).is_err());
    }

    #[test]
    fn ocr_mirrors_are_optional_and_patched_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[ocr]\ncommand = 'reader {image}'\n").unwrap();
        let mut s = Settings::load(path.clone()).unwrap();
        assert_eq!(s.draft.mirrors, OcrMirrors::default());

        s.draft.mirrors.pip = Some("https://pypi.tuna.tsinghua.edu.cn/simple".into());
        s.draft.mirrors.pytorch = Some("https://mirror.nju.edu.cn/pytorch/whl".into());
        s.draft.mirrors.hf = Some("https://hf-mirror.com".into());
        s.save().unwrap();

        let reloaded = Settings::load(path.clone()).unwrap();
        assert_eq!(
            reloaded.draft.mirrors.pip.as_deref(),
            Some("https://pypi.tuna.tsinghua.edu.cn/simple")
        );
        assert_eq!(
            reloaded.draft.mirrors.pytorch.as_deref(),
            Some("https://mirror.nju.edu.cn/pytorch/whl")
        );
        assert_eq!(
            reloaded.draft.mirrors.hf.as_deref(),
            Some("https://hf-mirror.com")
        );

        let mut s = reloaded;
        s.draft.mirrors = OcrMirrors::default();
        s.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("command = 'reader {image}'"), "{text}");
        assert!(!text.contains("pip_mirror"), "{text}");
        assert!(!text.contains("pytorch_mirror"), "{text}");
        assert!(!text.contains("hf_mirror"), "{text}");

        fs::write(&path, "[ocr]\npip_mirror = 'http://insecure.example'\n").unwrap();
        assert!(Settings::load(path).is_err());
    }
    #[test]
    fn validation_conflicts_and_cancel_leave_original_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let s = "tools = { pen = { max = 12 } }\n";
        fs::write(&path, s).unwrap();
        let mut p = Settings::load(path.clone()).unwrap();
        p.draft.tools.pen.default = 13;
        assert!(p.save().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), s);
        p.revert();
        assert!(!p.dirty());
        p.draft.tools.pen.default = 10;
        p.save().unwrap();
        assert_eq!(
            Settings::load(path.clone())
                .unwrap()
                .draft
                .tools
                .pen
                .default,
            10
        );
        fs::write(&path, "# external\n").unwrap();
        p.draft.tools.pen.default = 11;
        assert!(p.save().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "# external\n");
        fs::write(&path, "???").unwrap();
        assert!(Settings::load(path).is_err());
    }

    #[test]
    fn theme_is_validated_and_patched_only_when_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut s = Settings::load(path.clone()).unwrap();
        assert_eq!(s.draft.theme, "default");

        s.draft.theme = "flat-hud".into();
        s.save().unwrap();
        let reloaded = Settings::load(path.clone()).unwrap();
        assert_eq!(reloaded.draft.theme, "flat-hud");

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("theme = \"flat-hud\""), "{text}");

        fs::write(&path, "[gui]\ntheme = '../escape'\n").unwrap();
        assert!(Settings::load(path).is_err());
    }

    #[test]
    fn save_format_defaults_to_png_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut s = Settings::load(path.clone()).unwrap();
        assert_eq!(s.draft.save_format, ImageFormat::Png);

        s.draft.save_format = ImageFormat::Jxl;
        s.save().unwrap();
        let mut reloaded = Settings::load(path.clone()).unwrap();
        assert_eq!(reloaded.draft.save_format, ImageFormat::Jxl);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("save_format = \"jxl\""), "{text}");

        reloaded.draft.save_format = ImageFormat::Jpg;
        reloaded.save().unwrap();
        assert_eq!(
            Settings::load(path.clone()).unwrap().draft.save_format,
            ImageFormat::Jpg
        );

        fs::write(&path, "save_format = 'webp'\n").unwrap();
        assert!(Settings::load(path).is_err());
    }

    #[test]
    fn render_pixels_round_trips_and_preserves_comments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "# 保留注释\n[gui]\nappearance = 'light'\n").unwrap();

        let mut s = Settings::load(path.clone()).unwrap();
        assert_eq!(s.draft.render_pixels, RenderPixels::Auto);
        assert!(!s.dirty());

        s.draft.render_pixels = RenderPixels::Manual(4_000_000);
        s.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# 保留注释"), "{text}");
        assert!(text.contains("render_pixels = 4000000"), "{text}");

        let mut reloaded = Settings::load(path.clone()).unwrap();
        assert_eq!(
            reloaded.draft.render_pixels,
            RenderPixels::Manual(4_000_000)
        );
        reloaded.draft.render_pixels = RenderPixels::Auto;
        reloaded.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("render_pixels = \"auto\""), "{text}");
    }

    #[test]
    fn translate_timeout_mirrors_and_ocr_gate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut s = Settings::load(path.clone()).unwrap();
        assert_eq!(s.draft.translate_timeout_ms, 10_000);
        assert!(!s.ocr_enabled_in_draft());

        // 配置翻译超时与镜像，再清空镜像应移除空键。
        s.draft.translate_timeout_ms = 30_000;
        s.draft.translate_mirrors.pip = Some("https://pypi.tuna.tsinghua.edu.cn/simple".into());
        s.draft.translate_mirrors.hf = Some("https://hf-mirror.com".into());
        s.save().unwrap();

        let mut reloaded = Settings::load(path.clone()).unwrap();
        assert_eq!(reloaded.draft.translate_timeout_ms, 30_000);
        assert_eq!(
            reloaded.draft.translate_mirrors.pip.as_deref(),
            Some("https://pypi.tuna.tsinghua.edu.cn/simple")
        );
        assert_eq!(
            reloaded.draft.translate_mirrors.hf.as_deref(),
            Some("https://hf-mirror.com")
        );
        reloaded.draft.translate_mirrors.pip = None;
        reloaded.draft.translate_mirrors.hf = None;
        reloaded.save().unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("pip_mirror"), "{raw}");
        assert!(!raw.contains("hf_mirror"), "{raw}");

        // 同时配置 OCR 和翻译自定义命令后，关闭 OCR 应连带关闭 translate_enabled 并门控 active_translate_worker。
        fs::write(
            &path,
            r#"[ocr]
command = "echo ocr"
enabled = true

[translate]
command = "cat"
enabled = true
start_command = "true"
kill_command = "true"
"#,
        )
        .unwrap();
        let mut both = Settings::load(path.clone()).unwrap();
        assert!(both.ocr_enabled_saved());
        assert!(both.active_translate_worker().is_some());

        let ocr_idx = both.draft.catalog.active.unwrap();
        both.draft.remove_ocr(ocr_idx);
        assert!(!both.ocr_enabled_in_draft());
        assert_eq!(both.draft.translate_enabled, Some(false));
        assert!(both.translate_worker_pending());
        both.save().unwrap();
        assert!(!both.ocr_enabled_saved());
        assert!(both.active_translate_worker().is_none());
    }
    #[test]
    fn date_format_round_trips_through_save_dir() {
        assert_eq!(date_format(None), None);
        assert_eq!(date_format(Some("~/Pictures/Screenshots")), None);
        assert_eq!(
            date_format(Some("~/Pictures/Screenshots/%Y-%m-%d")),
            Some("%Y-%m-%d")
        );
        assert_eq!(date_format(Some("~/Shots/%Y/%m")), Some("%Y/%m"));
        // 目录名里带 % 但不是占位符段时不误判为开启。
        assert_eq!(date_format(Some("~/Shots/100%")), None);
        assert_eq!(date_format(Some("~/Shots/%Y-backup")), None);

        // 开：未设置基础目录时落到 ~/Pictures；已设置时追加格式段。
        assert_eq!(
            apply_date_format(None, Some(DEFAULT_DATE_FORMAT)).as_deref(),
            Some("~/Pictures/%Y-%m-%d")
        );
        assert_eq!(
            apply_date_format(Some("~/Shots"), Some("%Y/%m")).as_deref(),
            Some("~/Shots/%Y/%m")
        );
        // 换格式只替换尾部格式段，不叠加。
        assert_eq!(
            apply_date_format(Some("~/Shots/%Y-%m-%d"), Some("%Y-%m")).as_deref(),
            Some("~/Shots/%Y-%m")
        );
        // 关：去掉格式段，基础目录保留；本来就没设置则仍未设置。
        assert_eq!(
            apply_date_format(Some("~/Shots/%Y/%m"), None).as_deref(),
            Some("~/Shots")
        );
        assert_eq!(apply_date_format(None, None), None);
    }

    #[test]
    fn custom_date_format_is_validated() {
        assert_eq!(validate_date_format(" %Y_%m ").unwrap(), "%Y_%m");
        assert_eq!(validate_date_format("%Y/%m/%d").unwrap(), "%Y/%m/%d");
        assert!(validate_date_format("").is_err());
        assert!(validate_date_format("2026").is_err());
        assert!(validate_date_format("../%Y").is_err());
        assert!(validate_date_format("%Y年").is_err());
    }
}

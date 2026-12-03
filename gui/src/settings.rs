//! 只写 UI 实际改动的键。用编辑型 TOML 保留注释、未知配置及图形工具的继承规则。
use babry::config::{self, NiriConfig, OcrAfterCopy, ToolSizeConfig, ToolsConfig};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, Item, Table, Value};

/// 列表与截图端的工具一一对应；不把继承得到的值误写成显式覆盖。
macro_rules! tools {
    ($(($field:ident, $title:literal)),+ $(,)?) => {
        pub const NAMES: &[(&str, &str)] = &[$((stringify!($field), $title)),+];
        pub fn range<'a>(tools: &'a mut ToolsConfig, key: &str) -> &'a mut ToolSizeConfig {
            match key { $(stringify!($field) => &mut tools.$field,)+ _ => unreachable!("内部工具名") }
        }
    };
}
tools!(
    (pen, "画笔"),
    (highlighter, "荧光笔"),
    (rectangle, "矩形"),
    (square, "方形"),
    (circle, "圆形"),
    (line, "直线"),
    (arrow, "箭头"),
    (text, "文字"),
    (number, "序号"),
    (mosaic, "马赛克"),
    (blur, "模糊"),
    (blur_strength, "模糊度"),
    (eraser, "橡皮擦")
);

/// 仅影响工作台；截图编辑器和后台不初始化 GPUI。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    System,
    Light,
    Dark,
}
impl Appearance {
    fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
    fn read(doc: &DocumentMut) -> Result<Self, String> {
        let Some(gui) = doc.get("gui") else {
            return Ok(Self::System);
        };
        let table = gui.as_table_like().ok_or("[gui] 必须是配置表")?;
        match table.get("appearance").map(Item::as_str) {
            None | Some(Some("system")) => Ok(Self::System),
            Some(Some("light")) => Ok(Self::Light),
            Some(Some("dark")) => Ok(Self::Dark),
            _ => Err("gui.appearance 必须为 system、light 或 dark".into()),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Values {
    pub appearance: Appearance,
    pub dir: Option<String>,
    pub niri: NiriConfig,
    pub tools: ToolsConfig,
    pub ocr_enabled: Option<bool>,
    pub after_copy: OcrAfterCopy,
}

pub struct Settings {
    pub path: PathBuf,
    source: Option<String>,
    original: Values,
    pub draft: Values,
    pub ocr_backend: Option<&'static str>,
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
        let (niri, tools, ocr) = config::validate_file(&path)?;
        let original = Values {
            appearance: Appearance::read(&doc)?,
            dir: doc
                .get("save_dir")
                .and_then(Item::as_str)
                .map(str::to_owned),
            niri,
            tools,
            ocr_enabled: ocr.enabled,
            after_copy: ocr.after_copy,
        };
        let ocr_backend = if ocr.socket.is_some() {
            Some("Unix Socket")
        } else {
            ocr.command.as_ref().map(|_| "外部命令")
        };
        Ok(Self {
            path,
            source,
            draft: original.clone(),
            original,
            ocr_backend,
        })
    }
    pub fn dirty(&self) -> bool {
        self.draft != self.original
    }
    pub fn revert(&mut self) {
        self.draft = self.original.clone();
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
        config::validate_file(tmp.path())?;
        if read(target)? != self.source {
            return Err("配置已被其他程序修改；请重新载入再编辑，未覆盖磁盘内容".into());
        }
        tmp.persist(target)
            .map_err(|e| format!("无法保存配置: {}", e.error))?;
        self.source = Some(text);
        self.original = self.draft.clone();
        Ok(())
    }
}

fn set(doc: &mut DocumentMut, path: &[&str], key: &str, mut val: Value) -> Result<(), String> {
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
        assert_eq!(again.ocr_backend, Some("外部命令"));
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
}

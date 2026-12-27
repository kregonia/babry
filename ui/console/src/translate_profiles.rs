//! 管理 `[translate]` 与 `[gui.translate]` 引擎列表，保留未启用配置的原始路径与注释。
use crate::{
    settings::set,
    translate_installer::{TRANSLATE_ENGINES, TranslateEngine},
};
use babry::{config::OcrCommand, ocr_worker::Controls};
use toml_edit::{Array, DocumentMut, InlineTable, Item, TableLike, Value};

#[derive(Clone, PartialEq)]
enum Target {
    Command(OcrCommand),
    Socket(String),
}

#[derive(Clone, PartialEq)]
struct Endpoint {
    target: Target,
    input: String,
    format: String,
    controls: Option<Controls>,
}

impl Endpoint {
    fn read(table: &dyn TableLike) -> Result<Option<Self>, String> {
        let target = match (table.get("command"), table.get("socket")) {
            (None, None) => return Ok(None),
            (Some(cmd), None) if cmd.is_str() => {
                Target::Command(OcrCommand::Shell(cmd.as_str().unwrap().into()))
            }
            (Some(cmd), None) => {
                let args = cmd
                    .as_array()
                    .ok_or("翻译命令应为字符串或数组")?
                    .iter()
                    .map(|arg| arg.as_str().map(str::to_owned).ok_or("无效的翻译命令参数"))
                    .collect::<Result<_, _>>()?;
                Target::Command(OcrCommand::Args(args))
            }
            (None, Some(s)) => Target::Socket(s.as_str().ok_or("无效的翻译 socket")?.into()),
            _ => return Err("翻译命令与 socket 不能同时设置".into()),
        };
        let option = |key, default: &str| {
            table
                .get(key)
                .and_then(Item::as_str)
                .unwrap_or(default)
                .to_owned()
        };
        Ok(Some(Self {
            target,
            input: option("input", "json"),
            format: option("format", "auto"),
            controls: Controls::parse(
                table.get("start_command").and_then(Item::as_str),
                table.get("kill_command").and_then(Item::as_str),
                table.get("status_command").and_then(Item::as_str),
            )?,
        }))
    }

    fn fields(&self) -> Vec<(&'static str, Value)> {
        let target = match &self.target {
            Target::Socket(s) => ("socket", Value::from(s.as_str())),
            Target::Command(OcrCommand::Shell(cmd)) => ("command", Value::from(cmd.as_str())),
            Target::Command(OcrCommand::Args(args)) => (
                "command",
                Value::Array(args.iter().map(String::as_str).collect()),
            ),
        };
        let mut fields = vec![
            target,
            ("input", Value::from(self.input.as_str())),
            ("format", Value::from(self.format.as_str())),
        ];
        if let Some(c) = &self.controls {
            fields.push(("start_command", Value::from(c.start.as_str())));
            fields.push(("kill_command", Value::from(c.kill.as_str())));
            if let Some(status) = &c.status {
                fields.push(("status_command", Value::from(status.as_str())));
            }
        }
        fields
    }

    fn kind(&self) -> &'static str {
        match self.target {
            Target::Socket(_) => "Unix Socket",
            Target::Command(_) => "外部命令",
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct TranslateProfile {
    pub name: String,
    pub engine: Option<TranslateEngine>,
    endpoint: Endpoint,
}

impl TranslateProfile {
    pub fn kind(&self) -> &'static str {
        self.endpoint.kind()
    }
}

#[derive(Clone, PartialEq)]
pub struct TranslateCatalog {
    pub entries: Vec<TranslateProfile>,
    pub active: Option<usize>,
}

impl TranslateCatalog {
    pub fn read(doc: &DocumentMut) -> Result<Self, String> {
        let gui = doc.get("gui").and_then(|g| g.get("translate"));
        let mut entries = TRANSLATE_ENGINES
            .into_iter()
            .map(|engine| {
                let name = gui
                    .and_then(|g| g.get(engine.id()))
                    .and_then(Item::as_str)
                    .unwrap_or(engine.name());
                let path = format!("~/.config/babry/translate/{}/run.py", engine.id());
                TranslateProfile {
                    name: name.into(),
                    engine: Some(engine),
                    endpoint: Endpoint {
                        target: Target::Command(OcrCommand::Args(vec![path])),
                        input: "json".into(),
                        format: "json".into(),
                        controls: None,
                    },
                }
            })
            .collect::<Vec<_>>();
        if let Some(custom) = gui.and_then(|g| g.get("custom")) {
            for entry in custom.as_array().ok_or("gui.translate.custom 应为数组")? {
                let table = entry.as_inline_table().ok_or("无效的自定义翻译配置")?;
                let name = table
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or("自定义翻译缺少名称")?;
                let endpoint = Endpoint::read(table)?.ok_or("自定义翻译缺少命令或 Socket")?;
                entries.push(TranslateProfile {
                    name: name.into(),
                    endpoint,
                    engine: None,
                });
            }
        }
        let mut active = None;
        if let Some(table) = doc.get("translate").and_then(Item::as_table_like)
            && let Some(endpoint) = Endpoint::read(table)?
        {
            let index = entries
                .iter()
                .position(|p| {
                    p.endpoint.target == endpoint.target
                        && p.endpoint.input == endpoint.input
                        && p.endpoint.format == endpoint.format
                })
                .unwrap_or_else(|| {
                    entries.push(TranslateProfile {
                        name: endpoint.kind().into(),
                        endpoint: endpoint.clone(),
                        engine: None,
                    });
                    entries.len() - 1
                });
            active = Some(index);
        }
        Ok(Self { entries, active })
    }

    pub fn selected(&self) -> Option<&TranslateProfile> {
        self.active.and_then(|i| self.entries.get(i))
    }

    pub fn edit(&mut self, index: Option<usize>, name: &str, command: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.contains('\n') || name.contains('\r') {
            return Err("请填写有效的名称".into());
        }
        if let Some(i) = index {
            let entry = self
                .entries
                .get_mut(i)
                .ok_or_else(|| "找不到对应的翻译配置".to_owned())?;
            entry.name = name.into();
            Ok(())
        } else {
            self.add_custom(name.into(), command.into())
        }
    }

    pub fn add_custom(&mut self, name: String, command: String) -> Result<(), String> {
        if name.trim().is_empty() || command.trim().is_empty() {
            return Err("请填写名称与命令".into());
        }
        self.entries.push(TranslateProfile {
            name: name.trim().into(),
            engine: None,
            endpoint: Endpoint {
                target: Target::Command(OcrCommand::Shell(command.trim().into())),
                input: "json".into(),
                format: "auto".into(),
                controls: None,
            },
        });
        Ok(())
    }

    pub fn remove(&mut self, index: usize) {
        if index >= self.entries.len() || self.entries[index].engine.is_some() {
            return;
        }
        self.entries.remove(index);
        self.active = match self.active {
            Some(a) if a == index => None,
            Some(a) if a > index => Some(a - 1),
            other => other,
        };
    }

    pub fn patch(&self, original: &Self, doc: &mut DocumentMut) -> Result<(), String> {
        if self.active != original.active {
            if let Some(table) = doc
                .get_mut("translate")
                .and_then(Item::as_table_like_mut)
            {
                for key in [
                    "command",
                    "socket",
                    "input",
                    "format",
                    "start_command",
                    "kill_command",
                    "status_command",
                ] {
                    table.remove(key);
                }
            }
            if let Some(profile) = self.selected() {
                for (key, value) in profile.endpoint.fields() {
                    set(doc, &["translate"], key, value)?;
                }
            }
        }
        for profile in &self.entries {
            if let Some(engine) = profile.engine {
                let default_name = engine.name();
                let old_name = original
                    .entries
                    .iter()
                    .find(|p| p.engine == Some(engine))
                    .map(|p| p.name.as_str())
                    .unwrap_or(default_name);
                if profile.name != old_name {
                    set(
                        doc,
                        &["gui", "translate"],
                        engine.id(),
                        Value::from(profile.name.as_str()),
                    )?;
                }
            }
        }
        let customs: Vec<&TranslateProfile> =
            self.entries.iter().filter(|p| p.engine.is_none()).collect();
        let old_customs: Vec<&TranslateProfile> = original
            .entries
            .iter()
            .filter(|p| p.engine.is_none())
            .collect();
        if customs != old_customs {
            let mut arr = Array::new();
            for p in customs {
                let mut t = InlineTable::new();
                t.insert("name", Value::from(p.name.as_str()));
                for (k, v) in p.endpoint.fields() {
                    t.insert(k, v);
                }
                arr.push(Value::InlineTable(t));
            }
            set(doc, &["gui", "translate"], "custom", Value::Array(arr))?;
        }
        Ok(())
    }
}

//! The CLI consumes only [ocr]. Preserve unexpanded paths for inactive profiles.
use crate::{
    installer::{ENGINES, Engine},
    settings::set,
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
                    .ok_or("OCR 命令应为字符串或数组")?
                    .iter()
                    .map(|arg| arg.as_str().map(str::to_owned).ok_or("无效的 OCR 参数"))
                    .collect::<Result<_, _>>()?;
                Target::Command(OcrCommand::Args(args))
            }
            (None, Some(s)) => Target::Socket(s.as_str().ok_or("无效的 OCR socket")?.into()),
            _ => return Err("OCR 命令与 socket 不能同时设置".into()),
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
            input: option("input", "file"),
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
pub struct Profile {
    pub name: String,
    pub engine: Option<Engine>,
    endpoint: Endpoint,
}
impl Profile {
    pub fn kind(&self) -> &'static str {
        self.endpoint.kind()
    }
}

#[derive(Clone, PartialEq)]
pub struct Catalog {
    pub entries: Vec<Profile>,
    pub active: Option<usize>,
}
impl Catalog {
    pub fn read(doc: &DocumentMut) -> Result<Self, String> {
        let gui = doc.get("gui").and_then(|g| g.get("ocr"));
        let mut entries = ENGINES
            .into_iter()
            .map(|engine| {
                let name = gui
                    .and_then(|g| g.get(engine.id()))
                    .and_then(Item::as_str)
                    .unwrap_or(engine.name());
                let path = format!("~/.config/babry/ocr/{}/run.py", engine.id());
                Profile {
                    name: name.into(),
                    engine: Some(engine),
                    endpoint: Endpoint {
                        target: Target::Command(OcrCommand::Args(vec![path, "{image}".into()])),
                        input: "file".into(),
                        format: "json".into(),
                        controls: None,
                    },
                }
            })
            .collect::<Vec<_>>();
        if let Some(custom) = gui.and_then(|g| g.get("custom")) {
            for entry in custom.as_array().ok_or("gui.ocr.custom 应为数组")? {
                let table = entry.as_inline_table().ok_or("无效的自定义 OCR 配置")?;
                let name = table
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or("自定义 OCR 缺少名称")?;
                let endpoint = Endpoint::read(table)?.ok_or("自定义 OCR 缺少命令或 Socket")?;
                entries.push(Profile {
                    name: name.into(),
                    endpoint,
                    engine: None,
                });
            }
        }
        let mut active = None;
        if let Some(table) = doc.get("ocr").and_then(Item::as_table_like)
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
                    entries.push(Profile {
                        name: endpoint.kind().into(),
                        endpoint: endpoint.clone(),
                        engine: None,
                    });
                    entries.len() - 1
                });
            // Manually edited [ocr] commands are authoritative for the active profile.
            entries[index].endpoint = endpoint;
            active = Some(index);
        }
        Ok(Self { entries, active })
    }
    pub fn selected(&self) -> Option<&Profile> {
        self.active.map(|i| &self.entries[i])
    }

    pub fn edit(&mut self, index: Option<usize>, name: &str, command: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err("名称需为 1 到 48 个可见字符".into());
        }
        if self
            .entries
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != index && p.name == name)
        {
            return Err("名称已存在".into());
        }
        if let Some(i) = index {
            self.entries[i].name = name.into();
        } else {
            let cmd = command.trim();
            if cmd.is_empty() {
                return Err("请填写识别命令".into());
            }
            let target = Target::Command(OcrCommand::Shell(cmd.into()));
            if self.entries.iter().any(|p| p.endpoint.target == target) {
                return Err("此命令已存在".into());
            }
            self.entries.push(Profile {
                name: name.into(),
                engine: None,
                endpoint: Endpoint {
                    target,
                    input: "file".into(),
                    format: "auto".into(),
                    controls: None,
                },
            });
        }
        Ok(())
    }
    pub fn remove(&mut self, index: usize) {
        if self.active == Some(index) {
            self.active = None;
        }
        if self.entries[index].engine.is_none() {
            self.entries.remove(index);
            if let Some(i) = &mut self.active
                && *i > index
            {
                *i -= 1;
            }
        }
    }
    pub fn patch(&self, old: &Self, doc: &mut DocumentMut) -> Result<(), String> {
        let path = &["gui", "ocr"];
        for (new, prev) in self.entries.iter().zip(&old.entries) {
            if let Some(e) = new.engine
                && prev.name != new.name
            {
                set(doc, path, e.id(), Value::from(new.name.as_str()))?;
            }
        }
        let mut custom = Array::new();
        for p in self.entries.iter().filter(|p| p.engine.is_none()) {
            let mut entry = InlineTable::new();
            entry.insert("name", Value::from(p.name.as_str()));
            for (key, val) in p.endpoint.fields() {
                entry.insert(key, val);
            }
            custom.push(entry);
        }
        if !custom.is_empty() || old.entries.len() > ENGINES.len() {
            set(doc, path, "custom", Value::Array(custom))?;
        }
        if self.selected().map(|p| &p.endpoint) != old.selected().map(|p| &p.endpoint) {
            if let Some(table) = doc.get_mut("ocr").and_then(Item::as_table_like_mut) {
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
                for (key, val) in profile.endpoint.fields() {
                    set(doc, &["ocr"], key, val)?;
                }
            }
        }
        Ok(())
    }
}

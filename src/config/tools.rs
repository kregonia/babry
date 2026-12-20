//! niri 窗口边框与各标注工具像素范围配置解析。
use super::{default_config_path, read_config_table};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NiriBorderWidth {
    Auto,
    LogicalPx(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NiriConfig {
    pub border_width: NiriBorderWidth,
    pub include_border: bool,
}

impl Default for NiriConfig {
    fn default() -> Self {
        Self {
            border_width: NiriBorderWidth::Auto,
            include_border: true,
        }
    }
}

/// 每次截图请求读取 niri 边框配置；缺失配置文件或未声明 `[niri]` 时回退默认值。
pub fn resolve_niri_config() -> Result<NiriConfig, String> {
    read_niri_config(default_config_path().as_deref())
}

const MAX_TOOL_PIXEL: u32 = 1024;
const MAX_BLUR_STRENGTH: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolSizeConfig {
    pub min: u32,
    pub max: u32,
    pub default: u32,
}

impl ToolSizeConfig {
    pub const fn new(min: u32, max: u32, default: u32) -> Self {
        Self { min, max, default }
    }

    pub fn clamp(self, value: u32) -> u32 {
        value.clamp(self.min, self.max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolsConfig {
    pub rectangle: ToolSizeConfig,
    pub square: ToolSizeConfig,
    pub circle: ToolSizeConfig,
    pub line: ToolSizeConfig,
    pub arrow: ToolSizeConfig,
    pub pen: ToolSizeConfig,
    pub text: ToolSizeConfig,
    pub number: ToolSizeConfig,
    pub mosaic: ToolSizeConfig,
    pub mosaic_strength: ToolSizeConfig,
    pub blur: ToolSizeConfig,
    pub blur_strength: ToolSizeConfig,
    pub eraser: ToolSizeConfig,
    pub highlighter: ToolSizeConfig,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        let stroke = ToolSizeConfig::new(1, 64, 4);
        let text = ToolSizeConfig::new(12, 72, 24);
        Self {
            rectangle: stroke,
            square: stroke,
            circle: stroke,
            line: stroke,
            arrow: stroke,
            pen: stroke,
            text,
            number: text,
            mosaic: stroke,
            mosaic_strength: ToolSizeConfig::new(4, 32, 8),
            blur: stroke,
            blur_strength: ToolSizeConfig::new(1, 20, 8),
            eraser: stroke,
            highlighter: stroke,
        }
    }
}

/// 每次截图请求读取各工具像素范围与默认值；未配置 `[tools]` 时使用内置默认范围。
pub fn resolve_tools_config() -> Result<ToolsConfig, String> {
    read_tools_config(default_config_path().as_deref())
}

fn read_niri_config(path: Option<&Path>) -> Result<NiriConfig, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(NiriConfig::default());
    };
    parse_niri_config(path.unwrap(), &table)
}

pub(super) fn parse_niri_config(path: &Path, table: &toml::Table) -> Result<NiriConfig, String> {
    let Some(niri_value) = table.get("niri") else {
        return Ok(NiriConfig::default());
    };
    let niri_table = niri_value
        .as_table()
        .ok_or_else(|| format!("配置 {} 的 [niri] 必须是配置表", path.display()))?;
    let mut config = NiriConfig::default();
    if let Some(width_value) = niri_table.get("border_width") {
        config.border_width = match width_value {
            toml::Value::String(text) if text == "auto" => NiriBorderWidth::Auto,
            toml::Value::Integer(value) if *value >= 0 => NiriBorderWidth::LogicalPx(*value as f64),
            toml::Value::Float(value) if value.is_finite() && *value >= 0.0 => {
                NiriBorderWidth::LogicalPx(*value)
            }
            _ => {
                return Err(format!(
                    "配置 {} 的 niri.border_width 必须是 \"auto\" 或非负数字",
                    path.display()
                ));
            }
        };
    }
    if let Some(include_value) = niri_table.get("include_border") {
        config.include_border = include_value.as_bool().ok_or_else(|| {
            format!(
                "配置 {} 的 niri.include_border 必须是布尔值 (true/false)",
                path.display()
            )
        })?;
    }
    Ok(config)
}

fn read_bounded_u32(
    value: &toml::Value,
    ceiling: u32,
    path: &Path,
    field: &str,
) -> Result<u32, String> {
    let Some(number) = value.as_integer() else {
        return Err(format!(
            "配置 {} 的 {field} 必须是 1..={ceiling} 的整数",
            path.display()
        ));
    };
    if !(1..=i64::from(ceiling)).contains(&number) {
        return Err(format!(
            "配置 {} 的 {field} 必须是 1..={ceiling} 的整数",
            path.display()
        ));
    }
    Ok(number as u32)
}

fn parse_tool_range(
    table: &toml::Table,
    path: &Path,
    section: &str,
    base: ToolSizeConfig,
    keys: (&str, &str, &str),
    ceiling: u32,
    allowed_keys: &[&str],
) -> Result<ToolSizeConfig, String> {
    for key in table.keys() {
        if !allowed_keys.contains(&key.as_str()) {
            return Err(format!(
                "配置 {} 的 tools.{section}.{key} 不是有效的工具参数（支持 {}）",
                path.display(),
                allowed_keys.join(", ")
            ));
        }
    }
    let (min_key, max_key, default_key) = keys;
    let min = match table.get(min_key) {
        Some(value) => {
            read_bounded_u32(value, ceiling, path, &format!("tools.{section}.{min_key}"))?
        }
        None => base.min,
    };
    let max = match table.get(max_key) {
        Some(value) => {
            read_bounded_u32(value, ceiling, path, &format!("tools.{section}.{max_key}"))?
        }
        None => base.max,
    };
    if min > max {
        return Err(format!(
            "配置 {} 的 tools.{section}.{min_key} ({min}) 不能大于 {max_key} ({max})",
            path.display()
        ));
    }
    let default = match table.get(default_key) {
        Some(value) => {
            let explicit = read_bounded_u32(
                value,
                ceiling,
                path,
                &format!("tools.{section}.{default_key}"),
            )?;
            if !(min..=max).contains(&explicit) {
                return Err(format!(
                    "配置 {} 的 tools.{section}.{default_key} ({explicit}) 必须在 [{min}, {max}] 范围内",
                    path.display()
                ));
            }
            explicit
        }
        None => base.default.clamp(min, max),
    };
    Ok(ToolSizeConfig::new(min, max, default))
}

fn tool_subtable<'a>(
    tools_table: &'a toml::Table,
    path: &Path,
    name: &str,
) -> Result<Option<&'a toml::Table>, String> {
    let Some(value) = tools_table.get(name) else {
        return Ok(None);
    };
    let table = value
        .as_table()
        .ok_or_else(|| format!("配置 {} 的 [tools.{name}] 必须是配置表", path.display()))?;
    Ok(Some(table))
}

fn read_tools_config(path: Option<&Path>) -> Result<ToolsConfig, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(ToolsConfig::default());
    };
    parse_tools_config(path.unwrap(), &table)
}

pub(super) fn parse_tools_config(path: &Path, table: &toml::Table) -> Result<ToolsConfig, String> {
    const VALID_TOOLS: [&str; 15] = [
        "shape",
        "rectangle",
        "square",
        "circle",
        "line",
        "arrow",
        "pen",
        "text",
        "number",
        "mosaic",
        "mosaic_strength",
        "blur",
        "blur_strength",
        "eraser",
        "highlighter",
    ];
    const STD_KEYS: [&str; 3] = ["min", "max", "default"];
    const BLUR_KEYS: [&str; 6] = [
        "min",
        "max",
        "default",
        "strength_min",
        "strength_max",
        "strength_default",
    ];

    let Some(tools_value) = table.get("tools") else {
        return Ok(ToolsConfig::default());
    };
    let tools_table = tools_value
        .as_table()
        .ok_or_else(|| format!("配置 {} 的 [tools] 必须是配置表", path.display()))?;
    for key in tools_table.keys() {
        if !VALID_TOOLS.contains(&key.as_str()) {
            return Err(format!(
                "配置 {} 的 [tools.{key}] 不是受支持的工具名（支持：{}）",
                path.display(),
                VALID_TOOLS.join(", ")
            ));
        }
    }

    let mut config = ToolsConfig::default();
    if let Some(shape_table) = tool_subtable(tools_table, path, "shape")? {
        let shape_base = parse_tool_range(
            shape_table,
            path,
            "shape",
            config.rectangle,
            ("min", "max", "default"),
            MAX_TOOL_PIXEL,
            &STD_KEYS,
        )?;
        config.rectangle = shape_base;
        config.square = shape_base;
        config.circle = shape_base;
        config.line = shape_base;
        config.arrow = shape_base;
    }

    let slots: [(&str, &mut ToolSizeConfig); 10] = [
        ("rectangle", &mut config.rectangle),
        ("square", &mut config.square),
        ("circle", &mut config.circle),
        ("line", &mut config.line),
        ("arrow", &mut config.arrow),
        ("pen", &mut config.pen),
        ("text", &mut config.text),
        ("number", &mut config.number),
        ("eraser", &mut config.eraser),
        ("highlighter", &mut config.highlighter),
    ];
    for (name, target) in slots {
        if let Some(sub) = tool_subtable(tools_table, path, name)? {
            *target = parse_tool_range(
                sub,
                path,
                name,
                *target,
                ("min", "max", "default"),
                MAX_TOOL_PIXEL,
                &STD_KEYS,
            )?;
        }
    }
    if let Some(sub) = tool_subtable(tools_table, path, "mosaic")? {
        config.mosaic = parse_tool_range(
            sub,
            path,
            "mosaic",
            config.mosaic,
            ("min", "max", "default"),
            MAX_TOOL_PIXEL,
            &BLUR_KEYS,
        )?;
        config.mosaic_strength = parse_tool_range(
            sub,
            path,
            "mosaic",
            config.mosaic_strength,
            ("strength_min", "strength_max", "strength_default"),
            MAX_BLUR_STRENGTH,
            &BLUR_KEYS,
        )?;
    }
    if let Some(sub) = tool_subtable(tools_table, path, "mosaic_strength")? {
        config.mosaic_strength = parse_tool_range(
            sub,
            path,
            "mosaic_strength",
            config.mosaic_strength,
            ("min", "max", "default"),
            MAX_BLUR_STRENGTH,
            &STD_KEYS,
        )?;
    }
    if let Some(sub) = tool_subtable(tools_table, path, "blur")? {
        config.blur = parse_tool_range(
            sub,
            path,
            "blur",
            config.blur,
            ("min", "max", "default"),
            MAX_TOOL_PIXEL,
            &BLUR_KEYS,
        )?;
        config.blur_strength = parse_tool_range(
            sub,
            path,
            "blur",
            config.blur_strength,
            ("strength_min", "strength_max", "strength_default"),
            MAX_BLUR_STRENGTH,
            &BLUR_KEYS,
        )?;
    }
    if let Some(sub) = tool_subtable(tools_table, path, "blur_strength")? {
        config.blur_strength = parse_tool_range(
            sub,
            path,
            "blur_strength",
            config.blur_strength,
            ("min", "max", "default"),
            MAX_BLUR_STRENGTH,
            &STD_KEYS,
        )?;
    }

    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn niri_config_parses_auto_numeric_include_border_and_ignores_unknown_keys() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("config.toml");
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig::default()
        );

        fs::write(
            &config_path,
            "selection_mode = 'zebry'\nsave_dir = '~/Shots'\n",
        )
        .unwrap();
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig::default()
        );

        fs::write(
            &config_path,
            "selection_mode = 'zebry'\n[niri]\nborder_width = 6\ninclude_border = false\nextra = 1\n",
        )
        .unwrap();
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig {
                border_width: NiriBorderWidth::LogicalPx(6.0),
                include_border: false,
            }
        );

        fs::write(
            &config_path,
            "[niri]\nborder_width = 2.5\ninclude_border = true\n",
        )
        .unwrap();
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig {
                border_width: NiriBorderWidth::LogicalPx(2.5),
                include_border: true,
            }
        );

        fs::write(&config_path, "[niri]\nborder_width = 'auto'\n").unwrap();
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig::default()
        );

        for invalid in [
            "niri = 1",
            "[niri]\nborder_width = -1",
            "[niri]\nborder_width = 'wide'",
            "[niri]\ninclude_border = 'yes'",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_niri_config(Some(&config_path)).is_err(),
                "accepted invalid niri config: {invalid}"
            );
        }
    }

    #[test]
    fn tools_config_parses_ranges_defaults_shape_fallback_and_validates_bounds() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("babry/config.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();

        assert_eq!(
            read_tools_config(Some(&config_path)).unwrap(),
            ToolsConfig::default()
        );

        fs::write(
            &config_path,
            r#"
[tools.shape]
min = 2
max = 32
default = 3

[tools.arrow]
default = 5

[tools.pen]
min = 8
max = 128

[tools.text]
min = 8
max = 120
default = 28

[tools.number]
min = 10
max = 48
default = 20

[tools.mosaic]
max = 160
default = 16

[tools.blur]
min = 6
max = 180
default = 24
strength_min = 2
strength_max = 30
strength_default = 12

[tools.eraser]
max = 200
default = 24

[tools.highlighter]
min = 2
max = 20
default = 6
"#,
        )
        .unwrap();
        let parsed = read_tools_config(Some(&config_path)).unwrap();
        assert_eq!(parsed.rectangle, ToolSizeConfig::new(2, 32, 3));
        assert_eq!(parsed.square, ToolSizeConfig::new(2, 32, 3));
        assert_eq!(parsed.circle, ToolSizeConfig::new(2, 32, 3));
        assert_eq!(parsed.line, ToolSizeConfig::new(2, 32, 3));
        assert_eq!(parsed.arrow, ToolSizeConfig::new(2, 32, 5));
        // pen 默认未显式指定时自动夹到新的 [min, max] 范围内
        assert_eq!(parsed.pen, ToolSizeConfig::new(8, 128, 8));
        assert_eq!(parsed.text, ToolSizeConfig::new(8, 120, 28));
        assert_eq!(parsed.number, ToolSizeConfig::new(10, 48, 20));
        assert_eq!(parsed.mosaic, ToolSizeConfig::new(1, 160, 16));
        assert_eq!(parsed.mosaic_strength, ToolSizeConfig::new(4, 32, 8));
        assert_eq!(parsed.blur, ToolSizeConfig::new(6, 180, 24));
        assert_eq!(parsed.blur_strength, ToolSizeConfig::new(2, 30, 12));
        assert_eq!(parsed.eraser, ToolSizeConfig::new(1, 200, 24));
        assert_eq!(parsed.highlighter, ToolSizeConfig::new(2, 20, 6));

        // Standalone [tools.mosaic_strength] overrides [tools.mosaic] strength_* keys.
        fs::write(
            &config_path,
            "[tools.mosaic]\nstrength_min = 6\nstrength_max = 28\nstrength_default = 12\n\
             [tools.mosaic_strength]\nmin = 4\nmax = 40\ndefault = 16\n",
        )
        .unwrap();
        let ms = read_tools_config(Some(&config_path)).unwrap();
        assert_eq!(ms.mosaic_strength, ToolSizeConfig::new(4, 40, 16));

        for invalid in [
            "tools = 1",
            "[tools.unknown]\ndefault = 4",
            "[tools.pen]\nfoo = 4",
            "[tools.pen]\nmin = 0",
            "[tools.pen]\nmax = 2000",
            "[tools.pen]\nmin = 20\nmax = 10",
            "[tools.pen]\nmin = 4\nmax = 20\ndefault = 2",
            "[tools.pen]\nmin = 4\nmax = 20\ndefault = 25",
            "[tools.mosaic]\nstrength_max = 100",
            "[tools.mosaic_strength]\nmin = 20\nmax = 10",
            "[tools.blur]\nstrength_max = 100",
            "[tools.blur]\nstrength_min = 10\nstrength_max = 5",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_tools_config(Some(&config_path)).is_err(),
                "accepted invalid tools config: {invalid}"
            );
        }
    }
}

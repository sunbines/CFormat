use serde::Deserialize;
use serde_yaml_ng::Value;

use crate::FormatError;

mod clang_style;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    #[serde(default)]
    pub language: Language,
    #[serde(default)]
    pub files: Files,
    #[serde(default)]
    pub safety: Safety,
    #[serde(default)]
    pub rules: Rules,
}

#[derive(Debug, Default, Deserialize)]
pub enum Language {
    #[default]
    C,
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct Files {
    pub recursive: bool,
    pub extensions: Vec<String>,
    pub exclude: Vec<String>,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            recursive: false,
            extensions: [".c", ".h"].map(String::from).into(),
            exclude: [".git", "build", "third_party"].map(String::from).into(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct Safety {
    pub on_syntax_error: OnSyntaxError,
}

#[derive(Debug, Default, Deserialize)]
pub enum OnSyntaxError {
    #[default]
    SkipFile,
    Error,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct Rules {
    pub indentation: Indentation,
    pub tab_conversion: TabConversion,
    pub whitespace: Whitespace,
    pub brace_wrapping: BraceWrapping,
    pub pointer_alignment: PointerAlignment,
    pub statement_macros: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct Indentation {
    pub enabled: bool,
    pub indent_width: Option<usize>,
    pub tab_width: Option<usize>,
    pub use_tab: Option<UseTab>,
    pub continuation_style: ContinuationStyle,
    pub indent_case_labels: Option<bool>,
    pub indent_goto_labels: Option<bool>,
    pub preserve_struct_member_indentation: bool,
    #[serde(skip)]
    pub(crate) clang_style: bool,
    #[serde(skip)]
    pub(crate) labels_only: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub enum UseTab {
    Never,
    ForIndentation,
    Always,
    #[serde(skip)]
    Preserve,
}

#[derive(Debug, Default, Deserialize)]
pub enum ContinuationStyle {
    #[default]
    KeepOriginal,
    Relative,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct TabConversion {
    pub enabled: bool,
    pub tab_width: Option<usize>,
    pub style: Option<TabStyle>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub enum TabStyle {
    Tab,
    Space,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct Whitespace {
    pub enabled: bool,
    pub space_before_control_parens: Option<bool>,
    pub space_before_control_brace: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct BraceWrapping {
    pub enabled: bool,
    pub after_function: Option<bool>,
    pub after_case_label: Option<bool>,
    pub after_control_statement: Option<ControlBracePlacement>,
    pub after_struct: Option<bool>,
    pub after_enum: Option<bool>,
    pub after_union: Option<bool>,
    pub before_else: Option<bool>,
    pub before_while: Option<bool>,
    pub indent_braces: Option<bool>,
    pub split_empty_function: Option<bool>,
    pub split_empty_record: Option<bool>,
    #[serde(skip)]
    pub(crate) indent_control_braces_only: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub enum ControlBracePlacement {
    Never,
    MultiLine,
    Always,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct PointerAlignment {
    pub enabled: bool,
    pub style: PointerStyle,
    #[serde(skip)]
    pub(crate) clang_multiple_declarators: bool,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
pub enum PointerStyle {
    Left,
    Right,
    Middle,
    #[default]
    Preserve,
}

impl Config {
    pub fn from_yaml(yaml: &str) -> Result<Self, FormatError> {
        fn check(value: &Value) -> Result<(), FormatError> {
            match value {
                Value::Null | Value::Tagged(_) => Err(FormatError::Config(
                    "null and YAML tags are unsupported".into(),
                )),
                Value::Sequence(values) => values.iter().try_for_each(check),
                Value::Mapping(mapping) => {
                    for (key, value) in mapping {
                        if !key.is_string() {
                            return Err(FormatError::Config(
                                "configuration keys must be strings".into(),
                            ));
                        }
                        check(value)?;
                    }
                    Ok(())
                }
                _ => Ok(()),
            }
        }
        let value: Value = if yaml.lines().all(|line| {
            let line = line.trim();
            line.is_empty() || line.starts_with('#')
        }) {
            Value::Mapping(Default::default())
        } else {
            serde_yaml_ng::from_str(yaml).map_err(yaml_error)?
        };
        check(&value)?;
        let legacy = value.as_mapping().is_some_and(|mapping| {
            ["Version", "Rules", "Files", "Safety"]
                .iter()
                .any(|key| mapping.contains_key(*key))
        });
        let config: Self = if legacy {
            serde_yaml_ng::from_value(value).map_err(yaml_error)?
        } else {
            clang_style::parse(value)?
        };
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), FormatError> {
        fn width(name: &str, value: Option<usize>, required: bool) -> Result<(), FormatError> {
            match value {
                Some(1..=16) => Ok(()),
                None if !required => Ok(()),
                _ => Err(FormatError::Config(format!(
                    "{name} must be an integer from 1 to 16"
                ))),
            }
        }
        if self.version != 1 {
            return Err(FormatError::Config(format!(
                "unsupported Version {}",
                self.version
            )));
        }
        if let Some(name) = self
            .rules
            .statement_macros
            .iter()
            .find(|name| !is_identifier(name))
        {
            return Err(FormatError::Config(format!(
                "invalid StatementMacros identifier {name:?}"
            )));
        }
        let indent = &self.rules.indentation;
        let tabs = &self.rules.tab_conversion;
        width(
            "Indentation.IndentWidth",
            indent.indent_width,
            indent.enabled,
        )?;
        width("Indentation.TabWidth", indent.tab_width, indent.enabled)?;
        width("TabConversion.TabWidth", tabs.tab_width, tabs.enabled)?;
        if indent.enabled && indent.use_tab.is_none() {
            return Err(FormatError::Config("Indentation.UseTab is required".into()));
        }
        if tabs.enabled && tabs.style.is_none() {
            return Err(FormatError::Config(
                "TabConversion.Style is required".into(),
            ));
        }
        if indent.enabled && tabs.enabled {
            return Err(FormatError::Config(
                "Indentation and TabConversion cannot both be enabled".into(),
            ));
        }
        Ok(())
    }
}

fn yaml_error(error: serde_yaml_ng::Error) -> FormatError {
    FormatError::Config(error.to_string())
}

pub(crate) fn is_identifier(word: &str) -> bool {
    let mut bytes = word.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

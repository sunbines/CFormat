use serde::Deserialize;
use serde_yaml_ng::Value;

use super::{
    yaml_error, BraceWrapping, Config, ControlBracePlacement, Files, Indentation, Language,
    PointerAlignment, PointerStyle, Rules, Safety, TabConversion, TabStyle, UseTab, Whitespace,
};
use crate::FormatError;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
struct Style {
    #[serde(rename = "Language")]
    _language: Option<StyleLanguage>,
    break_before_braces: Option<BraceStyle>,
    brace_wrapping: Option<BraceWrapping>,
    pointer_alignment: Option<PointerStyle>,
    space_before_parens: Option<ParensStyle>,
    space_before_parens_options: Option<ParensOptions>,
    indent_width: Option<usize>,
    tab_width: Option<usize>,
    use_tab: Option<StyleTabs>,
    indent_case_labels: Option<bool>,
    indent_goto_labels: Option<bool>,
    statement_macros: Vec<String>,
}

#[derive(Deserialize)]
enum StyleLanguage {
    C,
    Cpp,
}

#[derive(Deserialize)]
enum StyleTabs {
    Never,
    ForIndentation,
    Always,
}

impl From<StyleTabs> for UseTab {
    fn from(style: StyleTabs) -> Self {
        match style {
            StyleTabs::Never => Self::Never,
            StyleTabs::ForIndentation => Self::ForIndentation,
            StyleTabs::Always => Self::Always,
        }
    }
}

#[derive(Deserialize)]
enum BraceStyle {
    Attach,
    Linux,
    Mozilla,
    Stroustrup,
    Allman,
    Whitesmiths,
    #[serde(rename = "GNU")]
    Gnu,
    WebKit,
    Custom,
}

#[derive(Deserialize)]
enum ParensStyle {
    ControlStatements,
    ControlStatementsExceptControlMacros,
    Custom,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct ParensOptions {
    after_control_statements: Option<bool>,
}

pub(super) fn parse(value: Value) -> Result<Config, FormatError> {
    if value
        .get("BraceWrapping")
        .and_then(Value::as_mapping)
        .is_some_and(|mapping| mapping.contains_key("Enabled"))
    {
        return Err(FormatError::Config(
            "use BreakBeforeBraces: Custom to activate BraceWrapping".into(),
        ));
    }
    let style: Style = serde_yaml_ng::from_value(value).map_err(yaml_error)?;
    let brace_wrapping = match style.break_before_braces {
        Some(BraceStyle::Custom) => BraceWrapping {
            enabled: style.brace_wrapping.is_some(),
            ..style.brace_wrapping.unwrap_or_default()
        },
        Some(preset) => preset.brace_wrapping(),
        None => BraceWrapping::default(),
    };

    let space_before_control_parens = match style.space_before_parens {
        Some(
            ParensStyle::ControlStatements | ParensStyle::ControlStatementsExceptControlMacros,
        ) => Some(true),
        Some(ParensStyle::Custom) => style
            .space_before_parens_options
            .and_then(|options| options.after_control_statements),
        None => None,
    };
    let whitespace = Whitespace {
        enabled: space_before_control_parens.is_some(),
        space_before_control_parens,
        ..Whitespace::default()
    };
    if matches!(style.pointer_alignment, Some(PointerStyle::Preserve)) {
        return Err(FormatError::Config(
            "omit PointerAlignment to preserve the existing alignment".into(),
        ));
    }
    let pointer_alignment = PointerAlignment {
        enabled: style.pointer_alignment.is_some(),
        style: style.pointer_alignment.unwrap_or_default(),
        clang_multiple_declarators: true,
    };

    let mut indentation = Indentation {
        tab_width: style.tab_width,
        labels_only: style.indent_width.is_none() && style.use_tab.is_none(),
        use_tab: style.use_tab.map(UseTab::from),
        clang_style: true,
        ..Indentation::default()
    };
    let mut tab_conversion = TabConversion::default();
    if style.indent_width.is_some()
        || style.indent_case_labels.is_some()
        || style.indent_goto_labels.is_some()
    {
        indentation.enabled = true;
        indentation.indent_width = Some(style.indent_width.unwrap_or(4));
        indentation.tab_width = Some(style.tab_width.unwrap_or(8));
        indentation.use_tab = Some(indentation.use_tab.unwrap_or(UseTab::Preserve));
        indentation.indent_case_labels = style.indent_case_labels;
        indentation.indent_goto_labels = style.indent_goto_labels;
    } else if let Some(tab_style) = indentation.use_tab {
        tab_conversion = TabConversion {
            enabled: true,
            tab_width: Some(style.tab_width.unwrap_or(8)),
            style: Some(if matches!(tab_style, UseTab::Never) {
                TabStyle::Space
            } else {
                TabStyle::Tab
            }),
        };
    }

    Ok(Config {
        version: 1,
        language: Language::C,
        files: Files::default(),
        safety: Safety::default(),
        rules: Rules {
            indentation,
            tab_conversion,
            whitespace,
            brace_wrapping,
            pointer_alignment,
            statement_macros: style.statement_macros,
        },
    })
}

impl BraceStyle {
    fn brace_wrapping(self) -> BraceWrapping {
        use ControlBracePlacement::{Always, Never};

        let allman_family = matches!(self, Self::Allman | Self::Whitesmiths | Self::Gnu);
        let gnu = matches!(self, Self::Gnu);
        let mozilla = matches!(self, Self::Mozilla);
        BraceWrapping {
            enabled: true,
            after_case_label: Some(allman_family),
            after_function: Some(!matches!(self, Self::Attach)),
            after_control_statement: Some(if allman_family { Always } else { Never }),
            after_struct: Some(allman_family || mozilla),
            after_enum: Some(allman_family || mozilla),
            after_union: Some((allman_family && !matches!(self, Self::Whitesmiths)) || mozilla),
            before_else: Some(allman_family || matches!(self, Self::Stroustrup)),
            before_while: Some(gnu),
            indent_braces: Some(gnu || matches!(self, Self::Whitesmiths)),
            split_empty_function: Some(true),
            split_empty_record: Some(!mozilla),
            indent_control_braces_only: gnu,
        }
    }
}

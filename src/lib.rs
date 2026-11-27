#![forbid(unsafe_code)]

mod brace_wrapping;
pub mod config;
mod edit;
mod indentation;
mod kernel_loops;
mod kernel_macros;
mod line_mode;
mod pointer_alignment;
mod source;
mod whitespace;

pub use config::Config;
pub use edit::{RuleId, TextEdit};
pub use line_mode::format_linewise;
pub use source::{inspect_syntax, inspect_syntax_with_config, SourceContext, SyntaxIssue};

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("configuration: {0}")]
    Config(String),
    #[error("parse or rule failure: {0}")]
    Rule(String),
    #[error("validation: {0}")]
    Validation(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub message: String,
}

#[derive(Debug)]
pub struct FormatResult {
    pub output: String,
    pub changed: bool,
    pub skipped: bool,
    pub diagnostics: Vec<Diagnostic>,
}

pub trait FormatRule: Send + Sync {
    fn id(&self) -> RuleId;
    fn generate_edits(&self, ctx: &SourceContext<'_>) -> Result<Vec<TextEdit>, FormatError>;
}

pub fn format_source(source: &str, config: &Config) -> Result<FormatResult, FormatError> {
    config.validate()?;
    if source.starts_with('\u{feff}') {
        return Err(FormatError::Rule("UTF-8 BOM is unsupported".into()));
    }
    let rules = collect_rules(config);
    if rules.is_empty() {
        return Ok(result(source, source.to_owned(), false, Vec::new()));
    }
    let initial = SourceContext::parse(source, &config.rules.statement_macros)?;
    if let Some(reason) = initial.skip_reason() {
        if matches!(config.safety.on_syntax_error, config::OnSyntaxError::Error) {
            return Err(FormatError::Rule(reason.into()));
        }
        return Ok(result(
            source,
            source.to_owned(),
            true,
            vec![Diagnostic {
                message: reason.into(),
            }],
        ));
    }
    let (output, diagnostics) = format_pass(source, config, &rules)?;
    if output != source && format_pass(&output, config, &rules)?.0 != output {
        return Err(FormatError::Validation(
            "formatting is not idempotent".into(),
        ));
    }
    Ok(result(source, output, false, diagnostics))
}

fn result(
    source: &str,
    output: String,
    skipped: bool,
    diagnostics: Vec<Diagnostic>,
) -> FormatResult {
    FormatResult {
        changed: output != source,
        output,
        skipped,
        diagnostics,
    }
}

fn collect_rules(config: &Config) -> Vec<Box<dyn FormatRule + '_>> {
    let mut rules: Vec<Box<dyn FormatRule>> = Vec::new();
    let options = &config.rules;
    if options.brace_wrapping.enabled {
        rules.push(Box::new(brace_wrapping::BraceWrappingRule(
            &options.brace_wrapping,
        )));
    }
    if options.whitespace.enabled {
        rules.push(Box::new(whitespace::WhitespaceRule(&options.whitespace)));
    }
    if options.pointer_alignment.enabled
        && !matches!(
            options.pointer_alignment.style,
            config::PointerStyle::Preserve
        )
    {
        rules.push(Box::new(pointer_alignment::PointerAlignmentRule(
            &options.pointer_alignment,
        )));
    }
    if options.indentation.enabled {
        rules.push(Box::new(indentation::IndentationRule::new(
            &options.indentation,
            options.whitespace.enabled && options.whitespace.space_before_control_parens.is_some(),
        )));
    }
    if options.tab_conversion.enabled {
        rules.push(Box::new(indentation::TabConversionRule::new(
            &options.tab_conversion,
        )));
    }
    rules
}

fn format_pass(
    source: &str,
    config: &Config,
    rules: &[Box<dyn FormatRule + '_>],
) -> Result<(String, Vec<Diagnostic>), FormatError> {
    let mut output = source.to_owned();
    let mut diagnostics = Vec::new();

    for rule in rules {
        let ctx = SourceContext::parse(&output, &config.rules.statement_macros)?;
        if let Some(reason) = ctx.skip_reason() {
            return Err(FormatError::Validation(reason.into()));
        }
        for message in &ctx.notices {
            if !diagnostics
                .iter()
                .any(|entry: &Diagnostic| entry.message == *message)
            {
                diagnostics.push(Diagnostic {
                    message: message.clone(),
                });
            }
        }
        let edits = rule.generate_edits(&ctx)?;
        if rule.id() == RuleId::Indentation
            && config.rules.whitespace.enabled
            && config
                .rules
                .whitespace
                .space_before_control_parens
                .is_some()
            && indentation::has_multiline_header(&ctx)
        {
            diagnostics.push(Diagnostic {
                message:
                    "kept indentation of multiline control headers with active keyword spacing"
                        .into(),
            });
        }
        output = if rule.id() == RuleId::BraceWrapping {
            edit::apply_braces(&ctx, &config.rules, edit::BracePhase::Placement, edits)?
        } else {
            edit::apply(&ctx, rule.id(), &config.rules, edits)?
        };
    }
    if config.rules.brace_wrapping.enabled && config.rules.brace_wrapping.indent_braces.is_some() {
        let ctx = SourceContext::parse(&output, &config.rules.statement_macros)?;
        let edits = brace_wrapping::brace_prefixes(&ctx, &config.rules)
            .into_iter()
            .map(|(range, replacement)| {
                TextEdit::new(&ctx, range, replacement, RuleId::BraceWrapping)
            })
            .collect();
        output = edit::apply_braces(&ctx, &config.rules, edit::BracePhase::Prefix, edits)?;
    }
    Ok((output, diagnostics))
}

use std::ops::Range;

use tree_sitter::Node;

use crate::config::{Rules, Whitespace};
use crate::source::{token, walk};
use crate::{FormatError, SourceContext};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleId {
    Indentation,
    TabConversion,
    Whitespace,
    BraceWrapping,
    PointerAlignment,
}

#[derive(Debug)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub original: String,
    pub replacement: String,
    pub rule: RuleId,
}

impl TextEdit {
    pub(crate) fn new(
        ctx: &SourceContext<'_>,
        range: Range<usize>,
        replacement: String,
        rule: RuleId,
    ) -> Self {
        Self {
            start: range.start,
            end: range.end,
            original: ctx.source[range].into(),
            replacement,
            rule,
        }
    }
}

pub(crate) fn horizontal(text: &str) -> bool {
    text.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

pub(crate) fn apply(
    ctx: &SourceContext<'_>,
    rule: RuleId,
    options: &Rules,
    mut edits: Vec<TextEdit>,
) -> Result<String, FormatError> {
    fn fail(message: &str) -> FormatError {
        FormatError::Validation(message.into())
    }
    if rule == RuleId::BraceWrapping {
        return Err(fail("brace edits require the brace validator"));
    }
    if edits.is_empty() {
        return Ok(ctx.source.into());
    }
    let allowed = match rule {
        RuleId::Whitespace => control_permissions(ctx, &options.whitespace),
        RuleId::PointerAlignment => {
            crate::pointer_alignment::permissions(ctx, &options.pointer_alignment)
        }
        _ => Vec::new(),
    };
    edits.sort_unstable_by_key(|edit| (edit.start, edit.end));
    let mut previous: Option<&TextEdit> = None;
    for edit in &edits {
        let range = edit.start..edit.end;
        if edit.rule != rule
            || ctx.source.get(range.clone()) != Some(&edit.original)
            || !horizontal(&edit.original)
            || !horizontal(&edit.replacement)
        {
            return Err(fail("invalid range, original text, replacement or rule"));
        }
        if previous.is_some_and(|prev| prev.end > edit.start || prev.start == edit.start) {
            return Err(fail("edits overlap or share an insertion point"));
        }
        previous = Some(edit);
        let row = ctx.row(edit.start);
        let line = ctx
            .lines
            .get(row)
            .ok_or_else(|| fail("missing physical line"))?;
        if line.protected || line.blank || edit.end > line.content_end {
            return Err(fail(
                "edit touches a protected line, blank line or line ending",
            ));
        }
        match rule {
            RuleId::Whitespace | RuleId::PointerAlignment => {
                if allowed
                    .binary_search(&(edit.start, edit.end, edit.replacement.as_str()))
                    .is_err()
                {
                    return Err(fail("edit is outside an enabled token gap"));
                }
            }
            _ if edit.start != line.start || edit.end != line.indent_end => {
                return Err(fail("edit does not match the entire line prefix"));
            }
            _ => {}
        }
    }
    let mut output = ctx.source.to_owned();
    for edit in edits.iter().rev() {
        output.replace_range(edit.start..edit.end, &edit.replacement);
    }

    let parsed = SourceContext::parse(&output, ctx.statement_macros)
        .map_err(|error| fail(&error.to_string()))?;
    if parsed.skip_reason().is_some() || parsed.lines.len() != ctx.lines.len() {
        return Err(fail("changed syntax validity or physical line count"));
    }
    let mut edit_iter = edits.iter().peekable();
    for (before, after) in ctx.lines.iter().zip(&parsed.lines) {
        let mut unchanged_start = before.start;
        let mut output_start = after.start;
        while let Some(edit) = edit_iter.next_if(|edit| edit.start < before.end) {
            let unchanged = &ctx.source[unchanged_start..edit.start];
            let rest = output
                .get(output_start..after.end)
                .ok_or_else(|| fail("invalid staged line"))?;
            if !rest
                .strip_prefix(unchanged)
                .is_some_and(|rest| rest.starts_with(&edit.replacement))
            {
                return Err(fail("staged output differs beyond the authorized edit"));
            }
            unchanged_start = edit.end;
            output_start += unchanged.len() + edit.replacement.len();
        }
        if output.get(output_start..after.end) != Some(&ctx.source[unchanged_start..before.end])
            || before.protected != after.protected
            || ctx.source[before.content_end..before.end] != output[after.content_end..after.end]
            || (matches!(rule, RuleId::Indentation | RuleId::TabConversion)
                && ctx.source[before.indent_end..before.end] != output[after.indent_end..after.end])
        {
            return Err(fail("changed protected text, non-target bytes or newline"));
        }
    }
    // Compare leaf tokens and every node's kind and child count in preorder.
    if signature(ctx) != signature(&parsed) || !ctx.same_adapted_tokens(&parsed) {
        return Err(fail("CST structure or token text changed"));
    }
    Ok(output)
}

#[derive(Clone, Copy)]
pub(crate) enum BracePhase {
    Placement,
    Prefix,
}

pub(crate) fn apply_braces(
    ctx: &SourceContext<'_>,
    rules: &Rules,
    phase: BracePhase,
    mut edits: Vec<TextEdit>,
) -> Result<String, FormatError> {
    fn fail(message: &str) -> FormatError {
        FormatError::Validation(message.into())
    }
    if edits.is_empty() {
        return Ok(ctx.source.to_owned());
    }

    // Derive permissions again from the input CST. The edit itself cannot
    // choose a token pair, authorize a newline, or supply a target prefix.
    let mut allowed = match phase {
        BracePhase::Placement => crate::brace_wrapping::placements(ctx, &rules.brace_wrapping),
        BracePhase::Prefix => crate::brace_wrapping::brace_prefixes(ctx, rules),
    };
    allowed.sort_unstable_by_key(|(range, _)| (range.start, range.end));
    edits.sort_unstable_by_key(|edit| (edit.start, edit.end));

    let mut output = String::with_capacity(ctx.source.len());
    let mut cursor = 0;
    let mut start = None;
    for edit in edits {
        let range = edit.start..edit.end;
        if edit.rule != RuleId::BraceWrapping
            || edit.start < cursor
            || start == Some(edit.start)
            || ctx.source.get(range.clone()) != Some(edit.original.as_str())
        {
            return Err(fail("invalid or overlapping brace edit"));
        }
        let authorized = allowed
            .binary_search_by_key(&(edit.start, edit.end), |(range, _)| {
                (range.start, range.end)
            })
            .is_ok_and(|index| allowed[index].1 == edit.replacement);
        if !authorized || !crate::brace_wrapping::safe_gap(ctx, &range) {
            return Err(fail("edit is outside an enabled and unprotected brace gap"));
        }
        if matches!(phase, BracePhase::Prefix) {
            let line = &ctx.lines[ctx.row(edit.start)];
            if range != (line.start..line.indent_end) || !horizontal(&edit.replacement) {
                return Err(fail(
                    "brace prefix edit must replace the entire indentation",
                ));
            }
        }
        output.push_str(&ctx.source[cursor..edit.start]);
        output.push_str(&edit.replacement);
        start = Some(edit.start);
        cursor = edit.end;
    }
    output.push_str(&ctx.source[cursor..]);

    let parsed = SourceContext::parse(&output, ctx.statement_macros)
        .map_err(|error| fail(&error.to_string()))?;
    let protected = |source: &SourceContext<'_>| {
        source
            .lines
            .iter()
            .filter(|line| line.protected)
            .map(|line| line.start..line.end)
            .collect::<Vec<_>>()
    };
    if parsed.skip_reason().is_some()
        || signature(ctx) != signature(&parsed)
        || !ctx.same_adapted_tokens(&parsed)
        || !protected(ctx)
            .into_iter()
            .map(|range| &ctx.source[range])
            .eq(protected(&parsed).into_iter().map(|range| &output[range]))
    {
        return Err(fail("brace edit changed syntax, tokens or protected lines"));
    }
    Ok(output)
}

fn signature<'a>(ctx: &SourceContext<'a>) -> Vec<(u16, usize, Option<&'a str>)> {
    let mut signature = Vec::new();
    walk(ctx.tree.root_node(), |node| {
        let count = node.child_count();
        let leaf =
            (count == 0 && node.parent().is_some()).then(|| &ctx.source[ctx.token_range(node)]);
        signature.push((node.kind_id(), count, leaf));
    });
    signature
}

fn control_permissions(
    ctx: &SourceContext<'_>,
    options: &Whitespace,
) -> Vec<(usize, usize, &'static str)> {
    let mut allowed = Vec::new();
    if !options.enabled {
        return allowed;
    }
    walk(ctx.tree.root_node(), |node| {
        let child = |kind: &str| node.child_by_field_name(kind);
        fn pair(container: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
            token(container, "(").zip(token(container, ")"))
        }
        let (keyword, parentheses, compound) = match node.kind() {
            "if_statement" => (
                "if",
                child("condition").and_then(pair),
                child("consequence"),
            ),
            "for_statement" => ("for", pair(node), child("body")),
            "while_statement" => ("while", child("condition").and_then(pair), child("body")),
            "switch_statement" => ("switch", child("condition").and_then(pair), child("body")),
            "do_statement" => ("while", child("condition").and_then(pair), None),
            _ => return,
        };
        let Some((left, right)) = parentheses else {
            return;
        };
        let mut allow =
            |previous: Option<Node<'_>>, next: Option<Node<'_>>, setting: Option<bool>| {
                if let (Some(previous), Some(next), Some(space)) = (previous, next, setting) {
                    allowed.push((
                        ctx.token_range(previous).end,
                        next.start_byte(),
                        if space { " " } else { "" },
                    ));
                }
            };
        allow(
            token(node, keyword),
            Some(left),
            options.space_before_control_parens,
        );
        let brace = compound
            .filter(|body| body.kind() == "compound_statement")
            .and_then(|body| token(body, "{"));
        allow(Some(right), brace, options.space_before_control_brace);
    });
    allowed.sort_unstable();
    allowed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brace_validator_rejects_forged_or_overlapping_edits() {
        let config = crate::Config::from_yaml(
            "Version: 1\nRules: {BraceWrapping: {Enabled: true, AfterFunction: true}}",
        )
        .unwrap();
        let ctx = SourceContext::parse("void f(void) {\n    if (1) {}\n}\n", &[]).unwrap();
        let function_gap = 12..13;
        let control_gap = 25..26;
        let brace_edit = |range, replacement: &str| {
            TextEdit::new(&ctx, range, replacement.into(), RuleId::BraceWrapping)
        };
        let apply = |edits| apply_braces(&ctx, &config.rules, BracePhase::Placement, edits);
        assert!(apply(vec![brace_edit(function_gap.clone(), "\n")]).is_ok());
        assert!(apply(vec![brace_edit(function_gap.clone(), "\n\n")]).is_err());
        assert!(apply(vec![brace_edit(control_gap, "\n")]).is_err());
        assert!(apply(vec![
            brace_edit(function_gap.clone(), "\n"),
            brace_edit(function_gap, "\n")
        ])
        .is_err());
    }

    #[test]
    fn denies_invalid_edits() {
        let ctx = SourceContext::parse("int f(void) {\n    return 0;\n}\n", &[]).unwrap();
        let line = &ctx.lines[1];
        let edit = || {
            TextEdit::new(
                &ctx,
                line.start..line.indent_end,
                "\t".into(),
                RuleId::Indentation,
            )
        };
        let mut outside = edit();
        outside.end = ctx.source.len() + 1;
        let mut replacement = edit();
        replacement.replacement = "\n".into();
        let mut wrong_original = edit();
        wrong_original.original = " ".into();
        for edits in [
            vec![edit(), edit()],
            vec![outside],
            vec![replacement],
            vec![wrong_original],
        ] {
            assert!(apply(&ctx, RuleId::Indentation, &Rules::default(), edits).is_err());
        }
        let unauthorized = TextEdit::new(&ctx, 5..5, " ".into(), RuleId::Whitespace);
        let options = Rules {
            whitespace: Whitespace {
                enabled: true,
                space_before_control_parens: Some(true),
                ..Whitespace::default()
            },
            ..Rules::default()
        };
        assert!(apply(&ctx, RuleId::Whitespace, &options, vec![unauthorized]).is_err());
    }
}

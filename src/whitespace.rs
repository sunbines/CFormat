use std::ops::Range;
use tree_sitter::Node;

use crate::config::Whitespace;
use crate::source::{token, walk};
use crate::{FormatError, FormatRule, RuleId, SourceContext, TextEdit};

pub(crate) struct WhitespaceRule<'a>(pub &'a Whitespace);

impl FormatRule for WhitespaceRule<'_> {
    fn id(&self) -> RuleId {
        RuleId::Whitespace
    }

    fn generate_edits(&self, ctx: &SourceContext<'_>) -> Result<Vec<TextEdit>, FormatError> {
        let mut edits = Vec::new();
        for (range, replacement) in allowed_gaps(ctx, self.0) {
            if ctx.source[range.clone()] != *replacement {
                edits.push(TextEdit::new(ctx, range, replacement.into(), self.id()));
            }
        }
        Ok(edits)
    }
}

pub(crate) fn header(node: Node<'_>) -> Option<(Node<'_>, Node<'_>, Node<'_>)> {
    match node.kind() {
        "if_statement" | "while_statement" | "switch_statement" | "do_statement" => {
            let keyword = match node.kind() {
                "if_statement" => "if",
                "switch_statement" => "switch",
                _ => "while",
            };
            let condition = node.child_by_field_name("condition")?;
            Some((
                token(node, keyword)?,
                token(condition, "(")?,
                token(condition, ")")?,
            ))
        }
        "for_statement" => Some((token(node, "for")?, token(node, "(")?, token(node, ")")?)),
        _ => None,
    }
}

pub(crate) fn body(node: Node<'_>) -> Option<Node<'_>> {
    let field = if node.kind() == "if_statement" {
        "consequence"
    } else {
        "body"
    };
    node.child_by_field_name(field)
}

pub(crate) fn allowed_gaps(
    ctx: &SourceContext<'_>,
    options: &Whitespace,
) -> Vec<(Range<usize>, &'static str)> {
    let mut gaps = Vec::new();
    if !options.enabled {
        return gaps;
    }
    walk(ctx.tree.root_node(), |node| {
        let Some((keyword, open, close)) = header(node) else {
            return;
        };
        let mut add = |left: Node<'_>, right: Node<'_>, setting: Option<bool>| {
            let Some(space) = setting else {
                return;
            };
            let range = ctx.token_range(left).end..right.start_byte();
            let row = ctx.row(range.start);
            if row == ctx.row(range.end)
                && !ctx.lines[row].protected
                && ctx
                    .source
                    .get(range.clone())
                    .is_some_and(crate::edit::horizontal)
            {
                gaps.push((range, if space { " " } else { "" }));
            }
        };
        add(keyword, open, options.space_before_control_parens);
        if node.kind() != "do_statement" {
            if let Some(brace) = body(node)
                .filter(|body| body.kind() == "compound_statement")
                .and_then(|body| token(body, "{"))
            {
                add(close, brace, options.space_before_control_brace);
            }
        }
    });
    gaps
}

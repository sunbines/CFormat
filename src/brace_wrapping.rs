use std::ops::Range;

use tree_sitter::Node;

use crate::config::{BraceWrapping, ControlBracePlacement, Rules, UseTab};
use crate::edit::horizontal;
use crate::source::{named_children, token, walk};
use crate::{FormatError, FormatRule, RuleId, SourceContext, TextEdit};

pub(crate) struct BraceWrappingRule<'a>(pub &'a BraceWrapping);

impl FormatRule for BraceWrappingRule<'_> {
    fn id(&self) -> RuleId {
        RuleId::BraceWrapping
    }

    fn generate_edits(&self, ctx: &SourceContext<'_>) -> Result<Vec<TextEdit>, FormatError> {
        Ok(placements(ctx, self.0)
            .into_iter()
            .map(|(range, replacement)| TextEdit::new(ctx, range, replacement, self.id()))
            .collect())
    }
}

type Replacement = (Range<usize>, String);

pub(crate) fn placements(ctx: &SourceContext<'_>, options: &BraceWrapping) -> Vec<Replacement> {
    let mut edits = Vec::new();
    for_each_block(ctx, options, |block| {
        let open = block.open;
        let close = block.close;
        let left_end = ctx.end_with_attributes(block.left.end_byte(), open.start_byte());
        let gap = left_end..open.start_byte();
        let left_row = ctx.row(left_end - 1);
        let open_row = ctx.row(open.start_byte());
        let mut wrapped = left_row != open_row;
        let prefix = prefix_at(ctx, ctx.start_with_attributes(block.anchor.start_byte()));

        if let Some(wrap) = block.wrap.filter(|_| safe_gap(ctx, &gap)) {
            if !wrap || !wrapped {
                let replacement = if wrap {
                    format!("{}{prefix}", newline_at(ctx, left_row))
                } else {
                    " ".into()
                };
                if ctx.source[gap.clone()] != replacement {
                    edits.push((gap, replacement));
                }
                wrapped = wrap;
            }
        }

        if wrapped && block.open.next_sibling() == Some(close) {
            let split = match block.kind {
                BlockKind::Function => options.split_empty_function,
                BlockKind::Record => options.split_empty_record,
                _ => None,
            };
            if let Some(split) = split {
                let gap = open.end_byte()..close.start_byte();
                let separated = open_row != ctx.row(close.start_byte());
                if safe_gap(ctx, &gap) && (!split || !separated) {
                    let replacement = if split {
                        let brace_prefix = if left_row == open_row {
                            prefix
                        } else {
                            prefix_at(ctx, open.start_byte())
                        };
                        format!("{}{brace_prefix}", newline_at(ctx, open_row))
                    } else {
                        String::new()
                    };
                    if ctx.source[gap.clone()] != replacement {
                        edits.push((gap, replacement));
                    }
                }
            }
        }

        if let Some((keyword, wrap)) = block.follower {
            let gap = close.end_byte()..keyword.start_byte();
            let separated = ctx.row(close.start_byte()) != ctx.row(keyword.start_byte());
            if safe_gap(ctx, &gap) && (!wrap || !separated) {
                let replacement = if wrap {
                    format!("{}{prefix}", newline_at(ctx, ctx.row(close.start_byte())))
                } else {
                    " ".into()
                };
                if ctx.source[gap.clone()] != replacement {
                    edits.push((gap, replacement));
                }
            }
        }
    });
    edits
}

pub(crate) fn brace_prefixes(ctx: &SourceContext<'_>, rules: &Rules) -> Vec<Replacement> {
    let options = &rules.brace_wrapping;
    let Some(indent) = options.indent_braces else {
        return Vec::new();
    };
    let mut edits = Vec::new();
    for_each_block(ctx, options, |block| {
        let open = block.open;
        let left_end = ctx.end_with_attributes(block.left.end_byte(), open.start_byte());
        if ctx.row(left_end - 1) == ctx.row(open.start_byte()) {
            return;
        }
        let anchor = &ctx.lines[ctx.row(ctx.start_with_attributes(block.anchor.start_byte()))];
        if anchor.protected
            || matches!(
                ctx.source.as_bytes().get(anchor.indent_end),
                Some(b'{' | b'}')
            )
            || !safe_gap(ctx, &(left_end..open.start_byte()))
        {
            return;
        }
        let prefix = &ctx.source[anchor.start..anchor.indent_end];
        let replacement = if indent
            && (!options.indent_control_braces_only || matches!(block.kind, BlockKind::Control))
        {
            indented_prefix(prefix, rules)
        } else {
            prefix.to_owned()
        };

        for brace in [open, block.close] {
            let line = &ctx.lines[ctx.row(brace.start_byte())];
            let range = line.start..line.indent_end;
            if !line.protected
                && brace.start_byte() == line.indent_end
                && ctx.source[range.clone()] != replacement
            {
                edits.push((range, replacement.clone()));
            }
        }
    });
    edits
}

fn indented_prefix(prefix: &str, rules: &Rules) -> String {
    let indent = &rules.indentation;
    let tabs = &rules.tab_conversion;
    let width = indent.indent_width.unwrap_or(4);
    let tab_width = indent.tab_width.or(tabs.tab_width).unwrap_or(4);
    let columns = crate::indentation::columns(prefix, tab_width) + width;
    let use_tabs = if indent.enabled {
        match indent.use_tab {
            Some(UseTab::ForIndentation | UseTab::Always) => true,
            Some(UseTab::Never) => false,
            _ => prefix.contains('\t'),
        }
    } else if tabs.enabled {
        matches!(tabs.style, Some(crate::config::TabStyle::Tab))
    } else {
        prefix.contains('\t')
    };
    let count = if use_tabs { columns / tab_width } else { 0 };
    "\t".repeat(count) + &" ".repeat(columns - count * tab_width)
}

pub(crate) fn safe_gap(ctx: &SourceContext<'_>, gap: &Range<usize>) -> bool {
    let Some(text) = ctx.source.get(gap.clone()) else {
        return false;
    };
    let first = ctx.row(gap.start);
    let last = ctx.row(gap.end);
    if last - first > 1
        || ctx
            .lines
            .get(first..=last)
            .is_none_or(|lines| lines.iter().any(|line| line.blank || line.protected))
    {
        return false;
    }
    if first == last {
        horizontal(text)
    } else {
        let Some((before, after)) = text.split_once('\n') else {
            return false;
        };
        horizontal(before.strip_suffix('\r').unwrap_or(before)) && horizontal(after)
    }
}

fn prefix_at<'a>(ctx: &SourceContext<'a>, offset: usize) -> &'a str {
    let line = &ctx.lines[ctx.row(offset)];
    &ctx.source[line.start..line.indent_end]
}

fn newline_at<'a>(ctx: &SourceContext<'a>, row: usize) -> &'a str {
    let line = &ctx.lines[row];
    if line.content_end < line.end {
        &ctx.source[line.content_end..line.end]
    } else if let Some(previous) = row.checked_sub(1).and_then(|i| ctx.lines.get(i)) {
        &ctx.source[previous.content_end..previous.end]
    } else {
        "\n"
    }
}

struct Block<'tree> {
    anchor: Node<'tree>,
    left: Node<'tree>,
    open: Node<'tree>,
    close: Node<'tree>,
    wrap: Option<bool>,
    follower: Option<(Node<'tree>, bool)>,
    kind: BlockKind,
}

enum BlockKind {
    Function,
    Record,
    Enum,
    Control,
}

fn for_each_block(
    ctx: &SourceContext<'_>,
    options: &BraceWrapping,
    mut visit: impl FnMut(Block<'_>),
) {
    if !options.enabled {
        return;
    }
    walk(ctx.tree.root_node(), |node| {
        let control = |left: Node<'_>, right: Node<'_>| {
            options.after_control_statement.map(|style| match style {
                ControlBracePlacement::Never => false,
                ControlBracePlacement::MultiLine => {
                    ctx.row(left.start_byte()) != ctx.row(right.start_byte())
                }
                ControlBracePlacement::Always => true,
            })
        };
        let mut follower = None;
        let (body, left, wrap) = match node.kind() {
            "function_definition" | "struct_specifier" | "enum_specifier" | "union_specifier" => {
                let Some(body) = node.child_by_field_name("body") else {
                    return;
                };
                let Some(left) = body.prev_sibling() else {
                    return;
                };
                if node.kind() == "function_definition"
                    && node.child_by_field_name("declarator") != Some(left)
                {
                    return;
                }
                let wrap = match node.kind() {
                    "function_definition" => options.after_function,
                    "struct_specifier" => options.after_struct,
                    "enum_specifier" => options.after_enum,
                    _ => options.after_union,
                };
                (body, left, wrap)
            }
            "if_statement" | "for_statement" | "while_statement" | "switch_statement" => {
                let Some((keyword, _, end)) = crate::whitespace::header(node) else {
                    return;
                };
                let Some(body) = crate::whitespace::body(node) else {
                    return;
                };
                if node.kind() == "if_statement" {
                    follower = node
                        .child_by_field_name("alternative")
                        .and_then(|alternative| token(alternative, "else"))
                        .zip(options.before_else);
                }
                (body, end, control(keyword, end))
            }
            "do_statement" => {
                let Some(keyword) = token(node, "do") else {
                    return;
                };
                let Some(body) = crate::whitespace::body(node) else {
                    return;
                };
                follower = token(node, "while").zip(options.before_while);
                (body, keyword, control(keyword, keyword))
            }
            "case_statement" => {
                let Some(colon) = token(node, ":") else {
                    return;
                };
                let Some(body) = colon.next_sibling() else {
                    return;
                };
                (body, colon, options.after_case_label)
            }
            "else_clause" => {
                let Some(keyword) = token(node, "else") else {
                    return;
                };
                let Some(body) = named_children(node).find(|child| child.kind() != "comment")
                else {
                    return;
                };
                (body, keyword, control(keyword, keyword))
            }
            _ => return,
        };
        if !matches!(
            body.kind(),
            "compound_statement" | "field_declaration_list" | "enumerator_list"
        ) {
            return;
        }
        if let (Some(open), Some(close)) = (token(body, "{"), token(body, "}")) {
            let mut anchor = node;
            while let Some(parent) = anchor.parent() {
                if parent.kind() == "else_clause"
                    || (anchor.kind() == "else_clause" && parent.kind() == "if_statement")
                {
                    anchor = parent;
                } else {
                    break;
                }
            }
            visit(Block {
                anchor,
                left,
                open,
                close,
                wrap,
                follower,
                kind: match node.kind() {
                    "function_definition" => BlockKind::Function,
                    "struct_specifier" | "union_specifier" => BlockKind::Record,
                    "enum_specifier" => BlockKind::Enum,
                    _ => BlockKind::Control,
                },
            });
        }
    });
}

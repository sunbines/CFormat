use tree_sitter::Node;

use crate::config::{PointerAlignment, PointerStyle};
use crate::edit::horizontal;
use crate::source::{token, walk};
use crate::{FormatError, FormatRule, RuleId, SourceContext, TextEdit};

pub(crate) struct PointerAlignmentRule<'a>(pub &'a PointerAlignment);

impl FormatRule for PointerAlignmentRule<'_> {
    fn id(&self) -> RuleId {
        RuleId::PointerAlignment
    }

    fn generate_edits(&self, ctx: &SourceContext<'_>) -> Result<Vec<TextEdit>, FormatError> {
        Ok(permissions(ctx, self.0)
            .into_iter()
            .filter(|(start, end, replacement)| &ctx.source[*start..*end] != *replacement)
            .map(|(start, end, replacement)| {
                TextEdit::new(ctx, start..end, replacement.into(), self.id())
            })
            .collect())
    }
}

pub(crate) fn permissions(
    ctx: &SourceContext<'_>,
    options: &PointerAlignment,
) -> Vec<(usize, usize, &'static str)> {
    let mut gaps = Vec::new();
    if !options.enabled || matches!(options.style, PointerStyle::Preserve) {
        return gaps;
    }
    walk(ctx.tree.root_node(), |node| {
        if node.kind() != "pointer_declarator"
            || node
                .parent()
                .is_some_and(|parent| parent.kind() == "pointer_declarator")
        {
            return;
        }
        let Some(left) = left_sibling(node) else {
            return;
        };
        if can_be_expression(node) {
            return;
        }
        let near_type = !matches!(left.kind(), "," | "(")
            && !(options.clang_multiple_declarators && has_multiple_declarators(node));
        let attach_left = near_type && matches!(options.style, PointerStyle::Left);
        let space_on_right =
            near_type && matches!(options.style, PointerStyle::Left | PointerStyle::Middle);
        let row = ctx.row(left.end_byte().saturating_sub(1));
        let mut edits = Vec::new();
        let mut pointer = node;
        let mut previous = left;
        loop {
            let Some(star) = token(pointer, "*") else {
                return;
            };
            let Some(next) = pointer.child_by_field_name("declarator") else {
                return;
            };
            if star.prev_sibling().is_some() {
                return;
            }
            if previous.kind() != "," {
                let space = if attach_left || matches!(previous.kind(), "(" | "*") {
                    ""
                } else {
                    " "
                };
                edits.push((previous.end_byte(), star.start_byte(), space));
            }

            previous = star;
            while let Some(qualifier) = previous
                .next_sibling()
                .filter(|child| child.kind() == "type_qualifier")
            {
                if previous == star {
                    edits.push((
                        star.end_byte(),
                        qualifier.start_byte(),
                        if space_on_right { " " } else { "" },
                    ));
                }
                previous = qualifier;
            }
            if previous.next_sibling() != Some(next) {
                return;
            }
            if next.kind() != "pointer_declarator" {
                let space = if space_on_right || previous != star {
                    " "
                } else {
                    ""
                };
                edits.push((previous.end_byte(), next.start_byte(), space));
                if row != ctx.row(next.start_byte()) || ctx.lines[row].protected {
                    return;
                }
                break;
            }
            pointer = next;
        }

        if edits
            .iter()
            .all(|&(start, end, _)| ctx.source.get(start..end).is_some_and(horizontal))
        {
            gaps.extend(edits);
        }
    });
    gaps.sort_unstable();
    gaps
}

fn left_sibling(mut node: Node<'_>) -> Option<Node<'_>> {
    loop {
        if let Some(left) = node.prev_sibling() {
            return Some(left);
        }
        let parent = node.parent()?;
        if parent.start_byte() != node.start_byte() {
            return None;
        }
        node = parent;
    }
}

// Tree-sitter can read an expression statement such as "x * y;" as
// a declaration. A bare identifier in that position needs name resolution
// (potentially through headers) to establish that it is a type.
fn can_be_expression(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "declaration" => {
                return parent
                    .parent()
                    .is_some_and(|scope| scope.kind() != "translation_unit")
                    && parent.child_by_field_name("type").is_some_and(|ty| {
                        ty.kind() == "type_identifier" && ty.start_byte() == parent.start_byte()
                    });
            }
            "parameter_declaration"
            | "field_declaration"
            | "function_definition"
            | "type_definition" => return false,
            _ => node = parent,
        }
    }
    false
}

fn has_multiple_declarators(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "declaration" | "field_declaration" | "type_definition" => {
                let mut cursor = parent.walk();
                return parent
                    .children_by_field_name("declarator", &mut cursor)
                    .nth(1)
                    .is_some();
            }
            "function_definition" | "parameter_declaration" => return false,
            _ => node = parent,
        }
    }
    false
}

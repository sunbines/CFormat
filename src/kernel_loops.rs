use std::ops::Range;

use tree_sitter::{Node, Parser, Tree};

use crate::source::{token, walk};
use crate::FormatError;

const LOOP_MACROS: &[&str] = &[
    "list_for_each",
    "list_for_each_safe",
    "list_for_each_rcu",
    "list_for_each_continue",
    "list_for_each_prev",
    "list_for_each_prev_safe",
    "list_for_each_entry_reverse",
    "list_for_each_entry_continue",
    "list_for_each_entry_continue_reverse",
    "list_for_each_entry_from",
    "list_for_each_entry_from_reverse",
    "list_for_each_entry_safe_continue",
    "list_for_each_entry_safe_from",
    "list_for_each_entry_safe_reverse",
    "list_for_each_entry_srcu",
    "list_for_each_entry_lockless",
    "list_for_each_entry_continue_rcu",
    "list_for_each_entry_from_rcu",
    "hlist_for_each",
    "hlist_for_each_safe",
    "hlist_for_each_entry_continue",
    "hlist_for_each_entry_from",
    "hlist_for_each_entry_srcu",
    "hlist_for_each_entry_rcu_notrace",
    "hlist_for_each_entry_rcu_bh",
    "hlist_for_each_entry_continue_rcu",
    "hlist_for_each_entry_continue_rcu_bh",
    "hlist_for_each_entry_from_rcu",
    "list_for_each_entry",
    "list_for_each_entry_safe",
    "list_for_each_entry_rcu",
    "hlist_for_each_entry",
    "hlist_for_each_entry_safe",
    "hlist_for_each_entry_rcu",
    "for_each_cpu",
    "for_each_cpu_and",
    "for_each_netdev",
    "for_each_netdev_safe",
    "for_each_netdev_rcu",
    "for_each_online_cpu",
    "for_each_possible_cpu",
    "for_each_node",
    "for_each_sg",
    "xa_for_each",
];

struct Candidate {
    name: Range<usize>,
    arguments: Range<usize>,
}

pub(crate) fn adapt(
    parser: &mut Parser,
    source: &str,
    original: Tree,
) -> Result<(Tree, Vec<Range<usize>>), FormatError> {
    if !source.contains("for_each") {
        return Ok((original, Vec::new()));
    }
    let mut candidates = Vec::new();
    walk(original.root_node(), |node| {
        let Some((name, arguments)) = macro_head(node) else {
            return;
        };
        if LOOP_MACROS.contains(&&source[name.byte_range()])
            && !touches_splice(source, name.start_byte(), arguments.end)
        {
            candidates.push(Candidate {
                name: name.byte_range(),
                arguments,
            });
        }
    });
    if candidates.is_empty() {
        return Ok((original, Vec::new()));
    }

    candidates.sort_unstable_by_key(|candidate| candidate.name.start);

    // Recovery can produce plausible calls outside statement positions. Remove
    // unconfirmed candidates and retry once so they do not mask genuine loops.
    let tree = parse_shadow(parser, source, &candidates)?;
    let accepted = recognized(&tree, &candidates);
    if accepted.iter().all(|&found| found) && !tree.root_node().has_error() {
        return Ok((
            tree,
            candidates
                .into_iter()
                .map(|candidate| candidate.name)
                .collect(),
        ));
    }
    if accepted.iter().all(|&found| found) {
        return Ok((original, Vec::new()));
    }
    let candidates: Vec<_> = candidates
        .into_iter()
        .zip(accepted)
        .filter_map(|(candidate, found)| found.then_some(candidate))
        .collect();
    if candidates.is_empty() {
        return Ok((original, Vec::new()));
    }
    let tree = parse_shadow(parser, source, &candidates)?;
    if tree.root_node().has_error() || recognized(&tree, &candidates).contains(&false) {
        return Ok((original, Vec::new()));
    }
    Ok((
        tree,
        candidates
            .into_iter()
            .map(|candidate| candidate.name)
            .collect(),
    ))
}

fn macro_head(node: Node<'_>) -> Option<(Node<'_>, Range<usize>)> {
    match node.kind() {
        "call_expression" => {
            let name = node.child_by_field_name("function")?;
            if name.kind() != "identifier" || !statement_position(node) {
                return None;
            }
            let args = node.child_by_field_name("arguments")?;
            Some((name, args.byte_range()))
        }
        // A single-argument macro followed by a block can resemble a
        // nested function with a parenthesized declarator in the raw CST.
        "function_definition" => {
            let name = node.child_by_field_name("type")?;
            let args = node.child_by_field_name("declarator")?;
            (name.kind() == "type_identifier"
                && args.kind() == "parenthesized_declarator"
                && within_function(node))
            .then_some((name, args.byte_range()))
        }
        // An unbraced macro body can look like a declaration using a
        // macro-generated type. Acceptance still requires a real loop CST.
        "macro_type_specifier" => {
            let name = node.child_by_field_name("name")?;
            let open = token(node, "(")?;
            let close = token(node, ")")?;
            (node.parent().is_some_and(|parent| {
                parent.kind() == "declaration" && parent.start_byte() == node.start_byte()
            }) && within_function(node))
            .then_some((name, open.start_byte()..close.end_byte()))
        }
        _ => None,
    }
}

pub(crate) fn touches_splice(source: &str, start: usize, end: usize) -> bool {
    let left = &source[..start];
    let line_start = left.rfind('\n').map_or(0, |offset| offset + 1);
    let preceding = if line_start == 0 {
        ""
    } else {
        source[..line_start - 1].rsplit('\n').next().unwrap_or("")
    };
    let line_end = source[end..]
        .find('\n')
        .map_or(source.len(), |offset| end + offset);
    std::iter::once(preceding)
        .chain(source[line_start..line_end].split('\n'))
        .any(|line| {
            line.trim_end_matches([' ', '\t', '\r', '\x0b', '\x0c'])
                .ends_with('\\')
        })
}

fn within_function(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        if parent.kind() == "function_definition" {
            return true;
        }
        node = parent;
    }
    false
}

fn statement_position(mut node: Node<'_>) -> bool {
    let offset = node.start_byte();
    while let Some(parent) = node.parent() {
        if parent.start_byte() != offset {
            return false;
        }
        match parent.kind() {
            "expression_statement" | "ERROR" => return true,
            "update_expression" | "binary_expression" | "comma_expression" => node = parent,
            _ => return false,
        }
    }
    false
}

fn parse_shadow(
    parser: &mut Parser,
    source: &str,
    candidates: &[Candidate],
) -> Result<Tree, FormatError> {
    // Keep every byte offset and physical line. This input is only for parsing.
    let mut shadow = source.as_bytes().to_vec();
    for candidate in candidates {
        let name = &mut shadow[candidate.name.clone()];
        name.fill(b' ');
        name[..5].copy_from_slice(b"while");
    }
    parser.parse(&shadow, None).ok_or_else(|| {
        FormatError::Rule("parser returned no tree for kernel loop adaptation".into())
    })
}

fn recognized(tree: &Tree, candidates: &[Candidate]) -> Vec<bool> {
    let mut accepted = vec![false; candidates.len()];
    walk(tree.root_node(), |node| {
        if node.kind() != "while_statement" || !within_function(node) {
            return;
        }
        let Ok(index) =
            candidates.binary_search_by_key(&node.start_byte(), |candidate| candidate.name.start)
        else {
            return;
        };
        let condition = node.child_by_field_name("condition");
        accepted[index] = condition.is_some_and(|node| {
            node.byte_range() == candidates[index].arguments
                && token(node, "(").is_some()
                && token(node, ")").is_some()
        }) && node.child_by_field_name("body").is_some();
    });
    accepted
}

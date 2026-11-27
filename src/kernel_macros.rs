use std::collections::HashMap;
use std::ops::Range;

use tree_sitter::{Node, Parser, Tree};

use crate::config::is_identifier;
use crate::edit::horizontal;
use crate::source::walk;
use crate::FormatError;

const OPTIONAL_TYPE_MACRO: &str = "DEFINE_OPTIONAL_TYPE";

const BUILTIN_STATEMENT_MACROS: &[&str] = &["nz_vector_push_back"];

const ATTRIBUTES: &[&str] = &[
    "__maybe_unused",
    "__init",
    "__exit",
    "__cold",
    "__always_inline",
    "noinline",
    "notrace",
    "__user",
    "__iomem",
    "__rcu",
];

const TYPE_MACROS: &[&str] = &[
    "list_entry",
    "list_entry_rcu",
    "list_entry_lockless",
    "list_first_entry",
    "list_first_entry_or_null",
    "list_last_entry",
    "hlist_entry",
    "hlist_entry_safe",
    "container_of",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Attribute,
    TypeArgument,
    DirectiveString,
    Statement,
    Field,
}

#[derive(Clone)]
pub(crate) struct Site {
    pub kind: Kind,
    pub bytes: Range<usize>,
}

pub(crate) struct Adapted {
    pub tree: Tree,
    pub loop_names: Vec<Range<usize>>,
    pub sites: Vec<Site>,
}

pub(crate) fn adapt(
    parser: &mut Parser,
    source: &str,
    original: Tree,
    statement_macros: &[String],
) -> Result<Adapted, FormatError> {
    let mut sites = if original.root_node().has_error() && source.contains('"') {
        directive_string_sites(parser, &original, source)
    } else {
        Vec::new()
    };
    if ATTRIBUTES.iter().any(|name| source.contains(name))
        || source.contains("list_")
        || source.contains("container_of")
        || source.contains(OPTIONAL_TYPE_MACRO)
        || BUILTIN_STATEMENT_MACROS
            .iter()
            .any(|name| source.contains(name))
        || !statement_macros.is_empty()
        || source.contains("define")
    {
        let mut definitions = HashMap::new();
        walk(original.root_node(), |node| {
            update_definitions(node, source, &mut definitions);
            if matches!(
                node.kind(),
                "identifier" | "type_identifier" | "field_identifier"
            ) && ATTRIBUTES.contains(&&source[node.byte_range()])
                && !in_directive(node)
            {
                sites.push(Site {
                    kind: Kind::Attribute,
                    bytes: node.byte_range(),
                });
            }
            if let Some(site) = call_site(node, source, statement_macros, &mut definitions, parser)
                .or_else(|| field_site(node, source, &mut definitions, parser))
                .or_else(|| {
                    declaration_site(node, source, statement_macros, &mut definitions, parser)
                })
            {
                sites.push(site);
            }
        });
    }
    sites.sort_unstable_by_key(|site| (site.bytes.start, std::cmp::Reverse(site.bytes.end)));
    let mut previous_end = 0;
    sites.retain(|site| {
        if site.bytes.start < previous_end
            || crate::kernel_loops::touches_splice(source, site.bytes.start, site.bytes.end)
        {
            return false;
        }
        previous_end = site.bytes.end;
        true
    });

    // Reparse using the original byte offsets. Reject tentative sites that
    // do not match the expected C structure in the adapted syntax tree.
    for _ in 0..2 {
        if sites.is_empty() {
            break;
        }
        let mut shadow = source.as_bytes().to_vec();
        for site in &sites {
            shadow[site.bytes.clone()].fill(b' ');
            match site.kind {
                Kind::Attribute => {}
                Kind::TypeArgument | Kind::DirectiveString => shadow[site.bytes.start] = b'0',
                Kind::Statement => shadow[site.bytes.start] = b';',
                Kind::Field => {
                    shadow[site.bytes.start..site.bytes.start + 4].copy_from_slice(b"_ f;")
                }
            }
        }
        let shadow =
            String::from_utf8(shadow).map_err(|error| FormatError::Rule(error.to_string()))?;
        let tree = parser.parse(&shadow, None).ok_or_else(|| {
            FormatError::Rule("parser returned no tree for kernel macro adaptation".into())
        })?;
        let (tree, loops) = crate::kernel_loops::adapt(parser, &shadow, tree)?;
        let count = sites.len();
        sites.retain(|site| recognized(tree.root_node(), &shadow, site));
        if sites.len() == count {
            if !tree.root_node().has_error() || improves_diagnostics(&original, &tree) {
                // A still-invalid tree is used solely for more accurate skip
                // diagnostics. SourceContext will reject all edits to it.
                return Ok(Adapted {
                    tree,
                    loop_names: loops,
                    sites,
                });
            }
            break;
        }
    }
    let (tree, loops) = crate::kernel_loops::adapt(parser, source, original)?;
    Ok(Adapted {
        tree,
        loop_names: loops,
        sites: Vec::new(),
    })
}

fn directive_string_sites(parser: &mut Parser, raw_tree: &Tree, source: &str) -> Vec<Site> {
    let mut sites = Vec::new();
    let mut start = 0;
    for raw_line in source.split_inclusive('\n') {
        let line_start = start;
        start += raw_line.len();
        let text = raw_line.trim_start_matches([' ', '\t']);
        let Some(rest) = text.strip_prefix('#') else {
            continue;
        };
        let rest = rest.trim_start_matches([' ', '\t']);
        let word_end = rest
            .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
            .unwrap_or(rest.len());
        if !matches!(&rest[..word_end], "if" | "elif") {
            continue;
        }
        let expression = rest[word_end..].trim_end_matches(['\r', '\n']);
        if !expression.contains('"') {
            continue;
        }
        let hash = line_start + raw_line.len() - text.len();
        if !at_directive_boundary(raw_tree.root_node(), hash) {
            continue;
        }
        let base = line_start + raw_line.len() - rest.len() + word_end;

        // The C expression grammar can distinguish literal macro arguments
        // from comments and standalone string literals on the directive.
        let prefix = "void cformat_probe(void) { if (\n";
        let probe = format!("{prefix}{expression}\n) {{}} }}");
        let Some(tree) = parser.parse(&probe, None) else {
            continue;
        };
        if tree.root_node().has_error() {
            continue;
        }
        walk(tree.root_node(), |node| {
            if node.kind() != "string_literal" || !is_macro_literal_argument(node) {
                return;
            }
            let bytes = node.byte_range();
            if bytes.start >= prefix.len() && bytes.end <= prefix.len() + expression.len() {
                sites.push(Site {
                    kind: Kind::DirectiveString,
                    bytes: base + bytes.start - prefix.len()..base + bytes.end - prefix.len(),
                });
            }
        });
    }
    sites
}

fn at_directive_boundary(root: Node<'_>, offset: usize) -> bool {
    let Some(mut node) = root.descendant_for_byte_range(offset, offset + 1) else {
        return false;
    };
    loop {
        if matches!(
            node.kind(),
            "comment"
                | "string_literal"
                | "char_literal"
                | "preproc_def"
                | "preproc_function_def"
                | "preproc_arg"
        ) {
            return false;
        }
        let Some(parent) = node.parent() else {
            return true;
        };
        node = parent;
    }
}

fn is_macro_literal_argument(node: Node<'_>) -> bool {
    node.parent()
        .filter(|parent| parent.kind() == "argument_list")
        .and_then(|args| args.parent())
        .filter(|call| call.kind() == "call_expression")
        .and_then(|call| call.child_by_field_name("function"))
        .is_some_and(|name| name.kind() == "identifier")
}

fn in_conditional_expression(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        if matches!(parent.kind(), "preproc_if" | "preproc_elif") {
            return parent.child_by_field_name("condition") == Some(node);
        }
        node = parent;
    }
    false
}

fn improves_diagnostics(original: &Tree, adapted: &Tree) -> bool {
    fn count_errors(tree: &Tree) -> usize {
        let mut errors = 0;
        walk(tree.root_node(), |node| {
            errors += usize::from(node.is_error() || node.is_missing());
        });
        errors
    }
    original.root_node().has_error() && count_errors(adapted) < count_errors(original)
}

fn call_site<'a>(
    node: Node<'_>,
    source: &'a str,
    statement_macros: &[String],
    definitions: &mut HashMap<&'a str, MacroDefinition<'a>>,
    parser: &mut Parser,
) -> Option<Site> {
    if node.kind() != "call_expression" || in_directive(node) {
        return None;
    }
    let name = node.child_by_field_name("function")?;
    let args = node.child_by_field_name("arguments")?;
    if name.kind() != "identifier" {
        return None;
    }
    let name = &source[name.byte_range()];
    if !node.has_error()
        && standalone(source, node.byte_range())
        && (BUILTIN_STATEMENT_MACROS.contains(&name)
            || statement_macros.iter().any(|entry| entry == name)
            || definitions.get_mut(name).is_some_and(|definition| {
                definition.visible_from(node) && definition.complete(parser, Kind::Statement)
            }))
    {
        return Some(Site {
            kind: Kind::Statement,
            bytes: node.byte_range(),
        });
    }
    if !TYPE_MACROS.contains(&name) {
        return None;
    }
    let mut commas = (0..args.child_count())
        .filter_map(|i| args.child(i))
        .filter(|node| node.kind() == ",");
    let span = commas.next()?.end_byte()..commas.next()?.start_byte();
    let raw = &source[span.clone()];
    let text = raw.trim_matches([' ', '\t', '\r', '\n']);
    if text.contains(['\n', '\r']) {
        return None;
    }
    let mut words = text.split_ascii_whitespace();
    if !matches!(words.next(), Some("struct" | "union" | "enum"))
        || !words.next().is_some_and(is_identifier)
        || words.next().is_some()
    {
        return None;
    }
    let start = span.start + raw.len() - raw.trim_start_matches([' ', '\t', '\r', '\n']).len();
    Some(Site {
        kind: Kind::TypeArgument,
        bytes: start..start + text.len(),
    })
}

struct MacroDefinition<'a> {
    body: &'a str,
    scope: Option<usize>,
    statement: Option<bool>,
    field: Option<bool>,
}

impl MacroDefinition<'_> {
    fn visible_from(&self, node: Node<'_>) -> bool {
        self.scope
            .is_none_or(|scope| conditional_scopes(node).any(|ancestor| ancestor.id() == scope))
    }

    fn complete(&mut self, parser: &mut Parser, kind: Kind) -> bool {
        let result = match kind {
            Kind::Statement => &mut self.statement,
            Kind::Field => &mut self.field,
            _ => unreachable!(),
        };
        *result.get_or_insert_with(|| {
            // Only accept a complete group of statements or members after
            // removing standard physical line splices from the definition.
            let body = self.body.replace("\\\r\n", "").replace("\\\n", "");
            if !body.contains([';', '}']) {
                return false;
            }
            let (prefix, suffix, container, expected) = match kind {
                Kind::Statement => (
                    "void cformat_probe(void) {",
                    "}",
                    "function_definition",
                    "compound_statement",
                ),
                Kind::Field => (
                    "struct cformat_probe {",
                    "};",
                    "struct_specifier",
                    "field_declaration_list",
                ),
                _ => unreachable!(),
            };
            let probe = format!("{prefix}\n{body}\n{suffix}");
            let Some(tree) = parser.parse(&probe, None) else {
                return false;
            };
            let root = tree.root_node();
            !root.has_error()
                && root.named_child_count() == 1
                && root.named_child(0).is_some_and(|node| {
                    node.kind() == container
                        && node.child_by_field_name("body").is_some_and(|block| {
                            block.kind() == expected
                                && block.end_byte()
                                    == probe.len() - usize::from(kind == Kind::Field)
                                && crate::source::named_children(block)
                                    .any(|child| child.kind() != "comment")
                        })
                })
        })
    }
}

fn update_definitions<'a>(
    node: Node<'_>,
    source: &'a str,
    definitions: &mut HashMap<&'a str, MacroDefinition<'a>>,
) {
    match node.kind() {
        "preproc_function_def" | "preproc_def" => {
            let Some(name) = node.child_by_field_name("name") else {
                return;
            };
            let name = &source[name.byte_range()];
            definitions.remove(name);
            if node.kind() == "preproc_function_def" && !node.has_error() {
                if let Some(value) = node.child_by_field_name("value") {
                    definitions.insert(
                        name,
                        MacroDefinition {
                            body: &source[value.byte_range()],
                            scope: conditional_scopes(node).next().map(|scope| scope.id()),
                            statement: None,
                            field: None,
                        },
                    );
                }
            }
        }
        "preproc_include" => definitions.clear(),
        "preproc_call" => {
            let Some(directive) = node.child_by_field_name("directive") else {
                return;
            };
            match source[directive.byte_range()]
                .trim_start_matches('#')
                .trim()
            {
                "undef" => {
                    if let Some(arg) = node.child_by_field_name("argument") {
                        let text = &source[arg.byte_range()];
                        let name = text
                            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                            .next()
                            .unwrap_or_default();
                        definitions.remove(name);
                    }
                }
                "include_next" | "import" => definitions.clear(),
                _ => {}
            }
        }
        _ => {}
    }
}

fn conditional_scopes(mut node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    std::iter::from_fn(move || {
        while let Some(parent) = node.parent() {
            let alternative = parent.child_by_field_name("alternative") == Some(node);
            node = parent;
            if !alternative && is_branch(parent) {
                return Some(parent);
            }
        }
        None
    })
}

fn is_branch(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "preproc_if" | "preproc_ifdef" | "preproc_elif" | "preproc_elifdef" | "preproc_else"
    )
}

fn declaration_site<'a>(
    node: Node<'_>,
    source: &'a str,
    statement_macros: &[String],
    definitions: &mut HashMap<&'a str, MacroDefinition<'a>>,
    parser: &mut Parser,
) -> Option<Site> {
    if node.kind() != "macro_type_specifier" || node.has_error() {
        return None;
    }
    let owner = node.parent()?;
    let scope = owner.parent()?;
    if !matches!(owner.kind(), "declaration" | "function_definition")
        || owner.start_byte() != node.start_byte()
        || !(scope.kind() == "translation_unit" || is_branch(scope))
        || !standalone(source, node.byte_range())
    {
        return None;
    }

    let name = &source[node.child_by_field_name("name")?.byte_range()];
    let next_line = source[node.end_byte()..].split_once('\n')?.1;
    let next_word = next_line
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .next();
    // In files relying on headers that are not preprocessed here, recognize
    // a bare declaration macro only at the boundary of a following typedef.
    let recovered_declaration =
        owner.has_error() && name == OPTIONAL_TYPE_MACRO && next_word == Some("typedef");
    if recovered_declaration
        || statement_macros.iter().any(|entry| entry == name)
        || definitions.get_mut(name).is_some_and(|definition| {
            definition.visible_from(node) && definition.complete(parser, Kind::Statement)
        })
    {
        Some(Site {
            kind: Kind::Statement,
            bytes: node.byte_range(),
        })
    } else {
        None
    }
}

fn field_site<'a>(
    node: Node<'_>,
    source: &'a str,
    definitions: &mut HashMap<&'a str, MacroDefinition<'a>>,
    parser: &mut Parser,
) -> Option<Site> {
    if node.has_error() {
        return None;
    }
    let parent = node.parent()?;
    if !matches!(parent.kind(), "field_declaration" | "ERROR")
        || parent.parent()?.kind() != "field_declaration_list"
    {
        return None;
    }
    let field = match node.kind() {
        "macro_type_specifier" => "name",
        // Recovery can merge two consecutive field macros as a single
        // declaration whose second macro is a function declarator.
        "function_declarator" => "declarator",
        _ => return None,
    };
    let name = node.child_by_field_name(field)?;
    if !is_identifier(&source[name.byte_range()]) {
        return None;
    }
    let mut bytes = node.byte_range();
    let suffix = source[bytes.end..].split('\n').next().unwrap_or("");
    let trimmed = suffix.trim_start_matches([' ', '\t']);
    if trimmed.starts_with(';') {
        bytes.end += suffix.len() - trimmed.len() + 1;
    }
    if bytes.len() >= 4
        && standalone(source, bytes.clone())
        && definitions
            .get_mut(&source[name.byte_range()])
            .is_some_and(|definition| {
                definition.visible_from(node) && definition.complete(parser, Kind::Field)
            })
    {
        Some(Site {
            kind: Kind::Field,
            bytes,
        })
    } else {
        None
    }
}

fn standalone(source: &str, bytes: Range<usize>) -> bool {
    let prefix = source[..bytes.start].rsplit('\n').next().unwrap_or("");
    let suffix = source[bytes.end..]
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_end_matches('\r');
    let suffix = suffix.trim_matches([' ', '\t']);
    let call = &source[bytes];
    horizontal(prefix)
        && (suffix.is_empty() || suffix.starts_with("//"))
        && !call.contains(['\n', '\r', '"', '\''])
        && !call.contains("/*")
        && !call.contains("//")
}

fn in_directive(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        if parent.kind().starts_with("preproc_") {
            return match parent.kind() {
                "preproc_if" | "preproc_ifdef" | "preproc_elif" | "preproc_elifdef" => {
                    node.start_position().row == parent.start_position().row
                        || ["condition", "name"]
                            .into_iter()
                            .any(|field| parent.child_by_field_name(field) == Some(node))
                }
                "preproc_else" => node.start_position().row == parent.start_position().row,
                _ => true,
            };
        }
        node = parent;
    }
    false
}

fn recognized(root: Node<'_>, shadow: &str, site: &Site) -> bool {
    let start = site.bytes.start;
    match site.kind {
        Kind::Statement | Kind::TypeArgument | Kind::DirectiveString | Kind::Field => {
            let Some(leaf) = root.descendant_for_byte_range(start, start + 1) else {
                return false;
            };
            let parent = leaf.parent().map(|parent| parent.kind());
            match site.kind {
                Kind::Statement => leaf.kind() == ";" && parent == Some("expression_statement"),
                Kind::TypeArgument => {
                    leaf.kind() == "number_literal" && parent == Some("argument_list")
                }
                Kind::DirectiveString => {
                    leaf.kind() == "number_literal"
                        && parent == Some("argument_list")
                        && in_conditional_expression(leaf)
                }
                Kind::Field => {
                    leaf.kind() == "type_identifier"
                        && leaf.parent().is_some_and(|node| {
                            node.kind() == "field_declaration"
                                && node
                                    .parent()
                                    .is_some_and(|list| list.kind() == "field_declaration_list")
                        })
                }
                Kind::Attribute => unreachable!(),
            }
        }
        Kind::Attribute => attribute_position(root, shadow, &site.bytes),
    }
}

fn attribute_position(root: Node<'_>, shadow: &str, bytes: &Range<usize>) -> bool {
    let declaration = |node: Node<'_>| {
        matches!(
            node.kind(),
            "declaration"
                | "field_declaration"
                | "type_definition"
                | "parameter_declaration"
                | "function_definition"
                | "function_declarator"
                | "pointer_declarator"
                | "abstract_pointer_declarator"
                | "struct_specifier"
                | "union_specifier"
                | "enum_specifier"
        ) && node.child_count() > 1
    };
    if let Some(mut node) = root.descendant_for_byte_range(bytes.start, bytes.end) {
        loop {
            if declaration(node)
                && (0..node.child_count())
                    .filter_map(|i| node.child(i))
                    .all(|child| child.end_byte() <= bytes.start || child.start_byte() >= bytes.end)
            {
                return true;
            }
            let Some(parent) = node.parent() else {
                break;
            };
            node = parent;
        }
    }

    let suffix = &shadow[bytes.end..];
    let next = bytes.end + suffix.len() - suffix.trim_start_matches([' ', '\t', '\r', '\n']).len();
    if next >= shadow.len() {
        return false;
    }
    let Some(mut node) = root.descendant_for_byte_range(next, next + 1) else {
        return false;
    };
    while node.start_byte() == next {
        if declaration(node) {
            return true;
        }
        let Some(parent) = node.parent() else {
            break;
        };
        node = parent;
    }
    false
}

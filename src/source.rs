use std::ops::Range;

use tree_sitter::{Node, Parser, Tree};

use crate::FormatError;

#[derive(Debug)]
pub(crate) struct Line {
    pub start: usize,
    pub indent_end: usize,
    pub content_end: usize,
    pub end: usize,
    pub protected: bool,
    pub blank: bool,
}

pub struct SourceContext<'a> {
    pub source: &'a str,
    pub tree: Tree,
    pub(crate) lines: Vec<Line>,
    pub(crate) notices: Vec<String>,
    kernel_loop_names: Vec<Range<usize>>,
    macro_sites: Vec<crate::kernel_macros::Site>,
    pub(crate) statement_macros: &'a [String],
    skip: Option<String>,
}

pub(crate) fn named_children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count()).filter_map(move |i| node.named_child(i))
}

pub(crate) fn token<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    (0..node.child_count())
        .filter_map(|i| node.child(i))
        .find(|child| child.kind() == kind)
}

pub(crate) fn walk(node: Node<'_>, mut visit: impl FnMut(Node<'_>)) {
    let mut cursor = node.walk();
    loop {
        visit(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

impl<'a> SourceContext<'a> {
    pub(crate) fn parse(
        source: &'a str,
        statement_macros: &'a [String],
    ) -> Result<Self, FormatError> {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_c::LANGUAGE.into())
            .map_err(|error| FormatError::Rule(error.to_string()))?;
        let tree = parser
            .parse(source, None)
            .ok_or_else(|| FormatError::Rule("parser returned no tree".into()))?;
        let crate::kernel_macros::Adapted {
            tree,
            loop_names: kernel_loop_names,
            sites: macro_sites,
        } = crate::kernel_macros::adapt(&mut parser, source, tree, statement_macros)?;
        let mut start = 0;
        let lines = source
            .split_inclusive('\n')
            .map(|raw| {
                let content = raw
                    .strip_suffix('\n')
                    .map(|line| line.strip_suffix('\r').unwrap_or(line))
                    .unwrap_or(raw);
                let indent = content
                    .bytes()
                    .take_while(|b| matches!(b, b' ' | b'\t'))
                    .count();
                let line = Line {
                    start,
                    indent_end: start + indent,
                    content_end: start + content.len(),
                    end: start + raw.len(),
                    protected: false,
                    blank: content.as_bytes()[indent..]
                        .iter()
                        .all(|byte| matches!(byte, b' ' | b'\t' | 0x0b | 0x0c)),
                };
                start = line.end;
                line
            })
            .collect();
        let skip = if tree.root_node().has_error() {
            Some(syntax_diagnostic(&tree, source))
        } else if ["??/", "??=", "??<", "??>", "??(", "??)"]
            .iter()
            .any(|text| source.contains(text))
        {
            Some("possible C trigraph changes physical lines or directives".into())
        } else if source
            .split_inclusive('\n')
            .any(|line| line.strip_suffix("\r\n").unwrap_or(line).contains('\r'))
        {
            Some("bare carriage return is unsupported".into())
        } else {
            None
        };
        let mut context = Self {
            source,
            tree,
            lines,
            notices: Vec::new(),
            kernel_loop_names,
            macro_sites,
            statement_macros,
            skip,
        };
        if context.skip.is_none() {
            context.protect();
        }
        Ok(context)
    }

    pub(crate) fn skip_reason(&self) -> Option<&str> {
        self.skip.as_deref()
    }

    pub(crate) fn row(&self, offset: usize) -> usize {
        self.lines
            .partition_point(|line| line.start <= offset)
            .saturating_sub(1)
    }

    pub(crate) fn rows(&self, node: Node<'_>) -> Range<usize> {
        self.row(node.start_byte())..self.row(node.end_byte().saturating_sub(1)) + 1
    }

    pub(crate) fn token_range(&self, node: Node<'_>) -> Range<usize> {
        if node.kind() == "while" {
            if let Ok(index) = self
                .kernel_loop_names
                .binary_search_by_key(&node.start_byte(), |name| name.start)
            {
                return self.kernel_loop_names[index].clone();
            }
        }
        node.byte_range()
    }

    pub(crate) fn same_adapted_tokens(&self, after: &SourceContext<'_>) -> bool {
        self.macro_sites
            .iter()
            .map(|site| (site.kind, &self.source[site.bytes.clone()]))
            .eq(after
                .macro_sites
                .iter()
                .map(|site| (site.kind, &after.source[site.bytes.clone()])))
    }

    pub(crate) fn start_with_attributes(&self, mut start: usize) -> usize {
        let index = self
            .macro_sites
            .partition_point(|site| site.bytes.end <= start);
        for site in self.macro_sites[..index].iter().rev() {
            if site.kind != crate::kernel_macros::Kind::Attribute
                || !crate::edit::horizontal(&self.source[site.bytes.end..start])
            {
                break;
            }
            start = site.bytes.start;
        }
        start
    }

    pub(crate) fn end_with_attributes(&self, mut end: usize, before: usize) -> usize {
        let index = self
            .macro_sites
            .partition_point(|site| site.bytes.start < end);
        for site in &self.macro_sites[index..] {
            if site.kind != crate::kernel_macros::Kind::Attribute
                || site.bytes.end > before
                || !crate::edit::horizontal(&self.source[end..site.bytes.start])
            {
                break;
            }
            end = site.bytes.end;
        }
        end
    }

    fn protect(&mut self) {
        let mut ranges = Vec::new();
        let mut comments = Vec::new();
        let mut uncertain = false;
        let mut uncertain_ranges = Vec::new();
        walk(self.tree.root_node(), |node| match node.kind() {
            "comment" => {
                ranges.push(self.rows(node));
                comments.push(node.byte_range());
            }
            "string_literal" | "char_literal" | "system_lib_string" => ranges.push(self.rows(node)),
            "preproc_function_def" | "preproc_def" | "preproc_include" | "preproc_call" => {
                ranges.push(self.rows(node))
            }
            "gnu_asm_expression"
            | "attribute_specifier"
            | "ms_declspec_modifier"
            | "attributed_statement" => {
                uncertain_ranges.push(self.rows(node));
            }
            "compound_statement"
                if node
                    .parent()
                    .is_some_and(|parent| parent.kind() == "parenthesized_expression") =>
            {
                uncertain_ranges.push(self.rows(node.parent().unwrap()))
            }
            "function_definition"
                if node.parent().is_some_and(|parent| {
                    parent.kind() != "translation_unit" && !parent.kind().starts_with("preproc_")
                }) =>
            {
                uncertain = true
            }
            "macro_type_specifier" => uncertain_ranges.push(self.rows(node)),
            "call_expression"
                if node.child_by_field_name("function").is_some_and(|callee| {
                    let name = &self.source[callee.byte_range()];
                    name.contains("for_each") || name.ends_with("_foreach")
                }) =>
            {
                uncertain_ranges.push(self.rows(node))
            }
            _ => {}
        });
        if uncertain {
            self.skip =
                Some("nested function or macro-generated block has uncertain structure".into());
            return;
        }
        if !uncertain_ranges.is_empty() {
            self.notices
                .push("kept syntax with uncertain GNU or macro structure".into());
            ranges.extend(uncertain_ranges);
        }

        // Match markers only in actual comment tokens. Track each tool
        // separately so overlapping off/on regions stay protected.
        let mut clang_off = None;
        let mut cformat_off = None;
        for comment in &comments {
            let mut words = self.source[comment.clone()]
                .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-' && ch != '_')
                .filter(|word| !word.is_empty());
            let mut previous = "";
            for word in &mut words {
                let state = match previous {
                    "clang-format" => Some(&mut clang_off),
                    "cformat" => Some(&mut cformat_off),
                    _ => None,
                };
                if let Some(state) = state {
                    match word {
                        "off" => {
                            state.get_or_insert(self.row(comment.start));
                        }
                        "on" => {
                            if let Some(start) = state.take() {
                                ranges.push(start..self.row(comment.end - 1) + 1);
                            }
                        }
                        _ => {}
                    }
                }
                previous = word;
            }
        }
        for start in [clang_off, cformat_off].into_iter().flatten() {
            ranges.push(start..self.lines.len());
        }

        let mut continuation = false;
        let mut comment_index = 0;
        let mut directive_lines = vec![false; self.lines.len()];
        let mut transitions = vec![""; self.lines.len()];
        let mut tokens = vec![Vec::new(); self.lines.len()];
        let mut directive_chain = false;
        let mut preceding = None;
        for (row, line) in self.lines.iter().enumerate() {
            let content = &self.source[line.start..line.content_end];
            let trimmed = content.trim_end_matches([' ', '\t', '\x0b', '\x0c']);
            let unspliced = trimmed.strip_suffix('\\');
            let splice = unspliced.is_some();
            if continuation
                && matches!(
                    (preceding, content.as_bytes().first()),
                    (Some(b'/'), Some(b'/' | b'*')) | (Some(b'*'), Some(b'/'))
                )
            {
                self.skip = Some("physical splice can form a C comment delimiter".into());
                return;
            }
            if let Some(fragment) = unspliced {
                if let Some(last) = fragment.as_bytes().last() {
                    preceding = Some(*last);
                }
            } else {
                preceding = None;
            }
            if continuation && directive_chain {
                directive_lines[row] = true;
            }
            if splice || continuation {
                ranges.push(row..row + 1);
            }
            let mut prefix = line.start;
            loop {
                let rest = &self.source[prefix..line.content_end];
                prefix += rest.len() - rest.trim_start_matches([' ', '\t', '\x0b', '\x0c']).len();
                while comments
                    .get(comment_index)
                    .is_some_and(|comment| comment.end <= prefix)
                {
                    comment_index += 1;
                }
                match comments.get(comment_index) {
                    Some(comment) if comment.start <= prefix && comment.end <= line.content_end => {
                        prefix = comment.end;
                    }
                    Some(comment) if comment.start <= prefix => {
                        prefix = line.content_end;
                        break;
                    }
                    _ => break,
                }
            }
            if !continuation && splice && prefix == line.content_end.saturating_sub(1) {
                // A splice can move the first preprocessing token to the next
                // physical line. Reject when that token starts a directive.
                if self.lines.get(row + 1).is_some_and(|next| {
                    let text = self.source[next.indent_end..next.content_end].trim_start();
                    text.starts_with('#') || text.starts_with("%:")
                }) {
                    self.skip =
                        Some("preprocessing directive starts after a physical splice".into());
                    return;
                }
            }
            let rest = &self.source[prefix..line.content_end];
            if !continuation {
                directive_chain = false;
                if let Some(directive) = rest.strip_prefix('#').or_else(|| rest.strip_prefix("%:"))
                {
                    ranges.push(row..row + 1);
                    directive_lines[row] = true;
                    directive_chain = true;
                    // Standard tokens are also represented by the CST. Track
                    // lexical conditional groups for alternative spellings.
                    let name = directive
                        .trim_start()
                        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                        .next()
                        .unwrap_or_default();
                    transitions[row] = match name {
                        "if" | "ifdef" | "ifndef" => "open",
                        "elif" | "elifdef" | "elifndef" | "else" => "branch",
                        "endif" => "close",
                        _ => "",
                    };
                }
            }
            continuation = splice;
        }
        if transitions.iter().any(|&transition| !transition.is_empty()) {
            walk(self.tree.root_node(), |node| {
                let delimiter = match node.kind() {
                    "(" => b'(',
                    ")" => b')',
                    "[" => b'[',
                    "]" => b']',
                    "{" => b'{',
                    "}" => b'}',
                    _ => return,
                };
                let row = self.row(node.start_byte());
                if !directive_lines[row] {
                    tokens[row].push(delimiter);
                }
            });
            if !balanced_branches(&transitions, &tokens) {
                self.skip = Some(
                    "conditional compilation branches have uncertain delimiter balance".into(),
                );
            }
        }
        for range in ranges {
            if let Some(lines) = self.lines.get_mut(range) {
                for line in lines {
                    line.protected = true;
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct SyntaxIssue {
    /// One-based physical line where parsing failed.
    pub line: usize,
    /// One-based byte column on the line.
    pub column: usize,
    /// Last physical line covered by the parser error, inclusive.
    pub end_line: usize,
    pub detail: String,
}

/// Locate syntax problems in the original source after supported kernel
/// syntax adaptations. Returns at most the requested number of sites.
pub fn inspect_syntax(source: &str, limit: usize) -> Result<Vec<SyntaxIssue>, FormatError> {
    inspect_syntax_with_macros(source, &[], limit)
}

/// Locate syntax problems using the same statement-macro settings as formatting.
pub fn inspect_syntax_with_config(
    source: &str,
    config: &crate::Config,
    limit: usize,
) -> Result<Vec<SyntaxIssue>, FormatError> {
    inspect_syntax_with_macros(source, &config.rules.statement_macros, limit)
}

fn inspect_syntax_with_macros(
    source: &str,
    statement_macros: &[String],
    limit: usize,
) -> Result<Vec<SyntaxIssue>, FormatError> {
    let context = SourceContext::parse(source, statement_macros)?;
    Ok(syntax_issues(&context.tree, source, limit))
}

fn syntax_issues(tree: &Tree, source: &str, limit: usize) -> Vec<SyntaxIssue> {
    const MAX_PREVIEW_CHARS: usize = 48;

    let mut sites = Vec::new();
    if !tree.root_node().has_error() || limit == 0 {
        return sites;
    }
    walk(tree.root_node(), |node| {
        if sites.len() == limit {
            return;
        }
        let detail = if node.is_missing() {
            format!("expected {:?}", node.kind())
        } else if node.is_error() {
            // Prefer the nested sites when recovery wrapped a large region in
            // an ERROR node. They are usually closer to the triggering syntax.
            if (0..node.child_count()).any(|i| node.child(i).is_some_and(|child| child.has_error()))
            {
                return;
            }
            let preview: String = source[node.byte_range()]
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(MAX_PREVIEW_CHARS)
                .collect();
            if preview.is_empty() {
                "unexpected syntax".into()
            } else {
                format!("unexpected syntax near {preview:?}")
            }
        } else {
            return;
        };
        let position = node.start_position();
        let end = node.end_position();
        let end_row = if end.column == 0 && end.row > position.row {
            end.row - 1
        } else {
            end.row
        };
        let issue = SyntaxIssue {
            line: position.row + 1,
            column: position.column + 1,
            end_line: end_row + 1,
            detail,
        };
        if sites.last() != Some(&issue) {
            sites.push(issue);
        }
    });
    sites
}

fn syntax_diagnostic(tree: &Tree, source: &str) -> String {
    const MAX_SITES: usize = 3;
    let sites = syntax_issues(tree, source, MAX_SITES + 1);
    let mut message = String::from("Tree-sitter could not parse C before preprocessing");
    if !sites.is_empty() {
        message.push_str(" at ");
        use std::fmt::Write as _;
        for (i, site) in sites.iter().take(MAX_SITES).enumerate() {
            if i > 0 {
                message.push_str(", ");
            }
            write!(
                message,
                "line {}, column {} ({})",
                site.line, site.column, site.detail
            )
            .expect("writing to a String is infallible");
        }
        if sites.len() > MAX_SITES {
            message.push_str(", …");
        }
    }
    message
}

fn balanced_branches(transitions: &[&str], tokens: &[Vec<u8>]) -> bool {
    let mut branches = Vec::<Vec<u8>>::new();
    for (&transition, tokens) in transitions.iter().zip(tokens) {
        match transition {
            "open" => branches.push(Vec::new()),
            "branch" | "close" => {
                if branches.last().is_none_or(|branch| !branch.is_empty()) {
                    return false;
                }
                if transition == "close" {
                    branches.pop();
                }
            }
            _ => {}
        }
        if let Some(branch) = branches.last_mut() {
            for &token in tokens {
                let expected = match token {
                    b'(' => b')',
                    b'[' => b']',
                    b'{' => b'}',
                    _ => {
                        if branch.pop() != Some(token) {
                            return false;
                        }
                        continue;
                    }
                };
                branch.push(expected);
            }
        }
    }
    branches.is_empty()
}

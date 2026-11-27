use std::ops::Range;

use tree_sitter::Node;

use crate::config::{ContinuationStyle, Indentation, TabConversion, TabStyle, UseTab};
use crate::source::{named_children, token, walk};
use crate::{FormatError, FormatRule, RuleId, SourceContext, TextEdit};

pub(crate) fn columns(prefix: &str, tab: usize) -> usize {
    prefix.bytes().fold(0, |col, byte| {
        if byte == b'\t' {
            col + tab - col % tab
        } else {
            col + 1
        }
    })
}

fn padding(columns: usize, tabs: usize, tab_width: usize) -> String {
    "\t".repeat(tabs) + &" ".repeat(columns - tabs * tab_width)
}

pub(crate) struct TabConversionRule<'a> {
    options: &'a TabConversion,
}

impl<'a> TabConversionRule<'a> {
    pub(crate) fn new(options: &'a TabConversion) -> Self {
        Self { options }
    }
}

impl FormatRule for TabConversionRule<'_> {
    fn id(&self) -> RuleId {
        RuleId::TabConversion
    }

    fn generate_edits(&self, ctx: &SourceContext<'_>) -> Result<Vec<TextEdit>, FormatError> {
        let tab = self.options.tab_width.expect("validated tab width");
        let style = self.options.style.expect("validated tab style");
        Ok(ctx
            .lines
            .iter()
            .filter(|line| !line.protected && !line.blank)
            .filter_map(|line| {
                let range = line.start..line.indent_end;
                let col = columns(&ctx.source[range.clone()], tab);
                let tabs = if matches!(style, TabStyle::Tab) {
                    col / tab
                } else {
                    0
                };
                prefix_edit(ctx, range, padding(col, tabs, tab), self.id())
            })
            .collect())
    }
}

fn prefix_edit(
    ctx: &SourceContext<'_>,
    range: Range<usize>,
    replacement: String,
    rule: RuleId,
) -> Option<TextEdit> {
    (ctx.source[range.clone()] != replacement).then(|| TextEdit::new(ctx, range, replacement, rule))
}

pub(crate) struct IndentationRule<'a> {
    options: &'a Indentation,
    lock_control_headers: bool,
}

impl<'a> IndentationRule<'a> {
    pub(crate) fn new(options: &'a Indentation, lock_control_headers: bool) -> Self {
        Self {
            options,
            lock_control_headers,
        }
    }
}

impl FormatRule for IndentationRule<'_> {
    fn id(&self) -> RuleId {
        RuleId::Indentation
    }

    fn generate_edits(&self, ctx: &SourceContext<'_>) -> Result<Vec<TextEdit>, FormatError> {
        let mut plan = Plan {
            ctx,
            options: self.options,
            width: self.options.indent_width.expect("validated indent width"),
            tab: self.options.tab_width.expect("validated tab width"),
            lock_control_headers: self.lock_control_headers,
            groups: Vec::new(),
            blocked: vec![false; ctx.lines.len()],
            depth: 0,
        };
        plan.visit(ctx.tree.root_node(), 0, None)?;
        Ok(plan
            .groups
            .into_iter()
            .filter(|(rows, _)| !plan.blocked[rows.clone()].iter().any(|&blocked| blocked))
            .flat_map(|(_, edits)| edits)
            .collect())
    }
}

pub(crate) fn has_multiline_header(ctx: &SourceContext<'_>) -> bool {
    let mut found = false;
    walk(ctx.tree.root_node(), |node| {
        if let Some((keyword, _, close)) = crate::whitespace::header(node) {
            found |= ctx.row(keyword.start_byte()) != ctx.row(close.start_byte());
        }
    });
    found
}

struct Plan<'a, 's> {
    ctx: &'a SourceContext<'s>,
    options: &'a Indentation,
    width: usize,
    tab: usize,
    lock_control_headers: bool,
    groups: Vec<(Range<usize>, Vec<TextEdit>)>,
    blocked: Vec<bool>,
    depth: usize,
}

impl Plan<'_, '_> {
    fn visit(
        &mut self,
        node: Node<'_>,
        level: usize,
        case_level: Option<usize>,
    ) -> Result<(), FormatError> {
        if self.depth >= 256 {
            return Err(FormatError::Rule(
                "C structure exceeds indentation depth limit".into(),
            ));
        }
        self.depth += 1;
        let result = self.structure(node, level, case_level);
        self.depth -= 1;
        result
    }

    fn structure(
        &mut self,
        node: Node<'_>,
        level: usize,
        case_level: Option<usize>,
    ) -> Result<(), FormatError> {
        match node.kind() {
            "translation_unit" => {
                for child in named_children(node) {
                    self.visit(child, level, None)?;
                }
            }
            "compound_statement" | "field_declaration_list" | "enumerator_list" => {
                if let Some(open) = token(node, "{") {
                    self.unit(open.byte_range(), level);
                }
                if !(self.options.preserve_struct_member_indentation
                    && node.kind() == "field_declaration_list"
                    && node
                        .parent()
                        .is_some_and(|parent| parent.kind() == "struct_specifier"))
                {
                    for child in named_children(node) {
                        self.visit(child, level + 1, case_level)?;
                    }
                }
                if let Some(close) = token(node, "}") {
                    self.unit(close.byte_range(), level);
                }
            }
            "function_definition" => {
                let Some(body) = node.child_by_field_name("body") else {
                    return Ok(());
                };
                // Old-style definitions have free-standing declarations between
                // the declarator and body. Treat the entire definition as opaque.
                if !named_children(node)
                    .take_while(|child| *child != body)
                    .any(|child| child.kind() == "declaration")
                {
                    self.unit(node.start_byte()..body.start_byte(), level);
                    self.visit(body, level, None)?;
                }
            }
            "if_statement" | "for_statement" | "while_statement" | "switch_statement"
            | "do_statement" => {
                let Some(body) = crate::whitespace::body(node) else {
                    return Ok(());
                };
                let Some((keyword, _, close)) = crate::whitespace::header(node) else {
                    return Ok(());
                };
                if node.kind() == "switch_statement"
                    && self.options.indent_case_labels.is_none()
                    && !self.options.labels_only
                {
                    self.keep_multiline_start(node);
                    return Ok(());
                }
                let first = self.ctx.row(keyword.start_byte());
                let multiline = first != self.ctx.row(close.start_byte());
                if self.lock_control_headers && multiline {
                    self.blocked[first] = true;
                }
                if node.kind() == "do_statement" {
                    if let Some(start) = token(node, "do") {
                        self.unit(start.byte_range(), level);
                    }
                } else if !self.lock_control_headers
                    || self.ctx.row(keyword.start_byte()) == self.ctx.row(close.start_byte())
                {
                    self.unit(keyword.start_byte()..close.end_byte(), level);
                }
                let body_level = level + usize::from(body.kind() != "compound_statement");
                let case_level = if node.kind() == "switch_statement" {
                    self.options
                        .indent_case_labels
                        .map(|indent| level + usize::from(indent))
                } else {
                    case_level
                };
                self.visit(body, body_level, case_level)?;
                if let Some(alternative) = node.child_by_field_name("alternative") {
                    self.visit(alternative, level, case_level)?;
                }
                if node.kind() == "do_statement"
                    && (!self.lock_control_headers
                        || self.ctx.row(keyword.start_byte()) == self.ctx.row(close.start_byte()))
                {
                    self.unit(keyword.start_byte()..node.end_byte(), level);
                }
            }
            "else_clause" => {
                if let Some(start) = token(node, "else") {
                    self.unit(start.byte_range(), level);
                }
                if let Some(body) = named_children(node).find(|child| child.kind() != "comment") {
                    let level = level
                        + usize::from(!matches!(
                            body.kind(),
                            "compound_statement" | "if_statement"
                        ));
                    self.visit(body, level, case_level)?;
                }
            }
            "case_statement" => {
                if let Some(colon) = token(node, ":") {
                    if let Some(case_indent) = case_level {
                        let target = self.case_columns(node, case_indent);
                        self.plan_unit(node.start_byte()..colon.end_byte(), target);
                    }
                    if case_level.is_some() || self.options.labels_only {
                        for child in named_children(node)
                            .filter(|child| child.start_byte() >= colon.end_byte())
                        {
                            self.visit(
                                child,
                                case_level.map_or(level, |case_indent| case_indent + 1),
                                case_level,
                            )?;
                        }
                    }
                }
            }
            "labeled_statement" => {
                if let (Some(indent), Some(colon)) =
                    (self.options.indent_goto_labels, token(node, ":"))
                {
                    let label_level = if !indent {
                        0
                    } else if self.options.clang_style {
                        level.saturating_sub(1)
                    } else {
                        level
                    };
                    self.plan_unit(
                        node.start_byte()..colon.end_byte(),
                        label_level * self.width,
                    );
                    for child in
                        named_children(node).filter(|child| child.start_byte() >= colon.end_byte())
                    {
                        self.visit(child, level, case_level)?;
                    }
                } else {
                    self.keep_multiline_start(node);
                }
            }
            "preproc_if" | "preproc_ifdef" | "preproc_elif" | "preproc_elifdef"
            | "preproc_else" => {
                let condition = node
                    .child_by_field_name("condition")
                    .or_else(|| node.child_by_field_name("name"));
                for child in named_children(node).filter(|child| Some(*child) != condition) {
                    self.visit(child, level, case_level)?;
                }
            }
            "comment" => {}
            kind if kind.starts_with("preproc_") => {}
            "declaration" | "type_definition" | "field_declaration" | "struct_specifier"
            | "union_specifier" | "enum_specifier" => {
                if !opaque(node) {
                    if let Some(list) = aggregate_body(node) {
                        self.unit(node.start_byte()..list.start_byte(), level);
                        self.visit(list, level, case_level)?;
                    } else {
                        self.unit(node.byte_range(), level);
                    }
                } else {
                    self.keep_multiline_start(node);
                }
            }
            _ if !opaque(node) => self.unit(node.byte_range(), level),
            _ => self.keep_multiline_start(node),
        }
        Ok(())
    }

    fn keep_multiline_start(&mut self, node: Node<'_>) {
        let rows = self.ctx.rows(node);
        if rows.len() > 1 {
            self.blocked[rows.start] = true;
        }
    }

    fn case_columns(&self, mut node: Node<'_>, level: usize) -> usize {
        if self.options.labels_only {
            while let Some(parent) = node.parent() {
                if parent.kind() == "switch_statement" {
                    let line = &self.ctx.lines[self.ctx.row(parent.start_byte())];
                    let base = columns(&self.ctx.source[line.start..line.indent_end], self.tab);
                    return base
                        + self.width * usize::from(self.options.indent_case_labels == Some(true));
                }
                node = parent;
            }
        }
        level * self.width
    }

    fn unit(&mut self, range: Range<usize>, level: usize) {
        if !self.options.labels_only {
            self.plan_unit(range, level * self.width);
        }
    }

    fn plan_unit(&mut self, mut range: Range<usize>, target: usize) {
        range.start = self.ctx.start_with_attributes(range.start);
        let row = self.ctx.row(range.start);
        let first = &self.ctx.lines[row];
        let text = self.ctx.source[range.clone()].trim_end_matches([' ', '\t', '\r', '\n']);
        if text.is_empty() {
            return;
        }
        let last = self.ctx.row(range.start + text.len() - 1);
        if first.indent_end != range.start {
            if row != last {
                self.blocked[row] = true;
            }
            return;
        }
        if first.protected {
            return;
        }
        let original = columns(&self.ctx.source[first.start..first.indent_end], self.tab);
        let mut edits = Vec::new();
        if matches!(self.options.continuation_style, ContinuationStyle::Relative) {
            let delta = target as isize - original as isize;
            let rows = &self.ctx.lines[row + 1..=last];
            if rows.iter().any(|line| {
                if line.blank {
                    return false;
                }
                let old = columns(&self.ctx.source[line.start..line.indent_end], self.tab);
                (line.protected && delta != 0) || old.checked_add_signed(delta).is_none()
            }) {
                return;
            }
            for line in rows.iter().filter(|line| !line.protected && !line.blank) {
                let old = columns(&self.ctx.source[line.start..line.indent_end], self.tab);
                let col = old
                    .checked_add_signed(delta)
                    .expect("validated continuation column");
                edits.extend(self.edit(line.start..line.indent_end, col, target));
            }
        } else if row != last && target != original {
            return;
        }
        edits.extend(self.edit(first.start..first.indent_end, target, target));
        if !edits.is_empty() {
            self.groups.push((row..last + 1, edits));
        }
    }

    fn edit(&self, range: Range<usize>, col: usize, structural: usize) -> Option<TextEdit> {
        let tabs = match self.options.use_tab {
            Some(UseTab::Always) => col / self.tab,
            Some(UseTab::ForIndentation) => col.min(structural) / self.tab,
            Some(UseTab::Preserve) => {
                let original = &self.ctx.source[range.clone()];
                if columns(original, self.tab) == col {
                    return None;
                }
                if original.contains('\t') {
                    col.min(structural) / self.tab
                } else {
                    0
                }
            }
            _ => 0,
        };
        prefix_edit(
            self.ctx,
            range,
            padding(col, tabs, self.tab),
            RuleId::Indentation,
        )
    }
}

fn aggregate_body(node: Node<'_>) -> Option<Node<'_>> {
    let aggregate = |node: Node<'_>| {
        matches!(
            node.kind(),
            "struct_specifier" | "union_specifier" | "enum_specifier"
        )
    };
    if aggregate(node) {
        node.child_by_field_name("body")
    } else {
        named_children(node)
            .find(|child| aggregate(*child))
            .and_then(|child| child.child_by_field_name("body"))
    }
}

fn opaque(node: Node<'_>) -> bool {
    let mut found = false;
    walk(node, |child| {
        found |= matches!(
            child.kind(),
            "initializer_list"
                | "compound_statement"
                | "gnu_asm_expression"
                | "attribute_specifier"
                | "attributed_statement"
                | "ms_declspec_modifier"
                | "macro_type_specifier"
        );
    });
    found
}

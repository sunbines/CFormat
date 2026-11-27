use crate::config::{TabStyle, UseTab};
use crate::indentation::columns;
use crate::{Config, Diagnostic, FormatError, FormatResult};

/// Format leading whitespace without parsing or validating C syntax.
pub fn format_linewise(source: &str, config: &Config) -> Result<FormatResult, FormatError> {
    config.validate()?;
    if source.starts_with('\u{feff}') {
        return Err(FormatError::Rule("UTF-8 BOM is unsupported".into()));
    }
    let rules = &config.rules;
    let indent = &rules.indentation;
    let tabs = &rules.tab_conversion;
    let structural =
        indent.enabled && !indent.labels_only && !indent.preserve_struct_member_indentation;
    let ignored = rules.brace_wrapping.enabled
        || rules.whitespace.enabled
        || (rules.pointer_alignment.enabled
            && !matches!(
                rules.pointer_alignment.style,
                crate::config::PointerStyle::Preserve
            ))
        || (indent.enabled
            && (!structural
                || indent.indent_case_labels.is_some()
                || indent.indent_goto_labels.is_some()));
    let diagnostics = ignored.then(|| Diagnostic {
        message: "line-only mode applies leading whitespace rules and leaves syntax-based layout unchanged".into(),
    }).into_iter().collect();
    if !structural && !tabs.enabled {
        return Ok(crate::result(source, source.to_owned(), false, diagnostics));
    }

    let tab_width = indent
        .tab_width
        .filter(|_| structural)
        .or(tabs.tab_width)
        .unwrap_or(4);
    let width = indent.indent_width.unwrap_or(4);
    let mut state = Layout::default();
    let mut output = String::with_capacity(source.len());
    let mut lines = source.split_inclusive('\n').peekable();
    while let Some(first) = lines.next() {
        let initial_depth = state.depth;
        let disabled = state.clang_off || state.cformat_off;
        let mut physical = content(first);
        if let Some(fragment) = splice_prefix(physical).filter(|_| lines.peek().is_some()) {
            let mut logical = String::from(fragment);
            output.push_str(first);
            while let Some(raw) = lines.next() {
                physical = content(raw);
                output.push_str(raw);
                if let Some(fragment) = splice_prefix(physical).filter(|_| lines.peek().is_some()) {
                    logical.push_str(fragment);
                } else {
                    logical.push_str(physical);
                    break;
                }
            }
            state.scan(&logical);
            continue;
        }

        let scanned = state.scan(physical);
        let existing = physical.len() - physical.trim_start_matches([' ', '\t']).len();
        if disabled
            || scanned.protected
            || existing == physical.len()
            || (structural
                && (state.uncertain || initial_depth.parens > 0 || initial_depth.brackets > 0))
        {
            output.push_str(first);
            continue;
        }

        let prefix = &physical[..existing];
        let original_columns = columns(prefix, tab_width);
        let target = if structural {
            initial_depth.braces.saturating_sub(scanned.leading_closes) * width
        } else {
            original_columns
        };
        let use_tabs = if structural {
            match indent.use_tab {
                Some(UseTab::Never) => false,
                Some(UseTab::ForIndentation | UseTab::Always) => true,
                _ if target == original_columns => {
                    output.push_str(first);
                    continue;
                }
                _ => prefix.contains('\t'),
            }
        } else {
            matches!(tabs.style, Some(TabStyle::Tab))
        };

        let count = if use_tabs { target / tab_width } else { 0 };
        output.extend(std::iter::repeat_n('\t', count));
        output.extend(std::iter::repeat_n(' ', target - count * tab_width));
        output.push_str(&first[existing..]);
    }
    Ok(crate::result(source, output, false, diagnostics))
}

fn content(line: &str) -> &str {
    line.strip_suffix('\n').map_or(line, |without_lf| {
        without_lf.strip_suffix('\r').unwrap_or(without_lf)
    })
}

fn splice_prefix(line: &str) -> Option<&str> {
    line.trim_end_matches([' ', '\t', '\x0b', '\x0c'])
        .strip_suffix('\\')
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Depth {
    braces: usize,
    parens: usize,
    brackets: usize,
}

#[derive(Default)]
struct Layout {
    depth: Depth,
    block_comment: bool,
    clang_off: bool,
    cformat_off: bool,
    branches: Vec<Branch>,
    uncertain: bool,
}

struct Branch {
    entry: Depth,
    exit: Option<Depth>,
    saw_else: bool,
    disagree: bool,
}

impl Branch {
    fn note_exit(&mut self, depth: Depth) {
        self.disagree |= self.exit.is_some_and(|previous| previous != depth);
        self.exit = Some(depth);
    }
}

#[derive(Default)]
struct Scanned {
    protected: bool,
    leading_closes: usize,
}

impl Layout {
    fn scan(&mut self, line: &str) -> Scanned {
        let mut result = Scanned::default();
        let mut first = true;
        let mut closing_prefix = true;
        let mut directive = None;
        let mut i = 0;
        let bytes = line.as_bytes();

        while i < bytes.len() {
            let rest = &bytes[i..];
            if self.block_comment || rest.starts_with(b"/*") {
                let body = if self.block_comment { i } else { i + 2 };
                result.protected = true;
                if let Some(end) = line[body..].find("*/") {
                    self.markers(&line[body..body + end]);
                    self.block_comment = false;
                    i = body + end + 2;
                } else {
                    self.markers(&line[body..]);
                    self.block_comment = true;
                    break;
                }
                continue;
            }
            if rest.starts_with(b"//") {
                self.markers(&line[i + 2..]);
                result.protected = true;
                break;
            }
            if rest[0].is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if first {
                let marker = if rest.starts_with(b"#") {
                    1
                } else if rest.starts_with(b"%:") {
                    2
                } else {
                    0
                };
                if marker != 0 {
                    let text = line[i + marker..].trim_start_matches([' ', '\t']);
                    directive = text
                        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                        .next();
                    result.protected = true;
                }
                first = false;
            }
            let byte = rest[0];
            if matches!(byte, b'"' | b'\'') {
                result.protected = true;
                closing_prefix = false;
                i += 1;
                while i < bytes.len() {
                    let ch = bytes[i];
                    i += 1;
                    if ch == byte {
                        break;
                    }
                    if ch == b'\\' {
                        i = (i + 1).min(bytes.len());
                    }
                }
                continue;
            }
            if directive.is_some() {
                i += 1;
                continue;
            }

            let (symbol, length) = if rest.starts_with(b"<%") {
                (b'{', 2)
            } else if rest.starts_with(b"%>") {
                (b'}', 2)
            } else if rest.starts_with(b"<:") {
                (b'[', 2)
            } else if rest.starts_with(b":>") {
                (b']', 2)
            } else {
                (byte, 1)
            };
            if symbol == b'}' && closing_prefix {
                result.leading_closes += 1;
            } else {
                closing_prefix = false;
            }
            match symbol {
                b'{' => self.depth.braces += 1,
                b'}' => self.depth.braces = self.depth.braces.saturating_sub(1),
                b'(' => self.depth.parens += 1,
                b')' => self.depth.parens = self.depth.parens.saturating_sub(1),
                b'[' => self.depth.brackets += 1,
                b']' => self.depth.brackets = self.depth.brackets.saturating_sub(1),
                _ => {}
            }
            i += length;
        }
        if let Some(directive) = directive {
            self.directive(directive);
        }
        result
    }

    fn directive(&mut self, name: &str) {
        match name {
            "if" | "ifdef" | "ifndef" => self.branches.push(Branch {
                entry: self.depth,
                exit: None,
                saw_else: false,
                disagree: false,
            }),
            "elif" | "elifdef" | "elifndef" | "else" => {
                if let Some(branch) = self.branches.last_mut() {
                    branch.note_exit(self.depth);
                    self.uncertain |= branch.saw_else;
                    branch.saw_else = name == "else";
                    self.depth = branch.entry;
                } else {
                    self.uncertain = true;
                }
            }
            "endif" => {
                if let Some(mut branch) = self.branches.pop() {
                    branch.note_exit(self.depth);
                    if !branch.saw_else {
                        branch.note_exit(branch.entry);
                    }
                    self.uncertain |= branch.disagree;
                    self.depth = if branch.disagree {
                        branch.entry
                    } else {
                        self.depth
                    };
                } else {
                    self.uncertain = true;
                }
            }
            _ => {}
        }
    }

    fn markers(&mut self, comment: &str) {
        let mut previous = "";
        for word in comment
            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-' && ch != '_')
            .filter(|word| !word.is_empty())
        {
            match (previous, word) {
                ("clang-format", "off") => self.clang_off = true,
                ("clang-format", "on") => self.clang_off = false,
                ("cformat", "off") => self.cformat_off = true,
                ("cformat", "on") => self.cformat_off = false,
                _ => {}
            }
            previous = word;
        }
    }
}

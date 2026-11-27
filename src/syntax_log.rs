use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use cformat::{inspect_syntax_with_config, Config};

use crate::{file_io::Input, CliError};

const MAX_SITES: usize = 20;
const MAX_ERROR_LINES: usize = 20;
const CONTEXT_LINES: usize = 5;

pub(crate) struct SyntaxLog {
    path: PathBuf,
    writer: BufWriter<File>,
    files: usize,
}

impl SyntaxLog {
    pub(crate) fn open(path: PathBuf) -> Result<Self, CliError> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options
            .open(&path)
            .map_err(|error| CliError::Io(path.clone(), error))?;
        Ok(Self {
            path,
            writer: BufWriter::new(file),
            files: 0,
        })
    }

    pub(crate) fn record(
        &mut self,
        input: &Input,
        config: &Config,
        reason: &str,
    ) -> Result<(), CliError> {
        let issues = inspect_syntax_with_config(&input.source, config, MAX_SITES + 1)
            .map_err(|error| CliError::Format(input.path.clone(), error))?;
        self.write_record(input, reason, &issues)
            .map_err(|error| CliError::Io(self.path.clone(), error))?;
        self.files += 1;
        Ok(())
    }

    fn write_record(
        &mut self,
        input: &Input,
        reason: &str,
        issues: &[cformat::SyntaxIssue],
    ) -> io::Result<()> {
        if self.files > 0 {
            writeln!(self.writer)?;
        }
        writeln!(self.writer, "{}: {reason}", input.path.display())?;
        if issues.is_empty() {
            return Ok(());
        }

        let lines: Vec<_> = input
            .source
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .collect();
        for issue in issues.iter().take(MAX_SITES) {
            writeln!(
                self.writer,
                "  line {}, column {}: {}",
                issue.line, issue.column, issue.detail
            )?;
            let start = issue.line.saturating_sub(CONTEXT_LINES).max(1);
            let last_error_line = issue
                .end_line
                .min(issue.line.saturating_add(MAX_ERROR_LINES - 1));
            let end = last_error_line
                .saturating_add(CONTEXT_LINES)
                .min(lines.len());
            for line in start..=end {
                let marker = if (issue.line..=last_error_line).contains(&line) {
                    '>'
                } else {
                    ' '
                };
                writeln!(self.writer, "{marker} {line:>6} | {}", lines[line - 1])?;
            }
            if issue.end_line > last_error_line {
                writeln!(
                    self.writer,
                    "         | (error span continues through line {})",
                    issue.end_line
                )?;
            }
        }
        if issues.len() > MAX_SITES {
            writeln!(
                self.writer,
                "  (only the first {MAX_SITES} locations are shown)"
            )?;
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Result<(), CliError> {
        let result = if self.files == 0 {
            writeln!(self.writer, "No syntax failures recorded.")
        } else {
            Ok(())
        };
        result
            .and_then(|()| self.writer.flush())
            .map_err(|error| CliError::Io(self.path, error))
    }
}

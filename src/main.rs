#![forbid(unsafe_code)]

mod file_io;
mod syntax_log;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cformat::{format_linewise, format_source, Config, FormatError, FormatResult};
use clap::Parser;
use file_io::{discover, write_atomic, Input};
use syntax_log::SyntaxLog;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[arg(short, long, default_value = ".clang-format")]
    config: PathBuf,
    #[arg(long, conflicts_with_all = ["validate_config", "list_rules", "stdin", "paths", "recursive", "write", "diff", "check"])]
    init: bool,
    #[arg(long, conflicts_with_all = ["list_rules", "stdin", "paths", "recursive", "write", "diff", "check"])]
    validate_config: bool,
    #[arg(long, conflicts_with_all = ["stdin", "paths", "recursive", "write", "diff", "check"])]
    list_rules: bool,
    #[arg(long, conflicts_with_all = ["paths", "write", "recursive"])]
    stdin: bool,
    #[arg(short = 'r', long)]
    recursive: bool,
    #[arg(short = 'i', long, conflicts_with_all = ["diff", "check"])]
    write: bool,
    #[arg(long, conflicts_with = "check")]
    diff: bool,
    #[arg(long)]
    check: bool,
    /// Write unparsed source excerpts to a new diagnostic log.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["init", "validate_config", "list_rules"])]
    syntax_log: Option<PathBuf>,
    /// Format leading whitespace by physical line, without checking syntax.
    #[arg(long, conflicts_with_all = ["init", "validate_config", "list_rules", "syntax_log"])]
    line_only: bool,
    #[arg(value_name = "PATH")]
    paths: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error("{0}")]
    Usage(String),
    #[error("{0}: {1}")]
    Format(PathBuf, FormatError),
    #[error("{0}: {1}")]
    Io(PathBuf, io::Error),
    #[error("{reason}. Already modified: {paths:?}")]
    Partial {
        reason: Box<CliError>,
        paths: Vec<PathBuf>,
    },
}

impl CliError {
    fn code(&self) -> u8 {
        match self {
            Self::Usage(_) | Self::Format(_, FormatError::Config(_)) => 2,
            Self::Io(..) => 3,
            Self::Format(_, FormatError::Rule(_)) => 4,
            Self::Format(_, FormatError::Validation(_)) => 5,
            Self::Partial { reason, .. } => reason.code(),
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("cformat: {error}");
            ExitCode::from(error.code())
        }
    }
}

fn run(cli: Cli) -> Result<u8, CliError> {
    if cli.init {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&cli.config)
            .map_err(|error| CliError::Io(cli.config.clone(), error))?;
        file.write_all(include_bytes!("../.clang-format"))
            .map_err(|error| CliError::Io(cli.config, error))?;
        return Ok(0);
    }
    let mut stdout = io::stdout().lock();
    let output_error = |error| CliError::Io("<stdout>".into(), error);
    if cli.list_rules {
        writeln!(stdout, "Indentation       implemented\nTabConversion     implemented\nWhitespace        implemented\nBraceWrapping     implemented\n\
            PointerAlignment  implemented\nFunctionArguments planned\n\
            StructAlignment   planned\nEmptyLines        planned\nIncludeSort       planned\n\
            Comments          planned\nTrailingWhitespace planned").map_err(output_error)?;
        return Ok(0);
    }
    let yaml = std::fs::read_to_string(&cli.config).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            CliError::Format(
                cli.config.clone(),
                FormatError::Config("expected UTF-8 YAML".into()),
            )
        } else {
            CliError::Io(cli.config.clone(), error)
        }
    })?;
    let config =
        Config::from_yaml(&yaml).map_err(|error| CliError::Format(cli.config.clone(), error))?;
    if cli.validate_config {
        return Ok(0);
    }
    let plain = !(cli.write || cli.diff || cli.check);
    let paths = if cli.stdin {
        Vec::new()
    } else {
        if cli.paths.is_empty() {
            return Err(CliError::Usage(
                "provide a file, directory, or --stdin".into(),
            ));
        }
        discover(&cli.paths, &config.files, cli.recursive)?
    };
    if plain && !cli.stdin && paths.len() != 1 {
        return Err(CliError::Usage(
            "stdout mode requires exactly one input file".into(),
        ));
    }
    let inputs = if cli.stdin {
        vec![Input::stdin()?]
    } else {
        paths
            .into_iter()
            .map(Input::file)
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut syntax_log = cli.syntax_log.map(SyntaxLog::open).transpose()?;
    let format = if cli.line_only {
        format_linewise
    } else {
        format_source
    };
    let mut plans = Vec::with_capacity(inputs.len());
    let mut skipped = 0;
    let mut changed = 0;
    for input in inputs {
        let result = match format(&input.source, &config) {
            Ok(result) => result,
            Err(error) => {
                if let Some(mut log) = syntax_log.take() {
                    if let FormatError::Rule(reason) = &error {
                        log.record(&input, &config, reason)?;
                    }
                    log.finish()?;
                }
                return Err(CliError::Format(input.path, error));
            }
        };
        if result.skipped {
            if let Some(log) = &mut syntax_log {
                let reason = result
                    .diagnostics
                    .first()
                    .map_or("skipped", |item| item.message.as_str());
                log.record(&input, &config, reason)?;
            }
        }
        if result.changed && cli.write {
            input.verify()?;
        }
        for diagnostic in &result.diagnostics {
            let label = if result.skipped { "skipped" } else { "note" };
            eprintln!("{}: {label}: {}", input.path.display(), diagnostic.message);
        }
        skipped += usize::from(result.skipped);
        changed += usize::from(result.changed);
        plans.push((input, result));
    }
    if let Some(log) = syntax_log {
        log.finish()?;
    }
    if skipped != 0 {
        eprintln!("cformat: skipped {skipped} of {} inputs", plans.len());
    }
    let mut written = Vec::new();
    for (input, result) in plans {
        if plain {
            stdout
                .write_all(result.output.as_bytes())
                .map_err(output_error)?;
        } else if cli.diff && result.changed {
            show_diff(&mut stdout, &input.path, &input.source, &result).map_err(output_error)?;
        } else if cli.write && result.changed {
            if let Err(reason) = write_atomic(&input, &result.output) {
                return Err(if written.is_empty() {
                    reason
                } else {
                    CliError::Partial {
                        reason: Box::new(reason),
                        paths: written,
                    }
                });
            }
            written.push(input.path);
        }
    }
    stdout.flush().map_err(output_error)?;
    Ok(if cli.check && skipped != 0 {
        4
    } else if cli.check && changed != 0 {
        1
    } else {
        0
    })
}

fn show_diff(
    output: &mut impl Write,
    path: &Path,
    original: &str,
    result: &FormatResult,
) -> io::Result<()> {
    let current_dir = std::env::current_dir()?;
    let path = path.strip_prefix(current_dir).unwrap_or(path);
    let old_label = diff_label("a", path);
    let new_label = diff_label("b", path);
    similar::TextDiff::from_lines(original, &result.output)
        .unified_diff()
        .header(&old_label, &new_label)
        .to_writer(output)
}

fn diff_label(prefix: &str, path: &Path) -> String {
    let label = if path.is_absolute() {
        path.to_path_buf()
    } else {
        Path::new(prefix).join(path)
    };
    let bytes = label.as_os_str().as_encoded_bytes();
    if bytes
        .iter()
        .all(|&byte| matches!(byte, b'!'..=b'~') && !matches!(byte, b'"' | b'\\'))
    {
        return label.to_str().expect("ASCII path").to_owned();
    }
    let mut quoted = String::from("\"");
    for &byte in bytes {
        match byte {
            b'"' | b'\\' => {
                quoted.push('\\');
                quoted.push(char::from(byte));
            }
            b' '..=b'~' => quoted.push(char::from(byte)),
            _ => {
                use std::fmt::Write as _;
                write!(quoted, "\\{byte:03o}").expect("writing to a String is infallible");
            }
        }
    }
    quoted.push('"');
    quoted
}

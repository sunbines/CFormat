use std::collections::BTreeSet;
use std::fs::{self, Metadata};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use cformat::config::Files;
use cformat::FormatError;
use walkdir::WalkDir;

use crate::CliError;

pub(crate) fn discover(
    arguments: &[PathBuf],
    options: &Files,
    recursive: bool,
) -> Result<Vec<PathBuf>, CliError> {
    let selected = |path: &Path| {
        path.extension().is_some_and(|extension| {
            options.extensions.iter().any(|entry| {
                entry
                    .strip_prefix('.')
                    .is_some_and(|suffix| extension == suffix)
            })
        })
    };
    let mut paths = BTreeSet::new();
    for path in arguments {
        reject_symlink_components(path)?;
        let metadata =
            fs::symlink_metadata(path).map_err(|error| CliError::Io(path.clone(), error))?;
        if metadata.is_file() {
            if selected(path) {
                paths.insert(canonical(path)?);
            }
        } else if metadata.is_dir() {
            if !(recursive || options.recursive) {
                return Err(CliError::Usage(format!(
                    "directory requires -r or Files.Recursive: {}",
                    path.display()
                )));
            }
            let entries = WalkDir::new(path)
                .follow_links(false)
                .follow_root_links(false)
                .into_iter()
                .filter_entry(|entry| {
                    !entry.file_type().is_dir()
                        || !options
                            .exclude
                            .iter()
                            .any(|name| entry.file_name() == name.as_str())
                });
            for entry in entries {
                let entry = entry.map_err(|error| {
                    let path = error.path().unwrap_or(path).to_owned();
                    CliError::Io(path, error.into())
                })?;
                if entry.file_type().is_file() && selected(entry.path()) {
                    paths.insert(canonical(entry.path())?);
                }
            }
        } else {
            return Err(CliError::Usage(format!(
                "expected a regular file or directory, without symbolic links: {}",
                path.display()
            )));
        }
    }
    Ok(paths.into_iter().collect())
}

fn reject_symlink_components(path: &Path) -> Result<(), CliError> {
    let mut prefix = PathBuf::new();
    for component in path.components() {
        prefix.push(component);
        if matches!(component, std::path::Component::Normal(_)) {
            let metadata = fs::symlink_metadata(&prefix)
                .map_err(|error| CliError::Io(prefix.clone(), error))?;
            if metadata.is_symlink() {
                return Err(CliError::Usage(format!(
                    "symbolic link cannot be used as an input: {}",
                    prefix.display()
                )));
            }
        }
    }
    Ok(())
}

fn canonical(path: &Path) -> Result<PathBuf, CliError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| CliError::Io(path.to_owned(), error))?;
    if !metadata.is_file() {
        return Err(CliError::Usage(format!(
            "expected a regular file: {}",
            path.display()
        )));
    }
    fs::canonicalize(path).map_err(|error| CliError::Io(path.to_owned(), error))
}

pub(crate) struct Input {
    pub path: PathBuf,
    pub source: String,
    metadata: Option<Metadata>,
}

impl Input {
    pub(crate) fn stdin() -> Result<Self, CliError> {
        let path = PathBuf::from("<stdin>");
        let mut bytes = Vec::new();
        io::stdin()
            .lock()
            .read_to_end(&mut bytes)
            .map_err(|error| CliError::Io(path.clone(), error))?;
        let source = decode(&path, bytes)?;
        Ok(Self {
            path,
            source,
            metadata: None,
        })
    }

    pub(crate) fn file(path: PathBuf) -> Result<Self, CliError> {
        let before =
            fs::symlink_metadata(&path).map_err(|error| CliError::Io(path.clone(), error))?;
        if !before.is_file() {
            return Err(file_changed(&path));
        }
        let mut file = fs::File::open(&path).map_err(|error| CliError::Io(path.clone(), error))?;
        let metadata = file
            .metadata()
            .map_err(|error| CliError::Io(path.clone(), error))?;
        if !same_file(&before, &metadata) {
            return Err(file_changed(&path));
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|error| CliError::Io(path.clone(), error))?;
        let source = decode(&path, bytes)?;
        Ok(Self {
            path,
            source,
            metadata: Some(metadata),
        })
    }

    pub(crate) fn verify(&self) -> Result<(), CliError> {
        let expected = self.metadata.as_ref().expect("write requires a file");
        let io_error = |error| CliError::Io(self.path.clone(), error);
        let current = fs::symlink_metadata(&self.path).map_err(io_error)?;
        if !current.is_file() || !same_file(expected, &current) {
            return Err(file_changed(&self.path));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if current.nlink() != 1 || expected.nlink() != 1 {
                return Err(io_error(io::Error::other(
                    "refusing to replace a file with multiple hard links",
                )));
            }
        }
        let mut file = fs::File::open(&self.path).map_err(io_error)?;
        let mut current_bytes = Vec::new();
        file.read_to_end(&mut current_bytes).map_err(io_error)?;
        if current_bytes != self.source.as_bytes()
            || !same_file(expected, &file.metadata().map_err(io_error)?)
            || !same_file(
                expected,
                &fs::symlink_metadata(&self.path).map_err(io_error)?,
            )
        {
            return Err(file_changed(&self.path));
        }
        Ok(())
    }
}

fn same_file(left: &Metadata, right: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (left.dev(), left.ino(), left.mode(), left.nlink())
            != (right.dev(), right.ino(), right.mode(), right.nlink())
        {
            return false;
        }
    }
    left.is_file()
        && right.is_file()
        && left.len() == right.len()
        && left.modified().ok() == right.modified().ok()
}

fn decode(path: &Path, bytes: Vec<u8>) -> Result<String, CliError> {
    String::from_utf8(bytes).map_err(|error| {
        CliError::Format(
            path.to_owned(),
            FormatError::Rule(format!("input is not UTF-8: {error}")),
        )
    })
}

fn file_changed(path: &Path) -> CliError {
    CliError::Io(
        path.to_owned(),
        io::Error::other("input changed after it was opened"),
    )
}

pub(crate) fn write_atomic(input: &Input, output: &str) -> Result<(), CliError> {
    let io_error = |error| CliError::Io(input.path.clone(), error);
    let mut temporary =
        tempfile::NamedTempFile::new_in(input.path.parent().expect("file has a parent"))
            .map_err(io_error)?;
    temporary.write_all(output.as_bytes()).map_err(io_error)?;
    temporary
        .as_file()
        .set_permissions(
            input
                .metadata
                .as_ref()
                .expect("write requires a file")
                .permissions(),
        )
        .map_err(io_error)?;
    temporary.as_file().sync_all().map_err(io_error)?;
    input.verify()?;
    temporary
        .persist(&input.path)
        .map_err(|error| io_error(error.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_concurrent_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.c");
        fs::write(&path, "int x;").unwrap();
        let input = Input::file(path.clone()).unwrap();
        fs::write(&path, "int y;").unwrap();
        assert!(write_atomic(&input, "int z;").is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "int y;");
    }
}

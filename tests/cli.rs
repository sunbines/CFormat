use std::fs;
use std::io::Write;
use std::process::{Command, Output, Stdio};

const SOURCE: &str = "int f(int x) {\n    if(x){ return 1; }\n    return 0;\n}\n";
const EXPECTED: &str = "int f(int x) {\n\tif (x) { return 1; }\n\treturn 0;\n}\n";

fn run(dir: &tempfile::TempDir, args: &[&str], input: Option<&[u8]>) -> Output {
    let mut process = Command::new(env!("CARGO_BIN_EXE_cformat"))
        .current_dir(dir.path())
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = input {
        process.stdin.take().unwrap().write_all(input).unwrap();
    }
    process.wait_with_output().unwrap()
}

fn setup() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".clang-format"), concat!(
        "Version: 1\nRules:\n",
        "  Indentation: {Enabled: true, IndentWidth: 4, TabWidth: 4, UseTab: ForIndentation}\n",
        "  Whitespace: {Enabled: true, SpaceBeforeControlParens: true, SpaceBeforeControlBrace: true}\n"
    )).unwrap();
    dir
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap()
}

#[test]
fn config_and_mode_errors() {
    let dir = tempfile::tempdir().unwrap();
    assert!(run(&dir, &["--list-rules"], None).status.success());
    assert_eq!(code(&run(&dir, &["--validate-config"], None)), 3);
    assert!(run(&dir, &["--init", "-c", "sample.yaml"], None)
        .status
        .success());
    let path = dir.path().join("sample.yaml");
    let config = fs::read(&path).unwrap();
    assert_eq!(code(&run(&dir, &["--init", "-c", "sample.yaml"], None)), 3);
    assert_eq!(fs::read(&path).unwrap(), config);
    assert!(run(&dir, &["--validate-config", "-c", "sample.yaml"], None)
        .status
        .success());
    fs::write(path, "Version: 2").unwrap();
    assert_eq!(
        code(&run(
            &dir,
            &["--validate-config", "-c", "sample.yaml"],
            None
        )),
        2
    );
    assert_eq!(code(&run(&dir, &["--stdin", "-i"], None)), 2);
    assert_eq!(code(&run(&dir, &["--check", "--diff"], None)), 2);
}

#[test]
fn stdin_diff_check_and_write() {
    let dir = setup();
    let path = dir.path().join("main.c");
    fs::write(&path, SOURCE).unwrap();
    assert_eq!(run(&dir, &["main.c"], None).stdout, EXPECTED.as_bytes());
    assert_eq!(
        run(&dir, &["--stdin"], Some(SOURCE.as_bytes())).stdout,
        EXPECTED.as_bytes()
    );
    assert_eq!(code(&run(&dir, &["--check", "main.c"], None)), 1);
    let diff = run(&dir, &["--diff", "main.c"], None);
    assert!(diff.status.success());
    assert!(String::from_utf8(diff.stdout)
        .unwrap()
        .contains("+\tif (x) { return 1; }"));
    assert_eq!(fs::read_to_string(&path).unwrap(), SOURCE);
    assert!(run(&dir, &["-i", "main.c"], None).status.success());
    assert_eq!(fs::read_to_string(&path).unwrap(), EXPECTED);
    assert_eq!(code(&run(&dir, &["--check", "main.c"], None)), 0);
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    assert!(run(&dir, &["-i", "main.c"], None).status.success());
    assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), modified);
}

#[test]
fn invalid_input_is_reported_and_write_plans_are_prevalidated() {
    let dir = setup();
    let first = dir.path().join("a.c");
    let bad = dir.path().join("b.c");
    fs::write(&first, SOURCE).unwrap();
    fs::write(&bad, [0xff, 0xfe]).unwrap();
    let failure = run(&dir, &["-i", "a.c", "b.c"], None);
    assert_eq!(code(&failure), 4);
    assert!(String::from_utf8(failure.stderr)
        .unwrap()
        .contains("not UTF-8"));
    assert_eq!(fs::read(&bad).unwrap(), [0xff, 0xfe]);
    assert_eq!(fs::read_to_string(first).unwrap(), SOURCE);
    fs::write(&bad, "int f( {").unwrap();
    let check = run(&dir, &["--check", "a.c", "b.c"], None);
    assert_eq!(code(&check), 4);
    let diagnostics = String::from_utf8(check.stderr).unwrap();
    assert!(diagnostics.contains("skipped 1 of 2"));
    assert!(diagnostics
        .contains("Tree-sitter could not parse C before preprocessing at line 1, column "));
    assert!(diagnostics.contains("unexpected syntax near") || diagnostics.contains("expected "));
    let write = run(&dir, &["-i", "b.c"], None);
    assert_eq!(code(&write), 0);
    assert_eq!(fs::read_to_string(bad).unwrap(), "int f( {");
}

#[test]
fn recursive_selection_and_deduplication() {
    let dir = setup();
    let root = dir.path();
    for subdir in ["src", "src/build", "src/third_party", "src/.git"] {
        fs::create_dir(root.join(subdir)).unwrap();
        fs::write(root.join(subdir).join("main.c"), SOURCE).unwrap();
    }
    fs::write(root.join("src/ignored.cpp"), SOURCE).unwrap();
    assert_eq!(code(&run(&dir, &["--check", "src"], None)), 2);
    let diff = run(&dir, &["--diff", "-r", "src", "src/./main.c"], None);
    assert!(diff.status.success());
    assert_eq!(
        String::from_utf8(diff.stdout)
            .unwrap()
            .matches("@@ -")
            .count(),
        1
    );
    assert!(run(&dir, &["-i", "-r", "src"], None).status.success());
    assert_eq!(
        fs::read_to_string(root.join("src/main.c")).unwrap(),
        EXPECTED
    );
    for path in [
        "src/build/main.c",
        "src/third_party/main.c",
        "src/.git/main.c",
        "src/ignored.cpp",
    ] {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), SOURCE);
    }
}

#[cfg(unix)]
#[test]
fn unix_links_permissions_and_non_utf8_paths() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{symlink, PermissionsExt};

    let dir = setup();
    let root = dir.path();
    let path = root.join("main.c");
    fs::write(&path, SOURCE).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o751)).unwrap();
    symlink(&path, root.join("link.c")).unwrap();
    assert_eq!(code(&run(&dir, &["link.c"], None)), 2);
    fs::hard_link(&path, root.join("hard.c")).unwrap();
    assert_eq!(code(&run(&dir, &["-i", "main.c"], None)), 3);
    assert_eq!(fs::read_to_string(&path).unwrap(), SOURCE);
    fs::remove_file(root.join("hard.c")).unwrap();
    let name = std::ffi::OsStr::from_bytes(b"source-\xff.c");
    fs::write(root.join(name), SOURCE).unwrap();
    assert!(run(&dir, &["-i", "-r", "."], None).status.success());
    assert_eq!(fs::read_to_string(root.join(name)).unwrap(), EXPECTED);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o751
    );
    assert!(fs::symlink_metadata(root.join("link.c"))
        .unwrap()
        .is_symlink());
}

#[test]
fn init_creates_clang_format_and_omitted_options_preserve_source() {
    let dir = tempfile::tempdir().unwrap();
    assert!(run(&dir, &["--init"], None).status.success());
    let config = dir.path().join(".clang-format");
    assert!(config.is_file());
    assert!(!dir.path().join(".cformat.yaml").exists());
    assert_eq!(code(&run(&dir, &["--init"], None)), 3);
    assert_eq!(
        run(&dir, &["--stdin"], Some(SOURCE.as_bytes())).stdout,
        SOURCE.as_bytes()
    );

    fs::write(config, "BreakBeforeBraces: Linux\n").unwrap();
    let expected = SOURCE
        .replace("f(int x) {", "f(int x)\n{")
        .replace("if(x){", "if(x) {");
    assert_eq!(
        run(&dir, &["--stdin"], Some(SOURCE.as_bytes())).stdout,
        expected.as_bytes()
    );

    let old_config = dir.path().join("legacy.yaml");
    fs::write(old_config, "Version: 1\n").unwrap();
    assert_eq!(
        run(
            &dir,
            &["-c", "legacy.yaml", "--stdin"],
            Some(SOURCE.as_bytes())
        )
        .stdout,
        SOURCE.as_bytes()
    );
}

#[test]
fn reports_a_macro_recovery_location_without_modifying_input() {
    let dir = setup();
    let source = "#define NZFS_FIELD(name) int name;\nstruct nzfs { NZFS_FIELD(value) };\n";
    let path = dir.path().join("macro.c");
    fs::write(&path, source).unwrap();

    let check = run(&dir, &["--check", "macro.c"], None);
    assert_eq!(code(&check), 4);
    let diagnostic = String::from_utf8(check.stderr).unwrap();
    assert!(
        diagnostic
            .contains("Tree-sitter could not parse C before preprocessing at line 2, column "),
        "{diagnostic}"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), source);
}

#[test]
fn syntax_log_collects_source_context_for_each_skipped_file() {
    let dir = setup();
    let source = "#define NZFS_FIELD(name) int name;\r\nstruct nzfs { NZFS_FIELD(value) };\r\n";
    fs::write(dir.path().join("macro.c"), source).unwrap();
    fs::write(dir.path().join("broken.c"), "int f( {\n").unwrap();
    fs::write(dir.path().join("good.c"), EXPECTED).unwrap();

    let check = run(
        &dir,
        &["--check", "--syntax-log", "syntax.log", "-r", "."],
        None,
    );
    assert_eq!(code(&check), 4);
    assert!(check.stdout.is_empty());
    assert_eq!(
        fs::read_to_string(dir.path().join("macro.c")).unwrap(),
        source
    );
    let log = fs::read_to_string(dir.path().join("syntax.log")).unwrap();
    assert!(log.contains("macro.c: Tree-sitter"));
    assert!(log.contains("broken.c: Tree-sitter"));
    assert!(!log.contains("good.c:"));
    assert!(log.contains("line 2, column "));
    assert!(log.contains("1 | #define NZFS_FIELD(name) int name;"));
    assert!(log.contains(">      2 | struct nzfs { NZFS_FIELD(value) };"));

    let good = run(
        &dir,
        &["--check", "--syntax-log", "good.log", "good.c"],
        None,
    );
    assert_eq!(code(&good), 0);
    assert_eq!(
        fs::read_to_string(dir.path().join("good.log")).unwrap(),
        "No syntax failures recorded.\n"
    );
}

#[test]
fn syntax_log_is_flushed_on_a_strict_parse_failure() {
    let dir = setup();
    fs::write(
        dir.path().join("strict.conf"),
        concat!(
            "Version: 1\nSafety: {OnSyntaxError: Error}\n",
            "Rules: {Whitespace: {Enabled: true, SpaceBeforeControlParens: true}}\n"
        ),
    )
    .unwrap();
    let source = "void f(void) {\n    int invalid = ;\n}\n";
    let output = run(
        &dir,
        &[
            "-c",
            "strict.conf",
            "--check",
            "--syntax-log",
            "strict.log",
            "--stdin",
        ],
        Some(source.as_bytes()),
    );
    assert_eq!(code(&output), 4);
    let log = fs::read_to_string(dir.path().join("strict.log")).unwrap();
    assert!(log.contains("<stdin>: Tree-sitter"));
    assert!(log.contains("int invalid = ;"));
}

#[test]
fn syntax_log_cannot_overwrite_a_source_file() {
    let dir = setup();
    let path = dir.path().join("main.c");
    fs::write(&path, SOURCE).unwrap();
    let write = run(&dir, &["-i", "--syntax-log", "main.c", "main.c"], None);
    assert_eq!(code(&write), 3);
    assert_eq!(fs::read_to_string(path).unwrap(), SOURCE);
}

#[test]
fn line_only_checks_and_writes_input_without_a_cst() {
    let dir = setup();
    let path = dir.path().join("macro.c");
    let source = "void f(void) {\nUNKNOWN_MACRO(x)\n}\n";
    fs::write(&path, source).unwrap();
    let normal = run(&dir, &["--check", "macro.c"], None);
    assert_eq!(code(&normal), 4);
    let check = run(&dir, &["--line-only", "--check", "macro.c"], None);
    assert_eq!(code(&check), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    let write = run(&dir, &["--line-only", "-i", "macro.c"], None);
    assert_eq!(code(&write), 0);
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "void f(void) {\n\tUNKNOWN_MACRO(x)\n}\n"
    );
    let conflict = run(
        &dir,
        &["--line-only", "--syntax-log", "parser.log", "macro.c"],
        None,
    );
    assert_eq!(code(&conflict), 2);
    assert!(!dir.path().join("parser.log").exists());
}

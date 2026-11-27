use cformat::{format_source, Config};

#[test]
fn string_arguments_in_preprocessor_macros_preserve_directives() {
    let source = concat!(
        "#if DESC(\"\")\r\n",
        "static int first(void) {\r\nreturn 1;\r\n}\r\n",
        "#elif defined(FEATURE) && DESC(\"fallback\")\r\n",
        "static int second(void) {\r\nreturn 2;\r\n}\r\n",
        "#else\r\n",
        "static int third(void) {\r\nreturn 3;\r\n}\r\n",
        "#endif\r\n"
    );
    let config = Config::from_yaml("IndentWidth: 4\nUseTab: Never").unwrap();
    let result = format_source(source, &config).unwrap();
    assert!(!result.skipped, "{:?}", result.diagnostics);
    assert_eq!(
        result.output,
        source.replace("\r\nreturn", "\r\n    return")
    );
    assert!(!format_source(&result.output, &config).unwrap().changed);
}

#[test]
fn a_standalone_preprocessor_string_stays_an_error() {
    let source = "#if \"not a condition\"\nint x;\n#endif\n";
    let config = Config::from_yaml("IndentWidth: 4").unwrap();
    let result = format_source(source, &config).unwrap();
    assert!(result.skipped);
    assert_eq!(result.output, source);
}

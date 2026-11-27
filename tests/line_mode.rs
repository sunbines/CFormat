use cformat::{format_linewise, format_source, Config};

fn check(style: &str, input: &str, expected: &str) {
    let config = Config::from_yaml(style).unwrap();
    let result = format_linewise(input, &config).unwrap();
    assert!(!result.skipped);
    assert_eq!(result.output, expected);
    assert_eq!(result.changed, input != expected);
    assert!(!format_linewise(&result.output, &config).unwrap().changed);
}

const INDENT: &str = "IndentWidth: 4\nUseTab: Never";

#[test]
fn no_semicolons_or_valid_c_syntax_are_required() {
    let source = "void f(void){\nMYSTERY(x)\nwords that are not valid C\nif(x){\nOTHER(y)\n}\n}";
    let config = Config::from_yaml(INDENT).unwrap();
    assert!(format_source(source, &config).unwrap().skipped);
    check(INDENT, source, "void f(void){\n    MYSTERY(x)\n    words that are not valid C\n    if(x){\n        OTHER(y)\n    }\n}");
}

#[test]
fn preserves_splices_comments_strings_and_disabled_regions_byte_for_byte() {
    let source = concat!(
        "#define RUN(x) \\\r\n",
        " { x; }\r\n",
        "void f(void) {\r\n",
        "// comment extends \\\r\n",
        "    }\r\n",
        "  printk(\"{ }\");\r\n",
        "/* {\r\n",
        "   } */\r\n",
        "  // cformat off\r\n",
        " preserve(x)\r\n",
        "  // cformat on\r\n",
        "FOO(\r\n",
        "      x)\r\n",
        "next()\r\n}"
    );
    let expected = source
        .replace("\r\nFOO(", "\r\n    FOO(")
        .replace("\r\nnext()", "\r\n    next()");
    check(INDENT, source, &expected);
}

#[test]
fn conditional_branches_start_from_the_same_structural_depth() {
    let source = concat!(
        "void f(void) {\n",
        " #if DESC(\"\")\nif(x){\nFOO()\n}\n",
        " #else\nBAR()\n #endif\n",
        "BAZ()\n}\n"
    );
    check(
        INDENT,
        source,
        concat!(
            "void f(void) {\n",
            " #if DESC(\"\")\n    if(x){\n        FOO()\n    }\n",
            " #else\n    BAR()\n #endif\n",
            "    BAZ()\n}\n"
        ),
    );
    let mismatch = "void f(void) {\n#if A\n{\n#else\nfn()\n#endif\npreserve();\n}\n";
    check(
        INDENT,
        mismatch,
        "void f(void) {\n#if A\n    {\n#else\n    fn()\n#endif\npreserve();\n}\n",
    );
}

#[test]
fn tab_conversion_preserves_columns_without_counting_braces() {
    check(
        "UseTab: Never\nTabWidth: 4",
        " \t \tunfinished())}\r\n\tMACRO()\r\n\t\r\n",
        "        unfinished())}\r\n    MACRO()\r\n\t\r\n",
    );
}

#[test]
fn syntax_based_options_leave_interior_bytes_unchanged() {
    let config = Config::from_yaml(
        "BreakBeforeBraces: Attach\nPointerAlignment: Right\nIndentWidth: 4\nUseTab: Never",
    )
    .unwrap();
    let source = "void f(void){\nint* p\nif(x){\nuse(p)\n}\n}\n";
    let result = format_linewise(source, &config).unwrap();
    assert_eq!(
        result.output,
        "void f(void){\n    int* p\n    if(x){\n        use(p)\n    }\n}\n"
    );
    assert!(result.diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("leaves syntax-based layout unchanged")));
}

use cformat::{format_source, Config};

fn check(rules: &str, input: &str, expected: &str) {
    let config = Config::from_yaml(&format!("Version: 1\nRules:\n{rules}")).unwrap();
    let result = format_source(input, &config).unwrap();
    assert!(!result.skipped, "{:?}", result.diagnostics);
    assert_eq!(result.output, expected);
    assert_eq!(result.changed, input != expected);
    assert!(!format_source(&result.output, &config).unwrap().changed);
}

const LEFT: &str = "  PointerAlignment: {Enabled: true, Style: Left}";
const RIGHT: &str = "  PointerAlignment: {Enabled: true, Style: Right}";

#[test]
fn aligns_declarations_without_reformatting_expressions() {
    let input = concat!(
        "struct page    * page;\nint * first, * second;\nint * * output;\n",
        "int * get(int * prop, int * array[3]) {\n",
        "    int value = 2  *  3;\n    value = * prop;\n    value  *  value;\n",
        "    return value ? prop : (int *) 0;\n}"
    );
    check(
        LEFT,
        input,
        concat!(
            "struct page* page;\nint* first, *second;\nint** output;\n",
            "int* get(int* prop, int* array[3]) {\n",
            "    int value = 2  *  3;\n    value = * prop;\n    value  *  value;\n",
            "    return value ? prop : (int *) 0;\n}"
        ),
    );
    check(
        RIGHT,
        input,
        concat!(
            "struct page *page;\nint *first, *second;\nint **output;\n",
            "int *get(int *prop, int *array[3]) {\n",
            "    int value = 2  *  3;\n    value = * prop;\n    value  *  value;\n",
            "    return value ? prop : (int *) 0;\n}"
        ),
    );
}

#[test]
fn supports_fields_and_function_pointers() {
    let input = "struct S {\r\n    unsigned         flags;\r\n    struct page    * ptr;\r\n    int ( * callback)(int * arg);\r\n    int *(* fn)(void);\r\n};";
    check(LEFT, input, "struct S {\r\n    unsigned         flags;\r\n    struct page* ptr;\r\n    int (*callback)(int* arg);\r\n    int* (*fn)(void);\r\n};");
    check(RIGHT, input, "struct S {\r\n    unsigned         flags;\r\n    struct page *ptr;\r\n    int (*callback)(int *arg);\r\n    int *(*fn)(void);\r\n};");
}

#[test]
fn handles_qualifiers_and_preserves_multiline_and_protected_declarations() {
    let input = concat!(
        "#define DECL int *   p\n",
        "#if F\nint *   conditional;\n#endif\n",
        "int * const * qualified;\nint\n * multiline;\n",
        "int * /* comment */ noted;\n",
        "// cformat off\nint *   disabled;\n// cformat on\n",
        "int * here;\n"
    );
    check(
        LEFT,
        input,
        &input
            .replace("int * here;", "int* here;")
            .replace("int *   conditional;", "int* conditional;")
            .replace("int * const * qualified;", "int* const* qualified;"),
    );
    check(
        RIGHT,
        input,
        &input
            .replace("int * here;", "int *here;")
            .replace("int *   conditional;", "int *conditional;")
            .replace("int * const * qualified;", "int *const *qualified;"),
    );
}

#[test]
fn preserving_style_never_changes_pointer_spacing() {
    let input = "struct S {\n    int* left;\n    char   *right;\n    int  *  spaced;\n};";
    for rules in [
        "  PointerAlignment: {Enabled: false, Style: Left}",
        "  PointerAlignment: {Enabled: true, Style: Preserve}",
        "  PointerAlignment: {Enabled: true}",
    ] {
        check(rules, input, input);
    }
    let combined = format!("{LEFT}\n  Whitespace: {{Enabled: true, SpaceBeforeControlParens: true}}\n  Indentation: {{Enabled: true, IndentWidth: 4, TabWidth: 4, UseTab: ForIndentation}}");
    check(
        &combined,
        "int * f(int * a) {\n  if(a) return a;\n  return a;\n}",
        "int* f(int* a) {\n\tif (a) return a;\n\treturn a;\n}",
    );
}

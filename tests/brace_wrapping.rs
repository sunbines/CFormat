use cformat::{format_source, Config};

fn verify(source: &str, rules: &str, expected: &str) {
    let config = Config::from_yaml(&format!("Version: 1\nRules:\n{rules}")).unwrap();
    let result = format_source(source, &config).unwrap();
    assert!(!result.skipped, "{:?}", result.diagnostics);
    assert_eq!(result.output, expected);
    assert_eq!(result.changed, expected != source);
    assert!(!format_source(&result.output, &config).unwrap().changed);
}

const STYLE: &str = concat!(
    "  BraceWrapping:\n",
    "    Enabled: true\n",
    "    AfterFunction: true\n",
    "    AfterControlStatement: Never\n",
    "    AfterStruct: false\n",
    "    AfterEnum: false\n",
    "    AfterUnion: false\n",
    "    BeforeElse: false\n",
    "    BeforeWhile: false\n",
    "    IndentBraces: false\n",
    "    SplitEmptyFunction: false\n"
);

#[test]
fn requested_style_wraps_and_joins_only_enabled_gaps() {
    let source = concat!(
        "struct Data\n{\n    int       id;\n    void     *ptr;\n};\n",
        "enum Flag\n{ FLAG };\nunion Slot\n{ int i; };\n",
        "void empty(void){\n}\n",
        "void test(int n,\n          int m) {\n",
        "    if (n)\n    {\n        ++m;\n    }\n    else\n    {\n        --m;\n    }\n",
        "    for (;m;--m)\n    { ++n; }\n    while (n)\n    { --n; }\n",
        "    switch (m)\n    { default: break; }\n",
        "    do\n    {\n        ++m;\n    }\n    while (m < 3);\n}\n"
    );
    let expected = concat!(
        "struct Data {\n    int       id;\n    void     *ptr;\n};\n",
        "enum Flag { FLAG };\nunion Slot { int i; };\n",
        "void empty(void)\n{}\n",
        "void test(int n,\n          int m)\n{\n",
        "    if (n) {\n        ++m;\n    } else {\n        --m;\n    }\n",
        "    for (;m;--m) { ++n; }\n    while (n) { --n; }\n",
        "    switch (m) { default: break; }\n",
        "    do {\n        ++m;\n    } while (m < 3);\n}\n"
    );
    verify(source, STYLE, expected);
}

#[test]
fn each_option_can_be_enabled_independently() {
    let source = "void empty(void)\n{ }\nvoid f(int x) {\n    do {\n        --x;\n    } while (x);\n    if (x) {\n    } else {\n    }\n}";
    verify(source, "  BraceWrapping: {Enabled: true, SplitEmptyFunction: true}",
        "void empty(void)\n{\n}\nvoid f(int x) {\n    do {\n        --x;\n    } while (x);\n    if (x) {\n    } else {\n    }\n}");
    verify(source, "  BraceWrapping: {Enabled: true, BeforeElse: true, BeforeWhile: true}",
        "void empty(void)\n{ }\nvoid f(int x) {\n    do {\n        --x;\n    }\n    while (x);\n    if (x) {\n    }\n    else {\n    }\n}");
    verify(
        source,
        "  BraceWrapping: {Enabled: false, BeforeElse: true, BeforeWhile: true}",
        source,
    );
    verify(source, "  BraceWrapping: {Enabled: true}", source);
    verify(
        "void f(void)\n{\n}",
        "  BraceWrapping: {Enabled: true, AfterFunction: false}",
        "void f(void) {\n}",
    );
}

#[test]
fn multiline_and_indented_braces() {
    verify(
        "void f(int x) {\n    if (x &&\n        x > 2) {\n    }\n    else if (x) {\n    }\n}",
        "  BraceWrapping: {Enabled: true, AfterControlStatement: MultiLine, BeforeElse: false}",
        "void f(int x) {\n    if (x &&\n        x > 2)\n    {\n    } else if (x) {\n    }\n}",
    );
    verify("void f(int x) {\n    if (x) {\n        --x;\n    }\n    else {\n        ++x;\n    }\n}",
        "  BraceWrapping: {Enabled: true, AfterFunction: true, AfterControlStatement: Always, BeforeElse: false, IndentBraces: true}",
        "void f(int x)\n    {\n    if (x)\n        {\n        --x;\n        } else\n        {\n        ++x;\n        }\n    }");
}

#[test]
fn line_endings_and_protected_tokens_are_retained() {
    let original = concat!(
        "#define F(x) do { x; } while (0)\r\n",
        "// cformat off\r\nvoid disabled(void) {}\r\n// cformat on\r\n",
        "void f(void) { /* keep brace */ }\r\n",
        "struct S /* preserve */\r\n{\r\n  int value;\r\n};\r\n",
        "void empty(void){\r\n}"
    );
    verify(
        original,
        STYLE,
        &original.replace("void empty(void){\r\n}", "void empty(void)\r\n{}"),
    );
    let blank = "void f(void)\n\n{}";
    verify(
        blank,
        "  BraceWrapping: {Enabled: true, AfterFunction: false}",
        blank,
    );
    let body = "void f(void)\n{\n    int a[] = {\n        1\n    };\n}";
    verify(
        body,
        "  BraceWrapping: {Enabled: true, AfterStruct: true, AfterControlStatement: Always}",
        body,
    );
}

#[test]
fn both_struct_member_styles_can_be_kept_byte_for_byte() {
    let config = format!(
        "{STYLE}  Indentation: {{Enabled: true, IndentWidth: 4, TabWidth: 4, UseTab: ForIndentation, PreserveStructMemberIndentation: true}}\n  Whitespace: {{Enabled: true, SpaceBeforeControlBrace: true}}"
    );
    for body in [
        "    uint64_t        inode_id;\n    uint32_t        flags;\n    struct inode    inode;\n    struct page    *page;\n",
        "    uint64_t inode_id;\n    uint32_t flags;\n    struct inode inode;\n    struct page *page;\n",
    ] {
        let record = format!("struct nzfs_inode {{\n{body}}};\n");
        verify(&record, &config, &record);
        let source = format!("{record}void f(int x) {{\n    if(x)\n    {{\n        ++x;\n    }}\n}}\n");
        let expected = format!("{record}void f(int x)\n{{\n\tif(x) {{\n\t\t++x;\n\t}}\n}}\n");
        verify(&source, &config, &expected);
    }
}

#[test]
fn malformed_options_are_rejected() {
    for rules in [
        "  BraceWrapping: {AfterControlStatement: Sometimes}",
        "  BraceWrapping: {AfterFunction: 'true'}",
        "  BraceWrapping: {IndentBraces: 1}",
        "  Indentation: {PreserveStructMemberIndentation: 'true'}",
    ] {
        assert!(Config::from_yaml(&format!("Version: 1\nRules:\n{rules}")).is_err());
    }
}

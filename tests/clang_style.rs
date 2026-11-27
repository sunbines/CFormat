use cformat::{format_source, Config};

fn format(style: &str, source: &str) -> String {
    let config = Config::from_yaml(style).unwrap();
    let result = format_source(source, &config).unwrap();
    assert!(!result.skipped, "{:?}", result.diagnostics);
    assert!(!format_source(&result.output, &config).unwrap().changed);
    result.output
}

#[test]
fn configuration_inactivates_unset_options() {
    let source = "int  * p;\nvoid f(int x) { if(x){x++;} }\n";
    for config in [
        "",
        "# No options\n",
        "{}",
        "Language: C",
        "Language: Cpp",
        "TabWidth: 4",
        "BraceWrapping: {AfterFunction: true}",
        "BreakBeforeBraces: Custom",
        "BreakBeforeBraces: Custom\nBraceWrapping: {}",
        "SpaceBeforeParens: Custom",
    ] {
        assert_eq!(format(config, source), source, "{config}");
    }
    assert_eq!(
        format(
            "BreakBeforeBraces: Custom\nBraceWrapping: {AfterFunction: true}",
            source
        ),
        "int  * p;\nvoid f(int x)\n{ if(x){x++;} }\n"
    );
    assert_eq!(
        format(
            "BreakBeforeBraces: Attach\nBraceWrapping: {AfterFunction: true}",
            source
        ),
        "int  * p;\nvoid f(int x) { if(x) {x++;} }\n"
    );
}

#[test]
fn standard_brace_presets_are_available() {
    let source = "struct S {\n    int x;\n};\nunion U {\n    int x;\n};\nvoid f(int x) {\n    if (x) {\n        x++;\n    } else {\n        x--;\n    }\n}\n";
    for (preset, function, record, union, control, else_clause) in [
        ("Attach", "x) {", "S {", "U {", "if (x) {", "} else {"),
        ("Linux", "x)\n{", "S {", "U {", "if (x) {", "} else {"),
        ("Mozilla", "x)\n{", "S\n{", "U\n{", "if (x) {", "} else {"),
        (
            "Stroustrup",
            "x)\n{",
            "S {",
            "U {",
            "if (x) {",
            "}\n    else {",
        ),
        (
            "Allman",
            "x)\n{",
            "S\n{",
            "U\n{",
            "if (x)\n    {",
            "}\n    else\n    {",
        ),
        (
            "Whitesmiths",
            "x)\n    {",
            "S\n    {",
            "U {",
            "if (x)\n        {",
            "}\n    else\n        {",
        ),
        (
            "GNU",
            "x)\n{",
            "S\n{",
            "U\n{",
            "if (x)\n        {",
            "}\n    else\n        {",
        ),
        ("WebKit", "x)\n{", "S {", "U {", "if (x) {", "} else {"),
    ] {
        let output = format(&format!("BreakBeforeBraces: {preset}"), source);
        for fragment in [function, record, union, control, else_clause] {
            assert!(
                output.contains(fragment),
                "{preset}: missing {fragment:?} in {output:?}"
            );
        }
    }
}

#[test]
fn custom_case_braces_and_empty_records_are_independent() {
    let source =
        "struct S\n{\n};\nvoid f(int n) {\n    switch (n) {\n    case 0: { break; }\n    }\n}\n";
    let style =
        "BreakBeforeBraces: Custom\nBraceWrapping: {AfterCaseLabel: true, SplitEmptyRecord: false}";
    assert_eq!(
        format(style, source),
        "struct S\n{};\nvoid f(int n) {\n    switch (n) {\n    case 0:\n    { break; }\n    }\n}\n"
    );
}

#[test]
fn standard_pointer_tab_and_control_spacing_options_are_opt_in() {
    assert_eq!(
        format("PointerAlignment: Middle", "int* a;\nint *b;\nint * *c;\n"),
        "int * a;\nint * b;\nint ** c;\n"
    );
    for align in ["Left", "Middle", "Right"] {
        assert_eq!(
            format(&format!("PointerAlignment: {align}"), "int * a, * b;\n"),
            "int *a, *b;\n"
        );
    }
    let source = "void f(int x) {\n\tif(x){ x++; }\n}\n";
    assert_eq!(
        format("SpaceBeforeParens: ControlStatements", source),
        "void f(int x) {\n\tif (x){ x++; }\n}\n"
    );
    assert_eq!(
        format("UseTab: Never\nTabWidth: 4", source),
        "void f(int x) {\n    if(x){ x++; }\n}\n"
    );
    assert_eq!(format("IndentWidth: 8\nTabWidth: 8", source), source);
}

#[test]
fn unsupported_or_mixed_settings_are_rejected() {
    for config in [
        "BasedOnStyle: LLVM",
        "BreakBeforeBraces: Invented",
        "BreakBeforeBraces: Custom\nBraceWrapping: {Enabled: true}",
        "BreakBeforeBraces: Custom\nBraceWrapping: {AfterClass: true}",
        "PointerAlignment: Left\nPointerAlignment: Right",
        "PointerAlignment: Preserve",
        "TabWidth: 17",
        "Version: 1\nBreakBeforeBraces: Attach",
    ] {
        assert!(Config::from_yaml(config).is_err(), "{config}");
    }
}

#[test]
fn setting_label_style_alone_preserves_unrelated_indent() {
    let source = "void f(int n) {\n   switch (n) {\n      case 0:\n         n++;\n   }\n   if (n) {\n        later: n--;\n   }\n}";
    assert_eq!(
        format("IndentCaseLabels: false", source),
        source.replace("      case", "   case")
    );
    assert_eq!(
        format("IndentGotoLabels: true", source),
        source.replace("        later:", "    later:")
    );
}

#[test]
fn explicit_same_line_braces_have_one_space_before_opening_brace() {
    let source =
        "void f(int x){\n    if(x){ x++; } else\t  { x--; }\n    for(;x;--x) {\n    }\n}\n";
    let expected =
        "void f(int x) {\n    if(x) { x++; } else { x--; }\n    for(;x;--x) {\n    }\n}\n";
    assert_eq!(format("BreakBeforeBraces: Attach", source), expected);
    assert_eq!(
        format(
            "BreakBeforeBraces: Custom\nBraceWrapping: {AfterControlStatement: Never}",
            source
        ),
        expected.replace("void f(int x) {", "void f(int x){")
    );
    assert_eq!(
        format("BreakBeforeBraces: Custom\nBraceWrapping: {}", source),
        source
    );
    assert_eq!(
        format("Version: 1\nRules:\n  BraceWrapping: {Enabled: true, AfterControlStatement: Never}\n  Whitespace: {Enabled: true, SpaceBeforeControlBrace: false}", source),
        "void f(int x){\n    if(x){ x++; } else { x--; }\n    for(;x;--x){\n    }\n}\n"
    );
}

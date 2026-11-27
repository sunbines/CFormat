use cformat::{format_source, Config};

fn indentation(options: &str) -> Config {
    config(&format!("  Indentation: {{Enabled: true, IndentWidth: 4, TabWidth: 4, UseTab: ForIndentation{options}}}"))
}

fn config(rules: &str) -> Config {
    Config::from_yaml(&format!("Version: 1\nRules:\n{rules}\n")).unwrap()
}

fn verify(source: &str, cfg: &Config, expected: &str) {
    let result = format_source(source, cfg).unwrap();
    assert!(!result.skipped, "{:?}", result.diagnostics);
    assert_eq!(result.output, expected);
    assert_eq!(result.changed, expected != source);
    assert!(!format_source(&result.output, cfg).unwrap().changed);
}

#[test]
fn golden_structure_with_pointer_and_parameter_layout() {
    verify(
        include_str!("fixtures/structure.input.c").trim_end_matches(['\r', '\n']),
        &indentation(", ContinuationStyle: Relative"),
        include_str!("fixtures/structure.expected.c").trim_end_matches(['\r', '\n']),
    );
}

#[test]
fn tab_conversion_preserves_visual_columns_and_crlf() {
    let source = "int f(void) {\r\n  \t return 0;\r\n \t   \r\n    }\r\n/* 中文 */";
    for (style, expected) in [
        (
            "Tab",
            "int f(void) {\r\n\t return 0;\r\n \t   \r\n\t}\r\n/* 中文 */",
        ),
        (
            "Space",
            "int f(void) {\r\n     return 0;\r\n \t   \r\n    }\r\n/* 中文 */",
        ),
    ] {
        verify(
            source,
            &config(&format!(
                "  TabConversion: {{Enabled: true, TabWidth: 4, Style: {style}}}"
            )),
            expected,
        );
    }
}

#[test]
fn labels_and_unbraced_controls() {
    let source = "int f(int n) {\n   switch(n) {\n   case 0:\n   if(n)\n n--;\n    else if (n > 1)\n     n++;\n  else\n n = 2;\n default:\n     goto done;\n}\n done:\n    return n;\n}";
    verify(source, &indentation(", IndentCaseLabels: false, IndentGotoLabels: false"),
        "int f(int n) {\n\tswitch(n) {\n\tcase 0:\n\t\tif(n)\n\t\t\tn--;\n\t\telse if (n > 1)\n\t\t\tn++;\n\t\telse\n\t\t\tn = 2;\n\tdefault:\n\t\tgoto done;\n\t}\ndone:\n\treturn n;\n}");
    verify(source, &indentation(", IndentCaseLabels: true, IndentGotoLabels: true"),
        "int f(int n) {\n\tswitch(n) {\n\t\tcase 0:\n\t\t\tif(n)\n\t\t\t\tn--;\n\t\t\telse if (n > 1)\n\t\t\t\tn++;\n\t\t\telse\n\t\t\t\tn = 2;\n\t\tdefault:\n\t\t\tgoto done;\n\t}\n\tdone:\n\treturn n;\n}");
    verify(source, &indentation(""), source);
}

#[test]
fn continuation_modes_and_tab_width_differing_from_indent_width() {
    let source = "int f(void) {\n        call(inner(1,\n                   2),\n             3);\n  if (1) {\n    return 0;\n  }\n}";
    verify(source, &indentation(", ContinuationStyle: Relative"),
        "int f(void) {\n\tcall(inner(1,\n\t           2),\n\t     3);\n\tif (1) {\n\t\treturn 0;\n\t}\n}");
    let kept = format_source(source, &indentation("")).unwrap().output;
    assert!(kept.contains("\n                   2),\n             3);"));
    let mixed = config(
        "  Indentation: {Enabled: true, IndentWidth: 3, TabWidth: 4, UseTab: ForIndentation}",
    );
    assert!(format_source(source, &mixed)
        .unwrap()
        .output
        .contains("\n   if (1) {\n\t  return 0;\n   }"));
    let spaces =
        config("  Indentation: {Enabled: true, IndentWidth: 3, TabWidth: 4, UseTab: Never}");
    assert!(format_source(source, &spaces)
        .unwrap()
        .output
        .contains("\n   if (1) {\n      return 0;\n   }"));
}

#[test]
fn relative_rejects_shift_into_negative_or_protected_row() {
    let source = "int f(void) {\n        foo(1,\n2);\n        foo(1,\n               2 /* keep */);\n     return 0;\n}";
    verify(source, &indentation(", ContinuationStyle: Relative"),
        "int f(void) {\n        foo(1,\n2);\n        foo(1,\n               2 /* keep */);\n\treturn 0;\n}");
}

#[test]
fn physical_and_lexical_protection() {
    let source = concat!(
        "   #define NZFS_logDbg(a) \\\r\n      log(a)\r\n",
        "int f(void) {\r\n        x = 1 + \\\r\n        2;\r\n",
        "        /* 中文\r\n        */\r\n        call(\"cformat off\");\r\n",
        "        // clang-format off\r\n        if(x){ x++; }\r\n        // cformat off\r\n",
        "        // clang-format on\r\n        if(x){ x++; }\r\n        // cformat on\r\n",
        "  #ifdef DEBUG\r\n         if(x){ x++; }\r\n  #else\r\n         if(x){ x--; }\r\n  #endif\r\n",
        "        call('x');\r\n        if(x){ x++; }\r\n        NZFS_logDbg(x);\r\n}"
    );
    let cfg = config("  Whitespace: {Enabled: true, SpaceBeforeControlParens: true, SpaceBeforeControlBrace: true}\n  TabConversion: {Enabled: true, TabWidth: 4, Style: Tab}");
    let expected = source
        .replace(
            "        if(x){ x++; }\r\n        NZFS_logDbg",
            "\t\tif (x) { x++; }\r\n\t\tNZFS_logDbg",
        )
        .replace("         if(x){ x++; }", "\t\t if (x) { x++; }")
        .replace("         if(x){ x--; }", "\t\t if (x) { x--; }");
    verify(source, &cfg, &expected);
}

#[test]
fn invalid_syntax_and_uncertain_kernel_macros() {
    let options = "  Whitespace: {Enabled: true, SpaceBeforeControlParens: true}";
    for source in [
        "int f(void) { if(x) {",
        "int f(void) {\n#if A\n if(x) {\n#else\n }\n#endif\n}",
        "int f(void) { custom_for_each_entry(node, head, member) { if(x){ x++; } } }",
    ] {
        let result = format_source(source, &config(options)).unwrap();
        assert!(result.skipped || !result.diagnostics.is_empty(), "{source}");
        assert_eq!(result.output, source);
    }
    let invalid = Config::from_yaml(&format!(
        "Version: 1\nSafety: {{OnSyntaxError: Error}}\nRules:\n{options}"
    ))
    .unwrap();
    assert!(format_source("int f( {", &invalid).is_err());
    assert!(format_source("\u{feff}int x;", &config(options)).is_err());
    let with_attr = "int f(void) {\n    __attribute__((unused)) int x;\n     return 0;\n}\n";
    let result = format_source(with_attr, &indentation("")).unwrap();
    assert!(result.output.contains("    __attribute__((unused)) int x;"));
    assert!(!result.diagnostics.is_empty());
}

#[test]
fn whitespace_controls_only_and_suboptions() {
    let source = concat!(
        "#define RUN(x) if(x){ x++; }\n",
        "int f(int x) {\n if((x)){ x++; } else if \t(x)  {x--;}\n",
        " for(; x; x--){}\n while\t(x) {}\n switch(x){ default: break; }\n",
        " do { call(x); } while(x);\n if(x)\n { call(x); }\n",
        " if /* gap */(x) /* gap */{ x++; }\n if(x){ puts(\"if(x){\"); }\n",
        " RUN(x);\n return f (x);\n}"
    );
    let true_both = source
        .replace(" if((x)){", " if ((x)) {")
        .replace("else if \t(x)  {", "else if (x) {")
        .replace("for(; x; x--){}", "for (; x; x--) {}")
        .replace("while\t(x) {}", "while (x) {}")
        .replace("switch(x){", "switch (x) {")
        .replace("} while(x);", "} while (x);")
        .replace(" if(x)\n", " if (x)\n");
    verify(source, &config("  Whitespace: {Enabled: true, SpaceBeforeControlParens: true, SpaceBeforeControlBrace: true}"), &true_both);
    let only_braces = "int f(int x) { if(x) {x++;} else if (x) {x--;} }";
    let two_gaps = "int f(int x) { if(x){x++;} else if (x)  {x--;} }";
    verify(
        two_gaps,
        &config("  Whitespace: {Enabled: true, SpaceBeforeControlBrace: true}"),
        only_braces,
    );
    verify(only_braces, &config("  Whitespace: {Enabled: true, SpaceBeforeControlParens: false, SpaceBeforeControlBrace: false}"),
        "int f(int x) { if(x){x++;} else if(x){x--;} }");
    verify(source, &config("  Whitespace: {Enabled: true}"), source);
}

#[test]
fn whitespace_and_indentation_are_idempotent_together() {
    let cfg = config(concat!(
        "  Whitespace: {Enabled: true, SpaceBeforeControlParens: true, SpaceBeforeControlBrace: true}\n",
        "  Indentation: {Enabled: true, IndentWidth: 4, TabWidth: 4, UseTab: ForIndentation, ContinuationStyle: Relative}"
    ));
    verify(
        "int f(int x) {\n       if(x){\n return x;\n   }\n   return 0;\n}",
        &cfg,
        "int f(int x) {\n\tif (x) {\n\t\treturn x;\n\t}\n\treturn 0;\n}",
    );
    let result = format_source(
        "int f(int x) {\n       if(x &&\n        x > 1){\n return x;\n   }\n   return 0;\n}",
        &cfg,
    )
    .unwrap();
    assert!(result
        .output
        .contains("\n       if (x &&\n        x > 1) {\n\t\treturn x;"));
    assert!(!result.diagnostics.is_empty());
    assert!(!format_source(&result.output, &cfg).unwrap().changed);
}

#[test]
fn multiline_inline_anchors_keep_their_entire_prefix_group() {
    let source = "int f(int n) {\n    if(n){\n return 0;\n        } else if(n &&\n                  n > 3){\n return 1;\n      }\n}";
    verify(source, &indentation(", ContinuationStyle: Relative"),
        "int f(int n) {\n\tif(n){\n\t\treturn 0;\n        } else if(n &&\n                  n > 3){\n\t\treturn 1;\n\t}\n}");
}

#[test]
fn whitespace_only_lines_and_unclosed_comment_markers_are_preserved() {
    let cfg = config("  TabConversion: {Enabled: true, TabWidth: 4, Style: Tab}");
    let source = "int f(void) {\n    \x0c\n    int value;\n // cformat off\n    return 0;\n    }";
    let expected = "int f(void) {\n    \x0c\n\tint value;\n // cformat off\n    return 0;\n    }";
    verify(source, &cfg, expected);
}

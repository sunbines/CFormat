use cformat::{format_source, Config};

fn verify(config: &str, input: &str, expected: &str) {
    let config = Config::from_yaml(config).unwrap();
    let result = format_source(input, &config).unwrap();
    assert!(!result.skipped, "{:?}", result.diagnostics);
    assert_eq!(result.output, expected);
    assert!(!format_source(&result.output, &config).unwrap().changed);
}

#[test]
fn kernel_loop_names_are_available_without_configuration() {
    let macro_heads = [
        "list_for_each(pos, head)",
        "list_for_each_safe(pos, next, head)",
        "list_for_each_entry(pos, head, link)",
        "list_for_each_entry_safe(pos, next, head, link)",
        "list_for_each_entry_rcu(pos, head, link)",
        "hlist_for_each_entry(pos, head, link)",
        "hlist_for_each_entry_safe(pos, next, head, link)",
        "hlist_for_each_entry_rcu(pos, head, link)",
        "for_each_cpu(cpu, mask)",
        "for_each_online_cpu(cpu)",
        "for_each_possible_cpu(cpu)",
        "for_each_node(node)",
        "for_each_sg(sgl, sg, nents, index)",
        "xa_for_each(xa, index, entry)",
    ];
    let mut source = String::from("void run(void) {\n");
    let mut expected = source.clone();
    for header in macro_heads {
        source.push_str(&format!(" {header}{{\nwork();\n  }}\n"));
        let (name, args) = header.split_once('(').unwrap();
        expected.push_str(&format!("    {name} ({args} {{\n        work();\n    }}\n"));
    }
    source.push_str("}\n");
    expected.push_str("}\n");
    verify("{}", &source, &source);
    verify("IndentWidth: 4\nUseTab: Never\nSpaceBeforeParens: ControlStatements\nBreakBeforeBraces: Linux", &source,
        &expected.replace("void run(void) {", "void run(void)\n{"));
}

#[test]
fn macro_loops_share_unbraced_indentation_and_else_binding() {
    let source = concat!(
        "void run(void) {\n",
        "if (ok)\n",
        "list_for_each(pos, head)\n",
        "for_each_online_cpu(cpu)\n",
        "work(pos, cpu);\n",
        "else\n",
        "cleanup();\n",
        "}\n"
    );
    let expected = concat!(
        "void run(void) {\n",
        "    if (ok)\n",
        "        list_for_each(pos, head)\n",
        "            for_each_online_cpu(cpu)\n",
        "                work(pos, cpu);\n",
        "    else\n",
        "        cleanup();\n",
        "}\n"
    );
    verify("IndentWidth: 4\nUseTab: Never", source, expected);
}

#[test]
fn wrapping_and_spacing_use_original_macro_token_boundaries() {
    let source = "void run(void) {\r\n    list_for_each_entry_safe   (pos, tmp, head, node){\r\n        work(pos);\r\n    }\r\n}";
    let rules = "BreakBeforeBraces: Custom\nBraceWrapping: {AfterControlStatement: Always}\nSpaceBeforeParens: Custom\nSpaceBeforeParensOptions: {AfterControlStatements: false}";
    let expected = "void run(void) {\r\n    list_for_each_entry_safe(pos, tmp, head, node)\r\n    {\r\n        work(pos);\r\n    }\r\n}";
    verify(rules, source, expected);

    let legacy = "Version: 1\nRules: {Whitespace: {Enabled: true, SpaceBeforeControlBrace: true}}";
    verify(legacy, source, &source.replace("node){", "node) {"));
}

#[test]
fn macro_definitions_comments_strings_and_expression_contexts_remain_protected() {
    let source = concat!(
        "#define LOOP(pos, h) list_for_each(pos,h)\n",
        "void list_for_each(int x, int y);\n",
        "void run(void) {\n",
        "    const char *s = \"list_for_each(pos,head)\";\n",
        "    use(list_for_each(pos,head));\n",
        "    ptr->list_for_each(pos,head);\n",
        "    // clang-format off\n",
        "    for_each_online_cpu(cpu){work();}\n",
        "    // clang-format on\n",
        "    for_each_cpu(cpu, mask) /* keep header */ {work();}\n",
        "#if DEBUG\n",
        "    list_for_each(pos,head) {work();}\n",
        "#endif\n",
        "    list_for_each(pos,head) {work();}\n",
        "}\n",
    );
    let expected = source.replace(
        "    list_for_each(pos,head) {work();}",
        "    list_for_each (pos,head) {work();}",
    );
    verify("SpaceBeforeParens: ControlStatements", source, &expected);
}

#[test]
fn unrelated_syntax_errors_still_skip_the_file() {
    let config = Config::from_yaml("SpaceBeforeParens: ControlStatements").unwrap();
    for input in [
        "void f(void) { list_for_each(p, h) { work(); } int a = ; }",
        "void f(void) { unknown_for_each(p, h) { work(); } }",
        "void f(void) {\nlist_for_each(p, h) \\\n{ work(); }\n}",
    ] {
        let result = format_source(input, &config).unwrap();
        assert!(result.skipped);
        assert_eq!(result.output, input);
    }
}

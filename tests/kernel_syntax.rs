use cformat::{format_source, Config};

fn assert_format(config: &str, source: &str, expected: &str) {
    let config = Config::from_yaml(config).unwrap();
    let result = format_source(source, &config).unwrap();
    assert!(!result.skipped, "{:?}", result.diagnostics);
    assert_eq!(result.output, expected);
    assert!(!format_source(&result.output, &config).unwrap().changed);
}

#[test]
fn handles_typedef_struct_and_static_functions_with_kernel_attributes() {
    let source = concat!(
        "typedef  struct {\nint field;\n} Data;\n",
        "typedef __maybe_unused struct S {\nint field;\n} S;\n",
        "static int __init start(void){\n",
        "int __maybe_unused x = 0;\n",
        "Data *__maybe_unused data;\n",
        "if(x){return 1;}\n",
        "return x;\n}\n",
        "__maybe_unused static void stop(void){\ncleanup();\n}\n",
        "static void exit_path(void) __exit{\ncleanup();\n}\n"
    );
    let expected = concat!(
        "typedef  struct {\n    int field;\n} Data;\n",
        "typedef __maybe_unused struct S {\n    int field;\n} S;\n",
        "static int __init start(void)\n{\n",
        "    int __maybe_unused x = 0;\n",
        "    Data *__maybe_unused data;\n",
        "    if (x) {return 1;}\n",
        "    return x;\n}\n",
        "__maybe_unused static void stop(void)\n{\n    cleanup();\n}\n",
        "static void exit_path(void) __exit\n{\n    cleanup();\n}\n"
    );
    assert_format(
        "BreakBeforeBraces: Linux\nIndentWidth: 4\nUseTab: Never\nSpaceBeforeParens: ControlStatements",
        source, expected
    );
}

#[test]
fn handles_kernel_chain_and_network_macros_together() {
    let source = concat!(
        "static int __init configure(void) {\n",
        "dev = list_first_entry(head, struct device, link);\n",
        "    h = hlist_entry_safe(node,\n                         struct device, link);\n",
        "list_for_each_entry_reverse(dev, head, link) {\n",
        "for_each_cpu_and(cpu, online, mask)\n",
        "for_each_netdev_rcu(net, netdev)\n",
        "visit(dev, netdev, cpu);\n}\n",
        "return 0;\n}\n"
    );
    let expected = concat!(
        "static int __init configure(void) {\n",
        "    dev = list_first_entry(head, struct device, link);\n",
        "    h = hlist_entry_safe(node,\n                         struct device, link);\n",
        "    list_for_each_entry_reverse (dev, head, link) {\n",
        "        for_each_cpu_and (cpu, online, mask)\n",
        "            for_each_netdev_rcu (net, netdev)\n",
        "                visit(dev, netdev, cpu);\n    }\n",
        "    return 0;\n}\n"
    );
    assert_format(
        "IndentWidth: 4\nUseTab: Never\nSpaceBeforeParens: ControlStatements",
        source,
        expected,
    );
}

#[test]
fn declared_statement_macros_allow_missing_source_semicolon() {
    let source = concat!(
        "#define REQBASE_INIT(st, dd) init(st, dd);\n",
        "static int __init start(void) {\n",
        "REQBASE_INIT(st ,dd)\n",
        "if(x){\nREQBASE_INIT(st ,dd)\n}\n",
        "return 0;\n}\n"
    );
    let expected = concat!(
        "#define REQBASE_INIT(st, dd) init(st, dd);\n",
        "static int __init start(void) {\n",
        "    REQBASE_INIT(st ,dd)\n",
        "    if (x){\n        REQBASE_INIT(st ,dd)\n    }\n",
        "    return 0;\n}\n"
    );
    assert_format("StatementMacros: [REQBASE_INIT]\nIndentWidth: 4\nUseTab: Never\nSpaceBeforeParens: ControlStatements", source, expected);
    assert_format(
        "IndentWidth: 4\nUseTab: Never\nSpaceBeforeParens: ControlStatements",
        source,
        expected,
    );
    let external = source.split_once('\n').unwrap().1;
    let expected_external = expected.split_once('\n').unwrap().1;
    let config = Config::from_yaml("IndentWidth: 4").unwrap();
    assert!(format_source(external, &config).unwrap().skipped);
    assert_format("StatementMacros: [REQBASE_INIT]\nIndentWidth: 4\nUseTab: Never\nSpaceBeforeParens: ControlStatements", external, expected_external);
    assert!(Config::from_yaml("StatementMacros: ['BAD(x)']").is_err());
}

#[test]
fn formats_balanced_branches_but_preserves_their_directives() {
    let source = concat!(
        "#ifndef HDR_H\n#define HDR_H\n",
        "typedef struct {\nint member;\n} Data;\n",
        "static int __init start(void) {\n",
        "  #if ENABLED\nif(x){return 0;}\n",
        "  #elif FALLBACK\nreturn 1;\n",
        "  #else\nreturn 2;\n  #endif\n}\n",
        "#endif\n"
    );
    let expected = concat!(
        "#ifndef HDR_H\n#define HDR_H\n",
        "typedef struct {\n    int member;\n} Data;\n",
        "static int __init start(void) {\n",
        "  #if ENABLED\n    if (x){return 0;}\n",
        "  #elif FALLBACK\n    return 1;\n",
        "  #else\n    return 2;\n  #endif\n}\n",
        "#endif\n"
    );
    assert_format(
        "IndentWidth: 4\nUseTab: Never\nSpaceBeforeParens: ControlStatements",
        source,
        expected,
    );
}

#[test]
fn ordinary_identifiers_and_invalid_code_do_not_gain_unrelated_repairs() {
    let source = "int __init; int f(void) { return __init; }\n";
    assert_format("IndentWidth: 4\nUseTab: Never", source, source);
    let config = Config::from_yaml("StatementMacros: [REQBASE_INIT]\nIndentWidth: 4").unwrap();
    for source in [
        "void f(void) {\nREQBASE_INIT(st ,dd)\n    int broken = ;\n}\n",
        "void f(void) {\n#if A\nif(x) {\n#else\n}\n#endif\n}\n",
    ] {
        let result = format_source(source, &config).unwrap();
        assert!(result.skipped);
        assert_eq!(result.output, source);
    }
}

#[test]
fn printk_with_string_prefix_macros_is_parsed_without_editing_the_literal_line() {
    let source = concat!(
        "#define LOG_PREFIX \"prefix \"\n",
        "static int __init start(void) {\n",
        "    printk(KERN_INFO \"dd %s\", s);\n",
        "    printk(LOG_PREFIX \"dd %s\" KBUILD_MODNAME, s);\n",
        "if(s){return 1;}\n",
        "return 0;\n}\n"
    );
    let expected = source
        .replace("if(s){", "    if (s){")
        .replace("\nreturn 0;", "\n    return 0;");
    assert_format(
        "IndentWidth: 4\nUseTab: Never\nSpaceBeforeParens: ControlStatements",
        source,
        &expected,
    );
}

#[test]
fn recognizes_local_statement_macros_with_or_without_a_semicolon() {
    let source = concat!(
        "#define REQBASE_INIT(st, dd) \\\n",
        "    do { init(st, dd); } while (0);\n",
        "void setup(void) {\n",
        "REQBASE_INIT(st ,dd)\n",
        "REQBASE_INIT(st ,dd);\n",
        "}\n"
    );
    let expected = source.replace("\nREQBASE_INIT", "\n    REQBASE_INIT");
    assert_format("IndentWidth: 4\nUseTab: Never", source, &expected);
}

#[test]
fn handles_a_locally_defined_field_macro_in_typedef_struct() {
    let source = concat!(
        "#ifndef DATA_H\n#define DATA_H\n",
        "#define FIELD(n) int n;\n",
        "typedef struct  {\n",
        "FIELD(value)\n",
        "FIELD(flags);\n",
        "int next;\n",
        "} Data;\n#endif\n",
    );
    let expected = source
        .replace("\nFIELD", "\n    FIELD")
        .replace("\nint next", "\n    int next");
    assert_format("IndentWidth: 4\nUseTab: Never", source, &expected);
}

#[test]
fn separates_optional_type_macro_from_the_following_typedef() {
    let source = concat!(
        "#ifndef FILE_OPERATION_H\n#define FILE_OPERATION_H\n",
        "typedef struct {\n    int x;\n} FileOperation_Recorder;\n",
        "DEFINE_OPTIONAL_TYPE(FileOperation_Recorder)\n\n\n",
        "typedef struct {\n",
        "nz_StorageClient *storage_;\n",
        "OptionalFileOperation_Recorder recorder;\n",
        "} FileOperation;\n#endif\n"
    );
    let expected = source
        .replace("\nnz_StorageClient", "\n    nz_StorageClient")
        .replace(
            "\nOptionalFileOperation_Recorder recorder",
            "\n    OptionalFileOperation_Recorder recorder",
        );
    assert_format("IndentWidth: 4\nUseTab: Never", source, &expected);
}

#[test]
fn an_inactive_or_undefined_macro_does_not_mask_a_missing_semicolon() {
    let config = Config::from_yaml("IndentWidth: 4").unwrap();
    for input in [
        "#define INIT(x) use(x);\n#undef INIT\nvoid f(void) {\nINIT(x)\n}\n",
        "#if FEATURE\n#define INIT(x) use(x);\n#else\nvoid f(void) {\nINIT(x)\n}\n#endif\n",
        "#define INIT(x) use(x)\nvoid f(void) {\nINIT(x)\n}\n",
    ] {
        assert!(format_source(input, &config).unwrap().skipped, "{input}");
    }
}

#[test]
fn supports_common_kernel_attributes_and_container_of_type_arguments() {
    let source = concat!(
        "__cold\n",
        "static __always_inline int __init start(int __maybe_unused flag) {\n",
        "struct device __rcu *dev;\n",
        "    dev = container_of(node,\n                       struct device, link);\n",
        "return flag;\n}\n"
    );
    let expected = source
        .replace("\nstruct device", "\n    struct device")
        .replace("\nreturn", "\n    return");
    assert_format("IndentWidth: 4\nUseTab: Never", source, &expected);
}

#[test]
fn remaining_parse_errors_are_reported_after_adapting_recognized_attributes() {
    let config = Config::from_yaml("IndentWidth: 4").unwrap();
    let source = "static int __init start(void) {\nint a = ;\nreturn a;\n}\n";
    let result = format_source(source, &config).unwrap();
    assert!(result.skipped);
    assert_eq!(result.output, source);
    let messages = result
        .diagnostics
        .iter()
        .map(|entry| entry.message.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(messages.contains("line 2, column"), "{messages}");
    assert!(!messages.contains("__init"), "{messages}");
}

#[test]
fn optional_type_macro_is_recognized_in_a_pragma_once_header_without_definitions() {
    let source = concat!(
        "#pragma once\n",
        "#include \"optional.h\"\n",
        "\n",
        "typedef struct {\n",
        "    int n;\n",
        "    int value;\n",
        "\n",
        "} FileOperation_Recorder;\n",
        "DEFINE_OPTIONAL_TYPE(FileOperation_Recorder)\n",
        "\n",
        "\n",
        "typedef struct {\n",
        "nz_StorageClient *storage_;\n",
        "    RoutingInfo *routing_;\n",
        "    UserInfo *userInfo_;\n",
        "    Meta_Inode *inode_;\n",
        "    OptionalFileOperation_Recorder recorder;\n",
        "} FileOperation;\n"
    );
    assert_format(
        "IndentWidth: 4\nUseTab: Never",
        source,
        &source.replace("\nnz_StorageClient", "\n    nz_StorageClient"),
    );
}

#[test]
fn handles_nz_vector_push_back_as_a_standalone_statement_without_configuration() {
    let source = concat!(
        "void store(void) {\n",
        "nz_vector_push_back(vec, value)\n",
        "nz_vector_push_back(vec, value);\n",
        "if (nz_vector_push_back(vec, value)) {\n",
        "return;\n}\n}\n"
    );
    let expected = concat!(
        "void store(void) {\n",
        "    nz_vector_push_back(vec, value)\n",
        "    nz_vector_push_back(vec, value);\n",
        "    if (nz_vector_push_back(vec, value)) {\n",
        "        return;\n    }\n}\n"
    );
    assert_format("IndentWidth: 4\nUseTab: Never", source, expected);
}

#[test]
fn leaves_missing_semicolons_on_vector_push_back_assignments_as_errors() {
    let config = Config::from_yaml("IndentWidth: 4").unwrap();
    let source = "void store(void) {\nresult = nz_vector_push_back(vec, value)\nreturn;\n}\n";
    let result = format_source(source, &config).unwrap();
    assert!(result.skipped);
    assert_eq!(result.output, source);
}

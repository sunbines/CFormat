use cformat::{format_source, Config};

#[test]
fn unconfigured_rules_are_byte_identical() {
    let source = "  /* 中文 */\r\n  if(not valid";
    for yaml in [
        "Version: 1",
        "Version: 1\nRules: {}",
        "Version: 1\nRules:\n  Whitespace: {Enabled: false, SpaceBeforeControlParens: true}",
    ] {
        let result = format_source(source, &Config::from_yaml(yaml).unwrap()).unwrap();
        assert_eq!(result.output.as_bytes(), source.as_bytes());
        assert!(!result.changed);
        assert!(!result.skipped);
    }
}

#[test]
fn rejects_invalid_yaml_and_conflicts() {
    for yaml in [
        "Language: Java", "Version: 2", "Version: '1'", "Version: 1\nLanguage: Cpp",
        "Version: 1\nBasedOnStyle: LLVM", "Version: 1\nVersion: 1", "Version: 1\nRules: {Whitespace: {}, Whitespace: {}}",
        "Version: 1\nRules: {TabConversion: {TabWidth: 0}}", "Version: 1\nRules: {Indentation: {TabWidth: 17}}",
        "Version: 1\nRules: {TabConversion: {TabWidth: null}}", "Version: 1\nRules: {TabConversion: {TabWidth: '4'}}",
        "Version: 1\nRules: {TabConversion: {Style: Tabs}}", "Version: 1\nRules: {TabConversion: {Enabled: true, TabWidth: 4}}",
        "Version: 1\nRules: {Indentation: {Enabled: true, IndentWidth: 4, TabWidth: 4}}",
        "Version: 1\nRules: {Whitespace: {SpaceBeforeControlParens: 'false'}}",
        "Version: 1\nRules: {Whitespace: {Enabled: false, Enabled: true}}",
        "Version: 1\nRules: {PointerAlignment: {Enabled: true, Style: Unknown}}", "Version: 1\n---\nVersion: 1",
        "Version: 1\nFiles: {Extensions: [4]}", "Version: 1\nSafety: {OnSyntaxError: Ignore}",
        "Version: 1\nRules: {Indentation: {Enabled: true, IndentWidth: 4, TabWidth: 4, UseTab: Never}, TabConversion: {Enabled: true, TabWidth: 4, Style: Tab}}",
    ] {
        assert!(Config::from_yaml(yaml).is_err(), "accepted {yaml}");
    }
}

use super::shell_command_span;

#[test]
fn shell_span_detects_only_lone_dollar_spans() {
    // Both sides of every boundary: spacing, position, emptiness.
    assert_eq!(shell_command_span("`$ python3 -c 'print(1)'`"), Some("python3 -c 'print(1)'"));
    assert_eq!(shell_command_span("`$cmd`"), Some("cmd"));
    assert_eq!(shell_command_span("  `$  ls`  "), Some("ls"));
    assert_eq!(shell_command_span("Run `$ foo` now"), None);
    assert_eq!(shell_command_span("`code`"), None);
    assert_eq!(shell_command_span("$ bare"), None);
    assert_eq!(shell_command_span("`$ `"), None);
    assert_eq!(shell_command_span("``"), None);
    assert_eq!(shell_command_span(""), None);
}

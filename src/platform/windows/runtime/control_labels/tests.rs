use super::update_text;

#[test]
fn native_label_receives_only_changes_and_retries_a_failed_write() {
    let mut displayed = None;
    let mut writes = Vec::new();

    for (text, succeeds) in [
        ("啟用", true),
        ("啟用", true),
        ("停用", false),
        ("停用", true),
        ("停用", true),
        ("", true),
    ] {
        update_text(&mut displayed, text, |value| {
            writes.push(value.to_owned());
            succeeds
        });
    }

    assert_eq!(writes, ["啟用", "停用", "停用", ""]);
    assert_eq!(displayed.as_deref(), Some(""));
}

use preman_yaml::edit::remove_keyed_value;

const VALUES: &str = "values";

#[test]
fn given_a_keyed_list_when_one_key_is_removed_then_only_its_item_goes() {
    let text = "name: QC\n# kept\nvalues:\n  - key: a\n    value: '1'\n  - key: b\n    value: \"2\"\n    enabled: false\n  - key: c\n    value: 3\n";
    let removed = remove_keyed_value(text, VALUES, "b").unwrap();
    assert_eq!(
        removed,
        "name: QC\n# kept\nvalues:\n  - key: a\n    value: '1'\n  - key: c\n    value: 3\n"
    );
}

#[test]
fn given_a_key_listed_twice_when_removed_then_both_items_go() {
    let text =
        "values:\n  - key: a\n    value: x\n  - key: b\n    value: y\n  - key: a\n    value: z\n";
    let removed = remove_keyed_value(text, VALUES, "a").unwrap();
    assert_eq!(removed, "values:\n  - key: b\n    value: y\n");
}

#[test]
fn given_a_missing_key_when_removed_then_the_text_is_unchanged() {
    let text = "name: QC\nvalues:\n  - key: a\n    value: x\n";
    assert_eq!(remove_keyed_value(text, VALUES, "nope").unwrap(), text);
    assert_eq!(
        remove_keyed_value("name: QC\n", VALUES, "a").unwrap(),
        "name: QC\n"
    );
}

#[test]
fn given_the_last_item_when_removed_then_the_list_is_left_empty() {
    let removed =
        remove_keyed_value("name: QC\nvalues:\n  - key: a\n    value: x\n", VALUES, "a").unwrap();
    assert!(!removed.contains("key: a"), "{removed}");
    assert!(removed.starts_with("name: QC\n"), "{removed}");
}

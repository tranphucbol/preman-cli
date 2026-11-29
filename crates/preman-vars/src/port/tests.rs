//! `test/vars.test.ts` (the `VariableStore` and `interpolate` suites) as cargo tests (ADR-028),
//! plus the `Template` and `resolveList` behaviour the bridge keeps in TypeScript.

use core_errors_rs::PremanError;
use indexmap::IndexMap;

use super::interpolate::{
    DynamicSamples, InterpolateResult, NoGenerators, interpolate, interpolate_strict, next_token,
};
use super::store::{Scope, VariableStore};
use super::template::{
    Entry, EntryList, Template, TemplateOptions, resolve_list, resolve_list_again,
};

type Outcome = Result<(), PremanError>;

fn store_of(scopes: &[(Scope, &[(&str, &str)])]) -> VariableStore {
    scopes
        .iter()
        .fold(VariableStore::new(), |store, (scope, pairs)| {
            store.with_scope(*scope, pairs.iter().copied())
        })
}

fn fixture() -> VariableStore {
    store_of(&[(
        Scope::Environment,
        &[("host", "localhost"), ("port", "9090"), ("greeting", "hi")], // recorded-literal: a test input
    )])
}

fn resolve(text: &str, store: &VariableStore) -> Result<InterpolateResult, PremanError> {
    interpolate(text, store, &mut DynamicSamples::new(), &mut NoGenerators)
}

/// A source that counts, so every value it draws is a different one.
fn counter() -> impl FnMut(&str) -> Result<String, PremanError> {
    let mut drawn = 0;
    move |name: &str| {
        drawn += 1;
        Ok(format!("{name}#{drawn}"))
    }
}

fn map(pairs: &[(&str, &str)]) -> IndexMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn given_same_key_in_every_scope_when_get_then_local_wins_then_environment_then_collection_then_globals()
 {
    let store = store_of(&[
        (
            Scope::Globals,
            &[("a", "g"), ("b", "g"), ("c", "g"), ("d", "g")], // recorded-literal: a test input
        ),
        (Scope::Collection, &[("a", "c"), ("b", "c"), ("c", "c")]), // recorded-literal: a test input
        (Scope::Environment, &[("a", "e"), ("b", "e")]), // recorded-literal: a test input
        (Scope::Local, &[("a", "l")]),                   // recorded-literal: a test input
    ]);
    assert_eq!(store.get("a"), Some("l")); // recorded-literal: a test input
    assert_eq!(store.get("b"), Some("e")); // recorded-literal: a test input
    assert_eq!(store.get("c"), Some("c")); // recorded-literal: a test input
    assert_eq!(store.get("d"), Some("g")); // recorded-literal: a test input
    assert_eq!(store.get("missing"), None); // recorded-literal: a test input
}

#[test]
fn given_data_and_environment_both_set_key_when_reading_then_environment_wins() {
    let store = store_of(&[
        (Scope::Data, &[("value", "data")]), // recorded-literal: a test input
        (Scope::Environment, &[("value", "environment")]), // recorded-literal: a test input
    ]);
    assert_eq!(store.get("value"), Some("environment")); // recorded-literal: a test input
}

#[test]
fn given_data_and_collection_both_set_key_when_reading_then_data_wins() {
    let store = store_of(&[
        (Scope::Collection, &[("value", "collection")]), // recorded-literal: a test input
        (Scope::Data, &[("value", "data")]),             // recorded-literal: a test input
    ]);
    assert_eq!(store.get("value"), Some("data")); // recorded-literal: a test input
}

#[test]
fn given_no_writes_when_checking_changes_then_nothing_is_dirty() {
    let mut store = store_of(&[(Scope::Environment, &[("a", "1")])]); // recorded-literal: a test input
    assert!(!store.has_changes(Scope::Environment));
    // Writing the identical value is not a change.
    store.set(Scope::Environment, "a", "1"); // recorded-literal: a test input
    assert!(!store.has_changes(Scope::Environment));
}

#[test]
fn given_writes_and_unsets_when_checking_changes_then_tracks_per_scope() {
    let mut store = store_of(&[(Scope::Environment, &[("a", "1"), ("b", "2")])]); // recorded-literal: a test input
    store.set(Scope::Environment, "a", 42.to_string()); // recorded-literal: a test input
    store.unset(Scope::Environment, "b"); // recorded-literal: a test input
    store.set(Scope::Globals, "g", "x"); // recorded-literal: a test input

    assert_eq!(
        store.changes(Scope::Environment),
        map(&[("a", "42"), ("b", "")]) // recorded-literal: a test input
    );
    assert_eq!(store.changes(Scope::Globals), map(&[("g", "x")])); // recorded-literal: a test input
    assert_eq!(store.changes(Scope::Local), map(&[]));
    assert_eq!(store.get("a"), Some("42")); // recorded-literal: a test input
}

#[test]
fn given_unset_of_absent_key_when_checking_changes_then_nothing_is_dirty() {
    let mut store = VariableStore::new();
    store.unset(Scope::Local, "never"); // recorded-literal: a test input
    assert!(!store.has_changes(Scope::Local));
}

#[test]
fn given_array_index_keys_when_snapshot_then_they_come_first_as_in_a_js_object() {
    let store = store_of(&[(
        Scope::Local,
        &[("b", "1"), ("10", "2"), ("a", "3"), ("2", "4")], // recorded-literal: a test input
    )]);
    let keys: Vec<_> = store.snapshot(Scope::Local).into_keys().collect();
    assert_eq!(keys, ["2", "10", "b", "a"]); // recorded-literal: a test input
}

#[test]
fn given_scope_names_when_parsed_then_only_the_five_scopes_answer() {
    for scope in Scope::ALL {
        assert_eq!(Scope::parse(scope.name()), Some(scope));
    }
    assert_eq!(Scope::parse("Globals"), None); // recorded-literal: a test input
    assert_eq!(Scope::parse("constructor"), None); // recorded-literal: a test input
}

#[test]
fn given_known_variables_when_interpolating_then_substitutes_all() -> Outcome {
    assert_eq!(
        resolve("{{host}}:{{port}}", &fixture())?.text, // recorded-literal: a test input
        "localhost:9090"                                // recorded-literal: a test input
    );
    Ok(())
}

#[test]
fn given_padded_token_when_interpolating_then_trims_name() -> Outcome {
    assert_eq!(resolve("{{  greeting  }}", &fixture())?.text, "hi"); // recorded-literal: a test input
    Ok(())
}

#[test]
fn given_two_guid_tokens_when_interpolating_then_each_is_evaluated_independently() -> Outcome {
    let mut samples = DynamicSamples::new();
    let result = interpolate(
        r#"{"a":"{{$guid}}","b":"{{$guid}}"}"#,
        &fixture(),
        &mut samples,
        &mut counter(),
    )?;
    assert_eq!(result.text, r#"{"a":"$guid#1","b":"$guid#2"}"#);
    assert_eq!(samples, ["$guid#1", "$guid#2"]);
    Ok(())
}

#[test]
fn given_samples_when_interpolating_again_then_the_same_values_are_drawn() -> Outcome {
    let mut samples = DynamicSamples::new();
    let text = "{{$randomUUID}} {{$randomUUID}}";
    let first = interpolate(text, &fixture(), &mut samples, &mut counter())?;
    let second = interpolate(text, &fixture(), &mut samples, &mut NoGenerators)?;
    assert_eq!(first, second);
    Ok(())
}

#[test]
fn given_no_generator_when_a_dynamic_value_is_needed_then_it_fails_naming_it() {
    let error = resolve("{{$timestamp}}", &fixture()).err();
    assert!(error.is_some_and(|error| error.message.contains("{{$timestamp}}")));
}

#[test]
fn given_nested_variable_when_interpolating_then_expands_recursively() -> Outcome {
    let store = store_of(&[(
        Scope::Environment,
        &[
            ("target", "{{host}}:{{port}}"), // recorded-literal: a test input
            ("host", "example.com"),         // recorded-literal: a test input
            ("port", "443"),                 // recorded-literal: a test input
        ],
    )]);
    assert_eq!(resolve("{{target}}", &store)?.text, "example.com:443"); // recorded-literal: a test input
    Ok(())
}

#[test]
fn given_dynamic_variable_inside_resolved_token_when_interpolating_then_still_generated() -> Outcome
{
    let store = store_of(&[(Scope::Environment, &[("generated", "{{$randomEmail}}")])]); // recorded-literal: a test input
    let mut samples = DynamicSamples::new();
    let result = interpolate("{{generated}}", &store, &mut samples, &mut counter())?;
    assert_eq!(result.text, "$randomEmail#1");
    Ok(())
}

#[test]
fn given_a_dynamic_value_holding_a_token_when_interpolating_then_it_is_not_expanded() -> Outcome {
    let mut samples = vec!["{{host}}".to_owned()]; // recorded-literal: a test input
    let result = interpolate("{{$guid}}", &fixture(), &mut samples, &mut NoGenerators)?; // recorded-literal: a test input
    assert_eq!(result.text, "{{host}}"); // recorded-literal: a test input
    Ok(())
}

#[test]
fn given_self_referential_variable_when_interpolating_then_throws_cycle_error() {
    let store = store_of(&[(Scope::Environment, &[("a", "{{b}}"), ("b", "{{a}}")])]); // recorded-literal: a test input
    let error = resolve("{{a}}", &store).err(); // recorded-literal: a test input
    assert!(error.is_some_and(|error| error.message.contains("cycle detected")));
}

#[test]
fn given_a_chain_deeper_than_ten_when_interpolating_then_it_fails_with_the_chain() {
    let names: Vec<String> = (0..=11).map(|level| format!("l{level}")).collect();
    let pairs: Vec<(String, String)> = names
        .windows(2)
        .map(|pair| (pair[0].clone(), format!("{{{{{}}}}}", pair[1])))
        .collect();
    let store = VariableStore::new().with_scope(Scope::Environment, pairs);
    let error = resolve("{{l0}}", &store).err(); // recorded-literal: a test input
    assert!(error.is_some_and(|error| {
        error.message.contains("10 levels")
            && error
                .details
                .iter()
                .any(|detail| detail.starts_with("chain: "))
    }));
}

#[test]
fn given_unknown_variable_when_interpolating_then_reports_missing_and_keeps_token() -> Outcome {
    let result = resolve("{{host}}/{{nope}}", &fixture())?; // recorded-literal: a test input
    assert_eq!(result.missing, ["nope"]); // recorded-literal: a test input
    assert_eq!(result.text, "localhost/{{nope}}"); // recorded-literal: a test input
    Ok(())
}

#[test]
fn given_unsupported_dynamic_variable_when_interpolating_then_reported_separately() -> Outcome {
    let result = resolve("{{$randomEmial}}", &fixture())?; // recorded-literal: a test input
    assert_eq!(result.unsupported, ["$randomEmial"]); // recorded-literal: a test input
    assert!(result.missing.is_empty());
    Ok(())
}

#[test]
fn given_unresolved_tokens_when_interpolate_strict_then_throws_with_actionable_details()
-> Result<(), String> {
    let error = interpolate_strict(
        "{{nope}} {{$randomEmial}}", // recorded-literal: a test input
        &fixture(),
        "message body", // recorded-literal: a test input
        &mut DynamicSamples::new(),
        &mut NoGenerators,
    )
    .err()
    .ok_or("should have thrown")?;
    assert!(error.message.contains("message body")); // recorded-literal: a test input
    let details = error.details.join("\n");
    assert!(details.contains("{{nope}}"));
    assert!(details.contains("$randomEmail"));
    Ok(())
}

#[test]
fn given_text_without_tokens_when_interpolate_strict_then_returned_verbatim() -> Outcome {
    let text = interpolate_strict(
        "plain text", // recorded-literal: a test input
        &fixture(),
        "url", // recorded-literal: a test input
        &mut DynamicSamples::new(),
        &mut NoGenerators,
    )?;
    assert_eq!(text, "plain text"); // recorded-literal: a test input
    Ok(())
}

#[test]
fn given_replacement_patterns_in_a_value_when_interpolating_then_they_are_literal() -> Outcome {
    let store = store_of(&[(Scope::Local, &[("v", "$& $1 $$")])]); // recorded-literal: a test input
    assert_eq!(resolve("[{{v}}]", &store)?.text, "[$& $1 $$]");
    Ok(())
}

#[test]
fn given_braces_around_a_token_when_scanned_then_the_regex_match_is_found() {
    assert_eq!(next_token("{{{host}}}"), Some((1, 9, "host"))); // recorded-literal: a test input
    assert_eq!(next_token("{{ho{st}}"), None); // recorded-literal: a test input
    assert_eq!(next_token("{{ho{{st}}"), Some((4, 10, "st")));
    assert_eq!(next_token("{{}} {{ }}"), Some((5, 10, " "))); // recorded-literal: a test input
    assert_eq!(next_token("{{host}"), None); // recorded-literal: a test input
}

#[test]
fn given_a_template_when_the_scripts_leave_it_alone_then_the_file_is_resolved_again() -> Outcome {
    let mut store = fixture();
    let mut source = counter();
    let mut template = Template::new(
        "{{host}}/{{$guid}}",
        &store,
        "url", // recorded-literal: a test input
        TemplateOptions::default(),
        &mut source,
    )?;
    assert_eq!(template.resolved(), "localhost/$guid#1");

    store.set(Scope::Local, "host", "changed"); // recorded-literal: a test input
    let current = template.resolved().to_owned();
    // The guid the scripts saw is the guid that is sent; the host a script changed is picked up.
    assert_eq!(
        template.send(&current, &store, &mut source)?,
        "changed/$guid#1"
    );
    Ok(())
}

#[test]
fn given_a_template_when_a_script_rewrote_it_then_only_its_tokens_are_resolved() -> Outcome {
    let store = fixture();
    let mut source = counter();
    let mut template = Template::new(
        "{{host}}", // recorded-literal: a test input
        &store,
        "url", // recorded-literal: a test input
        TemplateOptions::default(),
        &mut source,
    )?;
    assert_eq!(
        template.send("{{port}}-{{$guid}}", &store, &mut source)?,
        "9090-$guid#1"
    );
    Ok(())
}

#[test]
fn given_a_strict_template_when_a_token_is_missing_then_the_first_resolution_fails() -> Outcome {
    let strict = TemplateOptions { strict: true };
    let error = Template::new("{{nope}}", &fixture(), "url", strict, &mut NoGenerators).err(); // recorded-literal: a test input
    assert!(error.is_some_and(|error| error.message.contains("url"))); // recorded-literal: a test input

    let mut lax = Template::new(
        "{{nope}}",
        &fixture(),
        "url", // recorded-literal: a test input
        TemplateOptions::default(),
        &mut NoGenerators,
    )?;
    assert_eq!(lax.resolved(), "{{nope}}");
    assert!(lax.resend(&fixture(), &mut NoGenerators).is_err());
    Ok(())
}

#[derive(Default)]
struct Headers(Vec<Entry>);

impl EntryList for Headers {
    fn all(&self) -> Vec<Entry> {
        self.0.clone()
    }

    fn upsert(&mut self, entry: Entry) {
        match self
            .0
            .iter_mut()
            .find(|held| held.key.eq_ignore_ascii_case(&entry.key))
        {
            Some(held) => *held = entry,
            None => self.0.push(entry),
        }
    }
}

fn entry(key: &str, value: &str, disabled: Option<bool>) -> Entry {
    Entry {
        key: key.to_owned(),
        value: value.to_owned(),
        disabled,
    }
}

#[test]
fn given_a_list_when_resolved_then_duplicates_and_disabled_entries_get_no_template() -> Outcome {
    let entries = [
        entry("Host", "{{host}}", None), // recorded-literal: a test input
        entry("X-Dup", "{{port}}", Some(false)),
        entry("x-dup", "two", None), // recorded-literal: a test input
        entry("Off", "{{nope}}", Some(true)),
    ];
    let list = resolve_list(
        &entries,
        &fixture(),
        |key| format!("header '{key}'"),
        &mut NoGenerators,
    )?;

    assert_eq!(
        list.entries,
        [
            entry("Host", "localhost", None), // recorded-literal: a test input
            entry("X-Dup", "9090", Some(false)), // recorded-literal: a test input
            entry("x-dup", "two", None),      // recorded-literal: a test input
            entry("Off", "{{nope}}", Some(true)),
        ]
    );
    assert_eq!(list.templates.keys().collect::<Vec<_>>(), ["host"]); // recorded-literal: a test input
    Ok(())
}

#[test]
fn given_a_resolved_list_when_resolved_again_then_script_writes_are_kept() -> Outcome {
    let entries = [
        entry("Host", "{{host}}", None), // recorded-literal: a test input
        entry("Port", "{{port}}", None),
    ];
    let mut list = resolve_list(&entries, &fixture(), str::to_owned, &mut NoGenerators)?;
    let mut headers = Headers(list.entries.clone());
    headers.upsert(entry("port", "{{greeting}}", None)); // recorded-literal: a test input
    headers.upsert(entry("Auth", "{{nope}}", None));

    let mut store = fixture();
    store.set(Scope::Local, "host", "remote"); // recorded-literal: a test input
    resolve_list_again(&mut headers, &mut list.templates, &store, &mut NoGenerators)?;

    assert_eq!(
        headers.0,
        [
            entry("Host", "remote", None),
            entry("port", "hi", None), // recorded-literal: a test input
            entry("Auth", "{{nope}}", None),
        ]
    );
    Ok(())
}

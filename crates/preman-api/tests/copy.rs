//! `copy_selection`: what a command says it leaves out.

mod support;

use preman_api::command::{CopySelectionArgs, copy_selection};
use preman_api::selection::EnvironmentChoice;
use preman_vars::interpolate::NoGenerators;
use support::clone_ws;

fn reason_for(root: &str, selector: &str, field: &str) -> String {
    let args = CopySelectionArgs {
        dir: root.to_owned(),
        selector: Some(selector.to_owned()),
        env: EnvironmentChoice::NoEnvironment,
        vars: [("grpc_url".to_owned(), "localhost:50051".to_owned())]
            .into_iter()
            .collect(),
        ..CopySelectionArgs::default()
    };
    let copy = copy_selection(&args, None, &mut NoGenerators).unwrap();
    copy.plan
        .unexpressed
        .iter()
        .find(|entry| entry.field == field)
        .unwrap_or_else(|| panic!("no {field} in {:?}", copy.plan.unexpressed))
        .reason
        .clone()
}

#[test]
fn given_an_on_message_script_when_copied_then_its_reason_is_about_messages_not_headers() {
    let ws = clone_ws();

    let reason = reason_for(&ws.root, "payment/Ping", "onMessage");

    assert_eq!(
        reason,
        "not run; a command prints the response and runs no script on its messages"
    );
}

#[test]
fn given_a_before_invoke_script_when_copied_then_its_reason_still_names_the_header() {
    let ws = clone_ws();

    let reason = reason_for(
        &ws.root,
        "payment/Ping",
        "collection payment grpc:beforeInvoke",
    );

    assert_eq!(
        reason,
        "not run; a script that sets a header is not in this command"
    );
}

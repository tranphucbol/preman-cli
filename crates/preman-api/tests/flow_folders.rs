//! Flows in folders, renamed and moved (decision 116): the files they leave, and what points at
//! them by path following them there.

mod support;

use std::path::Path;

use preman_api::catalog::NodeKind;
use preman_api::host::{EngineHost, Moved, MutateOp, MutateResult};
use preman_errors::PremanError;
use support::clone_ws;

const FLOWS: &str = "postman/flows";
const REFUNDS: &str = "postman/flows/Refunds";

fn host(root: &str) -> EngineHost {
    EngineHost::new(root, |_| {})
}

fn flow(host: &EngineHost, name: &str, parent: Option<&str>) -> String {
    host.mutate(&MutateOp::CreateFlow {
        name: name.into(),
        parent_id: parent.map(str::to_owned),
    })
    .unwrap()
    .node_id
    .unwrap()
}

fn folder(host: &EngineHost, name: &str, parent: &str) -> String {
    host.mutate(&MutateOp::CreateFolder {
        parent_id: parent.into(),
        name: name.into(),
        order: None,
    })
    .unwrap()
    .node_id
    .unwrap()
}

fn rename(host: &EngineHost, target: &str, name: &str) -> Result<MutateResult, PremanError> {
    host.mutate(&MutateOp::Rename {
        target_id: target.into(),
        name: name.into(),
    })
}

fn move_to(host: &EngineHost, target: &str, parent: &str) -> Result<MutateResult, PremanError> {
    host.mutate(&MutateOp::Move {
        target_id: target.into(),
        parent_id: parent.into(),
        order: None,
    })
}

fn moved(pairs: &[(&str, &str)]) -> Vec<Moved> {
    pairs
        .iter()
        .map(|(from, to)| Moved {
            from: (*from).into(),
            to: (*to).into(),
        })
        .collect()
}

fn read(root: &str, id: &str) -> String {
    std::fs::read_to_string(Path::new(root).join(id)).unwrap()
}

fn write(root: &str, id: &str, text: &str) {
    let file = Path::new(root).join(id);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

#[test]
fn given_flows_in_nested_folders_when_listed_then_each_folder_holds_its_own_by_depth() {
    let clone = clone_ws();
    let host = host(&clone.root);
    folder(&host, "Refunds", FLOWS);
    folder(&host, "FX", REFUNDS);
    flow(&host, "Normal", Some(REFUNDS));
    flow(&host, "Fixed", Some("postman/flows/Refunds/FX"));
    flow(&host, "Pay", None);
    write(&clone.root, "postman/flows/.trash/Old.flow", "{}");

    let catalog = host.catalog().unwrap();
    let rows: Vec<(&str, NodeKind, Option<&str>, u32)> = catalog
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Flow | NodeKind::FlowFolder))
        .map(|n| (n.id.as_str(), n.kind, n.parent_id.as_deref(), n.depth))
        .collect();

    assert_eq!(
        rows,
        [
            (REFUNDS, NodeKind::FlowFolder, None, 0),
            (
                "postman/flows/Refunds/FX",
                NodeKind::FlowFolder,
                Some(REFUNDS),
                1
            ),
            (
                "postman/flows/Refunds/FX/Fixed.flow",
                NodeKind::Flow,
                Some("postman/flows/Refunds/FX"),
                2
            ),
            (
                "postman/flows/Refunds/Normal.flow",
                NodeKind::Flow,
                Some(REFUNDS),
                1
            ),
            ("postman/flows/Pay.flow", NodeKind::Flow, None, 0),
        ]
    );
}

#[test]
fn given_a_flow_when_renamed_to_a_name_another_flow_there_has_then_it_is_refused_by_name() {
    let clone = clone_ws();
    let host = host(&clone.root);
    folder(&host, "Refunds", FLOWS);
    flow(&host, "Normal", Some(REFUNDS));
    flow(&host, "Fixed", Some(REFUNDS));

    let error = rename(&host, "postman/flows/Refunds/Fixed.flow", "Normal").unwrap_err();

    assert_eq!(
        error.message,
        "there is already a flow named \"Normal\" in postman/flows/Refunds"
    );
    assert_eq!(
        error.details,
        ["pick another name, or move or rename that one first"]
    );
    assert!(
        Path::new(&clone.root)
            .join("postman/flows/Refunds/Fixed.flow")
            .exists()
    );
}

#[test]
fn given_a_flow_when_its_name_changes_case_then_it_is_renamed_not_refused() {
    let clone = clone_ws();
    let host = host(&clone.root);
    flow(&host, "refund", None);

    let result = rename(&host, "postman/flows/refund.flow", "Refund").unwrap();

    assert_eq!(result.node_id.as_deref(), Some("postman/flows/Refund.flow"));
    assert_eq!(
        result.moved,
        moved(&[("postman/flows/refund.flow", "postman/flows/Refund.flow")])
    );
    let text = read(&clone.root, "postman/flows/Refund.flow");
    assert!(text.contains("\"name\": \"Refund\""), "{text}");
}

#[test]
fn given_a_folder_when_moved_into_another_then_it_and_everything_in_it_move_and_say_so() {
    let clone = clone_ws();
    let host = host(&clone.root);
    folder(&host, "Refunds", FLOWS);
    folder(&host, "FX", FLOWS);
    flow(&host, "Fixed", Some("postman/flows/FX"));

    let result = move_to(&host, "postman/flows/FX", REFUNDS).unwrap();

    assert_eq!(result.node_id.as_deref(), Some("postman/flows/Refunds/FX"));
    assert_eq!(
        result.moved,
        moved(&[
            ("postman/flows/FX", "postman/flows/Refunds/FX"),
            (
                "postman/flows/FX/Fixed.flow",
                "postman/flows/Refunds/FX/Fixed.flow"
            ),
        ])
    );
    assert!(
        Path::new(&clone.root)
            .join("postman/flows/Refunds/FX/Fixed.flow")
            .exists()
    );
}

#[test]
fn given_a_folder_when_moved_into_itself_or_a_collection_then_it_is_refused() {
    let clone = clone_ws();
    let host = host(&clone.root);
    folder(&host, "Refunds", FLOWS);
    folder(&host, "FX", REFUNDS);
    flow(&host, "Pay", None);

    let inside = move_to(&host, REFUNDS, "postman/flows/Refunds/FX").unwrap_err();
    let collection = move_to(
        &host,
        "postman/flows/Pay.flow",
        "postman/collections/payment",
    )
    .unwrap_err();
    let request_in = move_to(
        &host,
        "postman/collections/payment/Ping.request.yaml",
        REFUNDS,
    )
    .unwrap_err();

    assert_eq!(
        inside.message,
        "cannot move postman/flows/Refunds into itself or a folder inside it"
    );
    assert_eq!(collection.message, "postman/flows/Pay.flow is a flow");
    assert_eq!(
        collection.details,
        ["a flow lives in postman/flows or its folders, where preman finds it"]
    );
    assert_eq!(request_in.message, "\"postman/flows/Refunds\" holds flows");
}

#[test]
fn given_a_flow_moved_when_a_same_named_flow_is_there_then_it_is_refused() {
    let clone = clone_ws();
    let host = host(&clone.root);
    folder(&host, "Refunds", FLOWS);
    flow(&host, "Pay", None);
    flow(&host, "Pay", Some(REFUNDS));

    let error = move_to(&host, "postman/flows/Pay.flow", REFUNDS).unwrap_err();

    assert_eq!(
        error.message,
        "there is already a flow named \"Pay\" in postman/flows/Refunds"
    );
}

#[test]
fn given_a_moved_flow_when_others_name_it_by_path_then_each_follows_in_its_own_form() {
    let clone = clone_ws();
    let root = clone.root.clone();
    let host = host(&root);
    folder(&host, "Refunds", FLOWS);
    flow(&host, "Pay", None);
    let absolute = format!("{root}/postman/flows/Pay.flow");
    let caller = format!(
        "{{\n\t\"name\": \"Caller\",\n\t\"flow\": {{\"nodes\": {{\n\t\t\"m1\": {{\"type\": \"system/module@1\", \"config\": {{\"flowId\": \"Pay.flow\"}}}},\n\t\t\"m2\": {{\"type\": \"system/module@1\", \"config\": {{\"flowId\": \"{absolute}\"}}}},\n\t\t\"m3\": {{\"type\": \"system/module@1\", \"config\": {{\"flowId\": \"C:/Users/other/Pay.flow\"}}}}\n\t}}}}\n}}\n"
    );
    write(&root, "postman/flows/Caller.flow", &caller);
    let preman = "# kept\nflows:\n  scriptsModifyEnvVars: false\n  files:\n    postman/flows/Pay.flow:\n      scriptsModifyEnvVars: true\n";
    write(&root, ".postman/preman.yaml", preman);
    let resources = read(&root, ".postman/resources.yaml");
    let resources = format!(
        "{resources}cloudResources:\n  flows:\n    ../postman/flows/Pay.flow: 1234-pay\n    ../postman/flows/Caller.flow: 1234-caller\n"
    );
    write(&root, ".postman/resources.yaml", &resources);
    let flow_resources = format!(
        "{{\n\t\"version\": 1,\n\t\"flows\": {{\n\t\t\"a\": {{\"path\": \"{absolute}\"}},\n\t\t\"b\": {{\"path\": \"postman/flows/Pay.flow\"}},\n\t\t\"c\": {{\"path\": \"C:/Users/other/Pay.flow\"}}\n\t}}\n}}\n"
    );
    write(&root, "postman/flows/flow-resources.json", &flow_resources);

    move_to(&host, "postman/flows/Pay.flow", REFUNDS).unwrap();

    let new_absolute = format!("{root}/postman/flows/Refunds/Pay.flow");
    assert_eq!(
        read(&root, "postman/flows/Caller.flow"),
        caller
            .replace("\"Pay.flow\"", "\"Refunds/Pay.flow\"")
            .replace(&absolute, &new_absolute)
    );
    assert_eq!(
        read(&root, ".postman/preman.yaml"),
        preman.replace("postman/flows/Pay.flow:", "postman/flows/Refunds/Pay.flow:")
    );
    assert_eq!(
        read(&root, ".postman/resources.yaml"),
        resources.replace(
            "../postman/flows/Pay.flow:",
            "../postman/flows/Refunds/Pay.flow:"
        )
    );
    assert_eq!(
        read(&root, "postman/flows/flow-resources.json"),
        flow_resources.replace(&absolute, &new_absolute).replace(
            "\"postman/flows/Pay.flow\"",
            "\"postman/flows/Refunds/Pay.flow\""
        )
    );
}

#[test]
fn given_a_flow_naming_another_beside_it_when_it_moves_then_its_relative_flow_id_follows() {
    let clone = clone_ws();
    let root = clone.root.clone();
    let host = host(&root);
    folder(&host, "Refunds", FLOWS);
    flow(&host, "Pay", None);
    let caller = "{\n\t\"name\": \"Caller\",\n\t\"flow\": {\"nodes\": {\"m1\": {\"config\": {\"flowId\": \"./Pay.flow\"}}}}\n}\n";
    write(&root, "postman/flows/Caller.flow", caller);

    move_to(&host, "postman/flows/Caller.flow", REFUNDS).unwrap();

    assert_eq!(
        read(&root, "postman/flows/Refunds/Caller.flow"),
        caller.replace("\"./Pay.flow\"", "\"../Pay.flow\"")
    );
}

#[test]
fn given_a_folder_with_a_flow_when_deleted_then_both_are_gone_from_the_list() {
    let clone = clone_ws();
    let host = host(&clone.root);
    folder(&host, "Refunds", FLOWS);
    flow(&host, "Normal", Some(REFUNDS));

    host.mutate(&MutateOp::Delete {
        target_id: REFUNDS.into(),
    })
    .unwrap();

    let catalog = host.catalog().unwrap();
    assert!(
        !catalog.nodes.iter().any(|n| n.id.starts_with(REFUNDS)),
        "{:?}",
        catalog.nodes
    );
}

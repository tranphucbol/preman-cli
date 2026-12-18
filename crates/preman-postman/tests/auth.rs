//! `test/postman.auth.test.ts`: collection and folder auth arrive as arrays and are written as
//! their first entry; request auth stays an object; no diagnostic quotes a secret. Postman's
//! `null` for an unset optional field, at any level, is read as the field's absence.

mod bridge;
mod support;

use bridge::source_from_js;
use preman_errors::PremanError;
use preman_postman::convert::{FilePlan, plan_workspace};
use preman_postman::model::{CLOUD_COLLECTION, parse_response};
use preman_postman::progress::NoProgress;
use preman_postman::write::apply_plan;
use preman_workspace::collections::list_requests;
use preman_workspace::discover::require_workspace;
use preman_workspace::js;
use preman_workspace::request_file::parse_request_file;
use preman_yaml::Value as Yaml;
use serde_json::{Value, json};
use support::{TempDir, detail_of, yaml};

const COLLECTION_DEFINITION: &str = "postman/collections/Collection/.resources/definition.yaml";
const FOLDER_DEFINITION: &str = "postman/collections/Collection/Outer/.resources/definition.yaml";

fn profile() -> Value {
    json!({
        "type": "bearer",
        "id": "profile-id",
        "name": "Primary",
        "custom": {"retained": true},
        "credentials": [
            {"key": "token", "value": "first-secret", "disabled": true, "custom": "retained"},
            {"key": "token", "value": "second-secret"},
        ],
    })
}

fn scripts() -> Value {
    json!([{"type": "beforeInvoke", "code": "pm.variables.set('ready', true);", "custom": true}])
}

/// `auth` at `level`, `undefined` everywhere else, as the TypeScript spreads it.
fn at(auth: &Option<Value>, level: &str, here: &str) -> Value {
    match auth {
        Some(value) if level == here => value.clone(),
        _ => json!({"$undefined": true}),
    }
}

fn source(auth: Option<Value>, level: &str, kind: &str) -> Value {
    let mut request = detail_of(if kind == "grpc-request" {
        "item-grpc-exchange"
    } else {
        "item-http-profile"
    });
    request["auth"] = at(&auth, level, "request");
    let leaf = json!({"kind": kind, "name": "Request", "detail": request, "children": []});
    let inner = json!({"kind": "collection", "name": "Inner", "detail": {"name": "Inner"}, "children": [leaf]});
    let outer = json!({
        "kind": "folder",
        "name": "Outer",
        "detail": {"name": "Outer", "auth": at(&auth, level, "folder")},
        "children": [inner],
    });
    json!({
        "workspaceId": "workspace",
        "name": "Workspace",
        "environments": [],
        "collections": [{
            "id": "collection-id",
            "detail": {"name": "Collection", "auth": at(&auth, level, "collection")},
            "items": [outer],
        }],
    })
}

fn plan(source: &Value) -> Result<FilePlan, PremanError> {
    plan_workspace(&source_from_js(source))
}

fn written(plan: &FilePlan, matches: impl Fn(&str) -> bool) -> Value {
    plan.files
        .iter()
        .find(|file| matches(&file.relative_path))
        .map(|file| yaml(&file.contents))
        .unwrap_or_else(|| panic!("no matching file in plan"))
}

fn request_auth(plan: &FilePlan) -> Option<Value> {
    written(plan, |path| path.ends_with("Request.request.yaml"))
        .get("auth")
        .cloned()
}

fn diagnostic(failure: &PremanError) -> String {
    std::iter::once(failure.message.as_str())
        .chain(failure.details.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_secret_free(failure: &PremanError, names: &str) {
    let text = diagnostic(failure);
    assert!(text.contains(names), "{text}");
    assert!(text.contains("auth"), "{text}");
    assert!(
        !text.contains("first-secret") && !text.contains("second-secret"),
        "{text}"
    );
}

fn parsed_collection(auth: Value) -> Result<Yaml, PremanError> {
    let detail = Yaml::from_json(&json!({"name": "Collection", "auth": [auth]}));
    parse_response(&CLOUD_COLLECTION, &detail, "collection-id")
}

fn js(value: &Yaml) -> Value {
    value.to_json(&support::number)
}

#[test]
fn given_collection_auth_arrays_when_parsed_then_planned_then_validation_keeps_arrays_and_writing_selects_first()
 {
    let parsed = parsed_collection(profile()).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(js(&parsed)["auth"], json!([profile()]));
    let again = parse_response(&CLOUD_COLLECTION, &parsed, "collection-id")
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(js(&again), js(&parsed));
    let mut input = source(None, "collection", "grpc-request");
    input["collections"][0]["detail"] = js(&parsed);
    let plan = plan(&input).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        written(&plan, |p| p == COLLECTION_DEFINITION)["auth"],
        profile()
    );
}

#[test]
fn given_object_auth_with_map_credentials_when_planned_then_the_existing_object_shape_is_unchanged()
{
    let auth = json!({"type": "bearer", "credentials": {"token": "secret"}, "custom": true});
    let plan = plan(&source(Some(auth.clone()), "request", "http-request"))
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(request_auth(&plan), Some(auth));
}

#[test]
fn given_group_auth_arrays_when_planned_then_only_the_first_array_entry_is_written() {
    let discarded = json!({"type": "basic", "credentials": {"password": "discarded-secret"}});
    for level in ["collection", "folder"] {
        for kind in ["grpc-request", "http-request"] {
            for (auth, expected) in [
                (None, None),
                (Some(json!([])), None),
                (Some(json!([profile()])), Some(profile())),
                (Some(json!([profile(), discarded])), Some(profile())),
            ] {
                let plan = plan(&source(auth, level, kind)).unwrap_or_else(|e| panic!("{e:?}"));
                let path = if level == "collection" {
                    COLLECTION_DEFINITION
                } else {
                    FOLDER_DEFINITION
                };
                assert_eq!(
                    written(&plan, |p| p == path).get("auth").cloned(),
                    expected,
                    "{level} {kind}"
                );
            }
        }
    }
}

#[test]
fn given_object_group_auth_when_planned_then_it_is_rejected_without_secrets() {
    for level in ["collection", "folder"] {
        for kind in ["grpc-request", "http-request"] {
            let Err(failure) = plan(&source(Some(profile()), level, kind)) else {
                panic!("collection and folder auth must be arrays");
            };
            assert_secret_free(
                &failure,
                if level == "collection" {
                    "collection-id"
                } else {
                    "Collection/Outer"
                },
            );
        }
    }
}

#[test]
fn given_request_auth_when_planned_then_objects_are_preserved_and_arrays_are_rejected() {
    for kind in ["http-request", "grpc-request"] {
        for auth in [None, Some(profile())] {
            let plan =
                plan(&source(auth.clone(), "request", kind)).unwrap_or_else(|e| panic!("{e:?}"));
            assert_eq!(request_auth(&plan), auth, "{kind}");
        }
        for auth in [json!([]), json!([profile()]), json!([profile(), profile()])] {
            let Err(failure) = plan(&source(Some(auth), "request", kind)) else {
                panic!("request auth must remain an object");
            };
            assert_secret_free(&failure, "Collection/Outer/Inner/Request");
        }
    }
}

#[test]
fn given_null_auth_at_any_level_when_planned_then_it_is_written_as_no_auth() {
    for level in ["collection", "folder", "request"] {
        for kind in ["grpc-request", "http-request"] {
            let plan =
                plan(&source(Some(Value::Null), level, kind)).unwrap_or_else(|e| panic!("{e:?}"));
            for path in [COLLECTION_DEFINITION, FOLDER_DEFINITION] {
                assert_eq!(written(&plan, |p| p == path).get("auth"), None, "{level}");
            }
            assert_eq!(request_auth(&plan), None, "{level} {kind}");
        }
    }
}

#[test]
fn given_a_collection_with_null_optional_fields_when_parsed_then_they_read_as_absent() {
    let detail = Yaml::from_json(&json!({
        "name": "Collection",
        "description": null,
        "auth": null,
        "scripts": null,
        "variables": null,
        "items": null,
        "unmodelled": null,
    }));
    let parsed = parse_response(&CLOUD_COLLECTION, &detail, "collection-id")
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        js(&parsed),
        json!({"name": "Collection", "items": [], "unmodelled": null})
    );
}

#[test]
fn given_a_required_field_that_is_null_when_parsed_then_it_still_fails() {
    let detail = Yaml::from_json(&json!({"name": null, "auth": null}));
    let Err(failure) = parse_response(&CLOUD_COLLECTION, &detail, "collection-id") else {
        panic!("a collection needs a name");
    };
    assert_eq!(
        failure.details,
        [
            "name: Expected string, received null",
            "this is an undocumented Postman API; it may have changed"
        ]
    );
}

#[test]
fn given_nulls_at_every_level_when_applied_and_loaded_then_the_workspace_loads() {
    for kind in ["grpc-request", "http-request"] {
        let mut tree = source(Some(Value::Null), "collection", kind);
        tree["collections"][0]["detail"] = json!({"name": "Collection", "description": null, "auth": null, "scripts": null, "variables": null});
        let outer = &mut tree["collections"][0]["items"][0];
        let null_credentials = json!({"type": "bearer", "credentials": null});
        outer["detail"] = json!({
            "name": "Outer",
            "auth": [null_credentials],
            "scripts": [{"type": "beforeInvoke", "language": null, "code": "pm.test('ok');"}],
            "variables": [{"key": "empty", "value": null, "enabled": null}],
        });
        let request = &mut outer["children"][0]["children"][0]["detail"];
        for key in ["description", "auth", "settings", "scripts"] {
            request[key] = Value::Null;
        }
        if kind == "grpc-request" {
            request["message"] = json!({"content": null});
        } else {
            request["body"] = json!({"type": null, "content": null});
        }
        let plan = plan(&tree).unwrap_or_else(|e| panic!("{kind}: {e:?}"));
        let temporary = TempDir::new("nulls");
        let target = temporary.join("workspace");
        apply_plan(&target, &plan, &NoProgress).unwrap_or_else(|e| panic!("{e:?}"));

        let workspace = require_workspace(&target).unwrap_or_else(|e| panic!("{e}"));
        let entries = list_requests(&workspace).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        let folder_auth = entry.ancestors[1]
            .auth
            .as_ref()
            .map(|a| a.to_json(&js::number));
        assert_eq!(folder_auth, Some(json!({"type": "bearer"})));
        let folder = written(&plan, |p| p == FOLDER_DEFINITION);
        assert_eq!(
            folder["scripts"],
            json!([{"type": "beforeInvoke", "code": "pm.test('ok');"}])
        );
        assert_eq!(
            folder["variables"],
            json!([{"key": "empty", "value": null}])
        );
        let loaded = parse_request_file(entry).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let request = loaded.request.to_json(&js::number);
        for key in ["description", "auth", "settings", "scripts"] {
            assert_eq!(request.get(key), None, "{kind} {key}");
        }
    }
}

#[test]
fn given_single_profiles_without_identity_when_planned_then_runtime_credential_shapes_and_unknown_fields_survive()
 {
    let values = json!({
        "username": "user",
        "password": "secret",
        "enabled": true,
        "count": 2,
        "empty": null,
        "nested": {"custom": [true, "value"]},
    });
    let list: Vec<Value> = values
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| json!({"key": key, "value": value, "custom": {"retained": true}}))
        .collect();
    for auth in [
        json!({"type": "noauth"}),
        json!({"type": "basic", "credentials": values, "custom": {"nested": true}, "id": 123}),
        json!({"type": "basic", "credentials": list, "custom": {"nested": true}}),
    ] {
        let parsed = parsed_collection(auth.clone()).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(js(&parsed)["auth"], json!([auth]));
        for kind in ["http-request", "grpc-request"] {
            let plan = plan(&source(Some(auth.clone()), "request", kind))
                .unwrap_or_else(|e| panic!("{e:?}"));
            assert_eq!(request_auth(&plan), Some(auth.clone()));
        }
    }
}

#[test]
fn given_an_invalid_single_profile_when_parsed_then_its_field_path_is_reported_without_values() {
    for kind in [json!({"secret": "hidden"}), json!(123)] {
        let mut auth = profile();
        auth["type"] = kind;
        let Err(failure) = parsed_collection(auth) else {
            panic!("invalid profiles must fail validation");
        };
        let text = diagnostic(&failure);
        assert!(
            text.contains("auth.0.type") && text.contains("collection-id"),
            "{text}"
        );
        assert!(!text.contains("hidden"), "{text}");
    }
}

#[test]
fn given_nested_grpc_with_metadata_when_applied_and_loaded_then_runtime_fields_survive() {
    let list = json!([
        {"key": "x-token", "value": "first", "disabled": true, "custom": true},
        {"key": "x-token", "value": "second"},
    ]);
    for metadata in [json!({"x-token": "value", "x-count": 2}), list] {
        let mut tree = source(Some(json!([profile()])), "collection", "grpc-request");
        let original =
            tree["collections"][0]["items"][0]["children"][0]["children"][0]["detail"].clone();
        let message = json!({"content": "{\n  \"amount\": \"{{amount}}\", \"note\": \"unchanged\"\n}", "custom": true});
        let mut request = original.clone();
        request["message"] = message.clone();
        request["metadata"] = metadata.clone();
        request["auth"] = profile();
        request["scripts"] = scripts();
        let outer = &mut tree["collections"][0]["items"][0];
        outer["detail"] = json!({"name": "Outer", "auth": [profile()], "scripts": scripts()});
        outer["children"][0]["children"][0]["detail"] = request;
        let plan = plan(&tree).unwrap_or_else(|e| panic!("{e:?}"));
        let temporary = TempDir::new("auth");
        let target = temporary.join("workspace");
        apply_plan(&target, &plan, &NoProgress).unwrap_or_else(|e| panic!("{e:?}"));

        let workspace = require_workspace(&target).unwrap_or_else(|e| panic!("{e}"));
        let entries = list_requests(&workspace).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        let auth = |level: usize| {
            entry.ancestors[level]
                .auth
                .as_ref()
                .map(|a| a.to_json(&js::number))
        };
        assert_eq!(entry.folders, ["Outer", "Inner"]);
        assert_eq!(auth(0), Some(profile()));
        assert_eq!(auth(1), Some(profile()));
        let folder_scripts = entry.ancestors[1]
            .scripts
            .iter()
            .map(|s| s.to_json(&js::number));
        assert_eq!(Value::Array(folder_scripts.collect()), scripts());
        let loaded = parse_request_file(entry).unwrap_or_else(|e| panic!("{e}"));
        let request = &loaded.request.to_json(&js::number);
        assert_eq!(request["message"], message);
        assert_eq!(request["metadata"], metadata);
        assert_eq!(request["auth"], profile());
        assert_eq!(request["scripts"], scripts());
        assert_eq!(request["methodDescriptor"], original["methodDescriptor"]);
        assert_eq!(request["schema"], original["schema"]);
    }
}

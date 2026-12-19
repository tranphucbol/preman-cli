//! A schema built from the `FileDescriptorProto`s server reflection answers with.

use std::path::PathBuf;

use preman_protobuf::{Schema, load_proto_file};
use prost_reflect::prost::Message;
use prost_reflect::prost_types::field_descriptor_proto::{Label, Type};
use prost_reflect::prost_types::{
    DescriptorProto, FieldDescriptorProto, FileDescriptorProto, MethodDescriptorProto,
    ServiceDescriptorProto,
};

fn proto_root() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/ws/src/main/proto")
        .to_string_lossy()
        .into_owned()
}

/// Every file `main` pulled in, as reflection sends them: one serialized proto each.
fn served(main: &str) -> Vec<FileDescriptorProto> {
    let root = proto_root();
    let schema =
        load_proto_file(&format!("{root}/{main}"), std::slice::from_ref(&root)).expect("loads");
    schema.pool().file_descriptor_protos().cloned().collect()
}

fn encoded(files: &[FileDescriptorProto]) -> Vec<Vec<u8>> {
    files.iter().map(Message::encode_to_vec).collect()
}

#[test]
fn given_files_with_the_dependency_last_when_read_then_every_method_resolves() {
    let mut files = served("echo/echo.proto");
    files.reverse();
    assert_eq!(files.last().map(|f| f.name()), Some("echo/common.proto"));

    let schema = Schema::from_file_descriptor_protos(encoded(&files)).expect("reads");

    assert_eq!(
        schema.list_methods(),
        ["test.echo.EchoService.Echo", "test.echo.EchoService.Ping"]
    );
    assert!(!schema.is_proto_file());
}

#[test]
fn given_a_bundled_google_import_left_out_when_read_then_the_bundled_copy_fills_it() {
    let file = FileDescriptorProto {
        name: Some("wrapped.proto".into()),
        package: Some("wrapped".into()),
        dependency: vec!["google/protobuf/wrappers.proto".into()],
        message_type: vec![DescriptorProto {
            name: Some("Wrapped".into()),
            field: vec![FieldDescriptorProto {
                name: Some("value".into()),
                number: Some(1),
                label: Some(Label::Optional.into()),
                r#type: Some(Type::Message.into()),
                type_name: Some(".google.protobuf.StringValue".into()),
                json_name: Some("value".into()),
                ..Default::default()
            }],
            ..Default::default()
        }],
        syntax: Some("proto3".into()),
        ..Default::default()
    };

    let schema = Schema::from_file_descriptor_protos(encoded(&[file])).expect("reads");

    assert!(
        schema
            .pool()
            .get_message_by_name("google.protobuf.StringValue")
            .is_some()
    );
}

fn field(name: &str, number: i32, r#type: Type, type_name: Option<&str>) -> FieldDescriptorProto {
    FieldDescriptorProto {
        name: Some(name.into()),
        number: Some(number),
        label: Some(Label::Optional.into()),
        r#type: Some(r#type.into()),
        type_name: type_name.map(Into::into),
        json_name: Some(name.into()),
        ..Default::default()
    }
}

#[test]
fn given_a_reflected_schema_then_an_any_body_resolves_its_type_url() {
    let file = FileDescriptorProto {
        name: Some("packed.proto".into()),
        package: Some("packed".into()),
        dependency: vec!["google/protobuf/any.proto".into()],
        message_type: vec![
            DescriptorProto {
                name: Some("Envelope".into()),
                field: vec![field(
                    "payload",
                    1,
                    Type::Message,
                    Some(".google.protobuf.Any"),
                )],
                ..Default::default()
            },
            DescriptorProto {
                name: Some("Inner".into()),
                field: vec![field("note", 1, Type::String, None)],
                ..Default::default()
            },
        ],
        service: vec![ServiceDescriptorProto {
            name: Some("Packer".into()),
            method: vec![MethodDescriptorProto {
                name: Some("Pack".into()),
                input_type: Some(".packed.Envelope".into()),
                output_type: Some(".packed.Envelope".into()),
                ..Default::default()
            }],
            ..Default::default()
        }],
        syntax: Some("proto3".into()),
        ..Default::default()
    };
    let schema = Schema::from_file_descriptor_protos(encoded(&[file])).expect("reads");
    let service = schema.service("packed.Packer").expect("the service");
    let method = schema.method(&service, "Pack").expect("the method");
    let body = serde_json::json!({
        "payload": { "@type": "type.googleapis.com/packed.Inner", "note": "hi" }
    });

    let back = method
        .deserialize(&method.serialize(&body).expect("serializes"))
        .expect("deserializes");

    assert_eq!(
        back,
        serde_json::json!({
            "payload": { "type_url": "type.googleapis.com/packed.Inner", "value": "CgJoaQ==" }
        })
    );
}

#[test]
fn given_bytes_that_are_not_a_file_descriptor_then_the_decode_error_is_returned() {
    let error = Schema::from_file_descriptor_protos(vec![vec![0xff, 0xff, 0xff]]).unwrap_err();

    assert!(!error.is_empty());
}

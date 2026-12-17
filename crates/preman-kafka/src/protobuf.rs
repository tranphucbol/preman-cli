//! A protobuf value: JSON written in the file, encoded as one message type of a `.proto`, the way
//! a gRPC request body is.

use preman_protobuf::Schema;
use prost_reflect::MessageDescriptor;
use serde_json::Value;

/// The bytes of `value` as `message` (a full name such as `shop.v1.Order`).
pub fn encode_message(schema: &Schema, message: &str, value: &Value) -> Result<Vec<u8>, String> {
    let descriptor = find_message(schema, message)?;
    preman_protobuf::serialize(&descriptor, value, schema.is_proto_file())
}

/// `bytes` read as `message`, as the JSON a gRPC response body would show.
pub fn decode_message(schema: &Schema, message: &str, bytes: &[u8]) -> Result<Value, String> {
    let descriptor = find_message(schema, message)?;
    preman_protobuf::deserialize(&descriptor, bytes, schema.is_proto_file())
}

fn find_message(schema: &Schema, message: &str) -> Result<MessageDescriptor, String> {
    let trimmed = message.trim_start_matches('.');
    let descriptor = schema.pool().get_message_by_name(trimmed).ok_or_else(|| {
        let mut known: Vec<String> = schema
            .pool()
            .all_messages()
            .map(|candidate| candidate.full_name().to_owned())
            .filter(|name| !name.starts_with("google.protobuf."))
            .collect();
        known.sort();
        format!(
            "message type \"{message}\" is not in the .proto; it has {}",
            if known.is_empty() {
                "no message types".to_owned()
            } else {
                known.join(", ")
            }
        )
    })?;
    Ok(descriptor)
}

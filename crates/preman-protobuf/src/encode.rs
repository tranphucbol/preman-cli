//! protobufjs `Type.fromObject` then `Type.encode`, as proto-loader's serializer runs them:
//! the plain object a request body parsed to, as the bytes grpc-js puts on the wire.
//!
//! Two phases, as in protobufjs: the conversion decides which fields are set and to what
//! (and throws in field declaration order), the writer writes them by field number.

use prost_reflect::{
    EnumDescriptor, EnumValueDescriptor, FieldDescriptor, Kind, MessageDescriptor,
};
use serde_json::Value;

use crate::jsval::{as_number, is_object, to_int32, to_js_string, to_number, to_uint32, truthy};
use crate::lookup::{Found, lookup_from_any};
use crate::schema::{field_key, field_path, packed};
use crate::{base64, long};

const RECURSION_LIMIT: usize = 100;
const ANY: &str = "google.protobuf.Any";
const TYPE_KEY: &str = "@type";
const LENGTH: &str = "length";

const WIRE_VARINT: u32 = 0;
const WIRE_FIXED64: u32 = 1;
const WIRE_LEN: u32 = 2;
const WIRE_START_GROUP: u32 = 3;
const WIRE_END_GROUP: u32 = 4;
const WIRE_FIXED32: u32 = 5;

/// A converted field value, as protobufjs keeps it on the message instance.
#[derive(Debug, Clone)]
enum Conv {
    Num(f64),
    Long(u64),
    Bytes(Vec<u8>),
    Str(String),
    Bool(bool),
    Msg(Msg),
}

#[derive(Debug, Clone)]
enum Slot {
    One(Conv),
    /// `None` is a hole the conversion left (a `bytes` element it could not take).
    Many(Vec<Option<Conv>>),
    Map(Vec<(String, Conv)>),
}

#[derive(Debug, Clone)]
struct Msg {
    fields: Vec<(FieldDescriptor, Slot)>,
}

/// proto-loader's `serialize(arg)`; `Err` is the message grpc-js wraps as
/// `Request message serialization failure: ...`.
/// `proto_file`: the schema came from a `.proto` (see [`crate::schema::field_key`]).
pub fn serialize(
    desc: &MessageDescriptor,
    value: &Value,
    proto_file: bool,
) -> Result<Vec<u8>, String> {
    if matches!(value, Value::Array(_)) {
        return Err(format!(
            "Failed to serialize message: expected object with {} structure, got array instead",
            desc.name()
        ));
    }
    let msg = from_object(desc, value, 0, proto_file)?;
    encode(&msg)
}

/// Fields in declaration order, which is the order protobufjs converts and throws in.
/// Enum values in declaration order (prost-reflect sorts them by number).
pub(crate) fn declared_values(e: &EnumDescriptor) -> Vec<EnumValueDescriptor> {
    e.enum_descriptor_proto()
        .value
        .iter()
        .filter_map(|v| e.get_value_by_name(v.name()))
        .collect()
}

pub(crate) fn declared_fields(desc: &MessageDescriptor) -> Vec<FieldDescriptor> {
    desc.descriptor_proto()
        .field
        .iter()
        .filter_map(|f| desc.get_field_by_name(f.name()))
        .collect()
}

/// `d[key]` on a JSON value.
fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) if as_number(value).is_none() => map.get(key),
        Value::Array(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    }
}

fn length(value: &Value) -> Option<f64> {
    match value {
        Value::Array(items) => Some(items.len() as f64),
        Value::String(s) => Some(s.encode_utf16().count() as f64),
        _ => get(value, LENGTH).map(to_number),
    }
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Object(map) => map.keys().cloned().collect(),
        Value::Array(items) => (0..items.len()).map(|i| i.to_string()).collect(),
        _ => Vec::new(),
    }
}

fn object_expected(name: &str) -> String {
    format!(".{name}: object expected")
}

fn from_object(desc: &MessageDescriptor, d: &Value, n: usize, pf: bool) -> Result<Msg, String> {
    if desc.full_name() == ANY
        && let Some(msg) = any_from_object(desc, d, n, pf)?
    {
        return Ok(msg);
    }
    let fields = declared_fields(desc);
    if fields.is_empty() {
        return Ok(Msg { fields: Vec::new() });
    }
    from_fields(desc, fields, d, n, pf)
}

/// The generated converter of a type with fields; [`from_object`] less the `Any` wrapper.
fn from_fields(
    desc: &MessageDescriptor,
    fields: Vec<FieldDescriptor>,
    d: &Value,
    n: usize,
    pf: bool,
) -> Result<Msg, String> {
    if !is_object(d) {
        return Err(object_expected(desc.full_name()));
    }
    if n > RECURSION_LIMIT {
        return Err("maximum nesting depth exceeded".to_string());
    }
    let mut out = Vec::new();
    for field in fields {
        let value = get(d, &field_key(&field, pf));
        let slot = if field.is_map() {
            match value.filter(|v| truthy(v)) {
                Some(v) => Some(map_slot(&field, v, n, pf)?),
                None => None,
            }
        } else if field.is_list() {
            match value.filter(|v| truthy(v)) {
                Some(Value::Array(items)) => Some(list_slot(&field, items, n, pf)?),
                Some(_) => return Err(format!(".{}: array expected", field_path(&field, pf))),
                None => None,
            }
        } else if let Kind::Enum(e) = field.kind() {
            value.and_then(|v| enum_value(&e, v, false)).map(Slot::One)
        } else {
            match value.filter(|v| !v.is_null()) {
                Some(v) => partial(&field, &field.kind(), v, n, pf)?.map(Slot::One),
                None => None,
            }
        };
        if let Some(slot) = slot {
            out.push((field, slot));
        }
    }
    Ok(Msg { fields: out })
}

fn map_slot(field: &FieldDescriptor, v: &Value, n: usize, pf: bool) -> Result<Slot, String> {
    if !is_object(v) {
        return Err(object_expected(&field_path(field, pf)));
    }
    let kind = map_value_kind(field);
    let mut entries = Vec::new();
    for key in keys(v) {
        let item = get(v, &key).unwrap_or(&Value::Null);
        let converted = match &kind {
            Kind::Enum(e) => enum_value(e, item, false),
            other => partial(field, other, item, n, pf)?,
        };
        if let Some(c) = converted {
            entries.push((key, c));
        }
    }
    Ok(Slot::Map(entries))
}

fn list_slot(field: &FieldDescriptor, items: &[Value], n: usize, pf: bool) -> Result<Slot, String> {
    let kind = field.kind();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(match &kind {
            Kind::Enum(e) => enum_value(e, item, true),
            other => partial(field, other, item, n, pf)?,
        });
    }
    while matches!(out.last(), Some(None)) {
        out.pop();
    }
    Ok(Slot::Many(out))
}

fn map_value_kind(field: &FieldDescriptor) -> Kind {
    match field.kind() {
        Kind::Message(entry) => entry.map_entry_value_field().kind(),
        other => other,
    }
}

fn map_key_kind(field: &FieldDescriptor) -> Kind {
    match field.kind() {
        Kind::Message(entry) => entry.map_entry_key_field().kind(),
        other => other,
    }
}

/// The generated `switch(d)`: a name or a declared number, else a number as is, else
/// (only for repeated fields, to leave no hole) the first value.
fn enum_value(e: &EnumDescriptor, d: &Value, repeated: bool) -> Option<Conv> {
    let number = as_number(d);
    let hit = declared_values(e).into_iter().find(|v| match d {
        Value::String(s) => v.name() == s,
        _ => number.is_some_and(|n| f64::from(v.number()) == n),
    });
    if let Some(v) = hit {
        return Some(Conv::Num(f64::from(v.number())));
    }
    if let Some(n) = number {
        return Some(Conv::Num(n));
    }
    if repeated {
        return declared_values(e)
            .first()
            .map(|v| Conv::Num(f64::from(v.number())));
    }
    None
}

/// `genValuePartial_fromObject` for every kind but enums.
fn partial(
    field: &FieldDescriptor,
    kind: &Kind,
    d: &Value,
    n: usize,
    pf: bool,
) -> Result<Option<Conv>, String> {
    Ok(Some(match kind {
        Kind::Message(m) => {
            if !is_object(d) {
                return Err(object_expected(&field_path(field, pf)));
            }
            Conv::Msg(from_object(m, d, n + 1, pf)?)
        }
        Kind::Double | Kind::Float => Conv::Num(to_number(d)),
        Kind::Uint32 | Kind::Fixed32 => Conv::Num(f64::from(to_uint32(to_number(d)))),
        Kind::Int32 | Kind::Sint32 | Kind::Sfixed32 => Conv::Num(f64::from(to_int32(to_number(d)))),
        Kind::Uint64 | Kind::Fixed64 => Conv::Long(long_from_value(d, true)?),
        Kind::Int64 | Kind::Sint64 | Kind::Sfixed64 => Conv::Long(long_from_value(d, false)?),
        Kind::Bytes => match bytes_from_value(d)? {
            Some(b) => Conv::Bytes(b),
            None => return Ok(None),
        },
        Kind::String => Conv::Str(to_js_string(d)),
        Kind::Bool => Conv::Bool(truthy(d)),
        Kind::Enum(e) => return Ok(enum_value(e, d, false)),
    }))
}

/// `Long.fromValue(d, unsigned)`.
fn long_from_value(d: &Value, unsigned: bool) -> Result<u64, String> {
    if let Some(n) = as_number(d) {
        return Ok(long::from_number(n, unsigned));
    }
    match d {
        Value::String(s) => long::from_string(s, unsigned),
        Value::Null => Err("Cannot read properties of null (reading 'low')".to_string()),
        _ => {
            let part = |key| get(d, key).map_or(0, |v| to_int32(to_number(v)) as u32);
            Ok((u64::from(part("high")) << 32) | u64::from(part("low")))
        }
    }
}

/// A string through protobufjs' base64, anything with a `length` as an array of bytes.
fn bytes_from_value(d: &Value) -> Result<Option<Vec<u8>>, String> {
    if let Value::String(s) = d {
        return base64::pbjs_decode(s).map(Some);
    }
    if d.is_null() {
        return Err("Cannot read properties of null (reading 'length')".to_string());
    }
    if as_number(d).is_some() || matches!(d, Value::Bool(_)) {
        return Ok(None);
    }
    match length(d) {
        Some(len) if len >= 0.0 => {
            let count = to_uint32(len) as usize;
            Ok(Some(
                (0..count)
                    .map(|i| {
                        let item = get(d, &i.to_string());
                        item.map_or(0, |v| to_uint32(to_number(v)) as u8)
                    })
                    .collect(),
            ))
        }
        _ => Ok(None),
    }
}

/// protobufjs' `google.protobuf.Any` wrapper: an object naming its type in `@type` is packed.
fn any_from_object(
    desc: &MessageDescriptor,
    d: &Value,
    n: usize,
    pf: bool,
) -> Result<Option<Msg>, String> {
    let Some(type_value) = get(d, TYPE_KEY).filter(|v| matches!(d, Value::Object(_)) && truthy(v))
    else {
        return Ok(None);
    };
    let type_url = match type_value {
        Value::String(s) => s.clone(),
        Value::Array(_) => return Err("object.@type.substring is not a function".to_string()),
        _ => return Err("object.@type.lastIndexOf is not a function".to_string()),
    };
    let name = type_url.rsplit('/').next().unwrap_or_default();
    // `lookup("")` answers the wrapper's own receiver, whose `fromObject` is the plain
    // converter; a lookup that finds `Any` itself finds the wrapper again, forever.
    let value = if name.is_empty() {
        encode(&from_fields(desc, declared_fields(desc), d, n + 1, pf)?)?
    } else {
        match lookup_from_any(desc.parent_pool(), name) {
            Found::Message(inner) if inner.full_name() == ANY => {
                return Err("Maximum call stack size exceeded".to_string());
            }
            Found::Message(inner) => encode(&from_object(&inner, d, n + 1, pf)?)?,
            Found::Other => return Err("type.fromObject is not a function".to_string()),
            Found::Nothing => return Ok(None),
        }
    };
    let mut url = type_url.strip_prefix('.').unwrap_or(&type_url).to_string();
    if !url.contains('/') {
        url.insert(0, '/');
    }
    let mut fields = Vec::new();
    if let Some(f) = desc.get_field_by_name("type_url") {
        fields.push((f, Slot::One(Conv::Str(url))));
    }
    if let Some(f) = desc.get_field_by_name("value") {
        fields.push((f, Slot::One(Conv::Bytes(value))));
    }
    Ok(Some(Msg { fields }))
}

fn encode(msg: &Msg) -> Result<Vec<u8>, String> {
    let mut sorted: Vec<&(FieldDescriptor, Slot)> = msg.fields.iter().collect();
    sorted.sort_by_key(|(f, _)| f.number());
    let mut w = Vec::new();
    for (field, slot) in sorted {
        let id = field.number();
        match slot {
            Slot::One(c) => write_field(&mut w, field, &field.kind(), id, c)?,
            Slot::Many(items) if items.is_empty() => {}
            Slot::Many(items) => {
                let kind = field.kind();
                if packed(field) && packable(&kind) {
                    let mut inner = Vec::new();
                    for item in items {
                        write_value(
                            &mut inner,
                            &kind,
                            item.as_ref().ok_or_else(undefined_length)?,
                        )?;
                    }
                    tag(&mut w, id, WIRE_LEN);
                    delimited(&mut w, &inner);
                } else {
                    for item in items {
                        let c = item.as_ref().ok_or_else(undefined_length)?;
                        write_field(&mut w, field, &kind, id, c)?;
                    }
                }
            }
            Slot::Map(entries) => {
                let key_kind = map_key_kind(field);
                let value_kind = map_value_kind(field);
                for (key, value) in entries {
                    let mut entry = Vec::new();
                    tag(&mut entry, 1, wire_type(&key_kind));
                    write_map_key(&mut entry, &key_kind, key)?;
                    match value {
                        Conv::Msg(m) => {
                            tag(&mut entry, 2, WIRE_LEN);
                            delimited(&mut entry, &encode(m)?);
                        }
                        other => {
                            tag(&mut entry, 2, wire_type(&value_kind));
                            write_value(&mut entry, &value_kind, other)?;
                        }
                    }
                    tag(&mut w, id, WIRE_LEN);
                    delimited(&mut w, &entry);
                }
            }
        }
    }
    Ok(w)
}

fn undefined_length() -> String {
    "Cannot read properties of undefined (reading 'length')".to_string()
}

fn write_field(
    w: &mut Vec<u8>,
    field: &FieldDescriptor,
    kind: &Kind,
    id: u32,
    c: &Conv,
) -> Result<(), String> {
    match c {
        Conv::Msg(m) if field.is_group() => {
            tag(w, id, WIRE_START_GROUP);
            w.extend(encode(m)?);
            tag(w, id, WIRE_END_GROUP);
        }
        Conv::Msg(m) => {
            tag(w, id, WIRE_LEN);
            delimited(w, &encode(m)?);
        }
        other => {
            tag(w, id, wire_type(kind));
            write_value(w, kind, other)?;
        }
    }
    Ok(())
}

fn packable(kind: &Kind) -> bool {
    !matches!(kind, Kind::String | Kind::Bytes | Kind::Message(_))
}

fn wire_type(kind: &Kind) -> u32 {
    match kind {
        Kind::Double | Kind::Fixed64 | Kind::Sfixed64 => WIRE_FIXED64,
        Kind::Float | Kind::Fixed32 | Kind::Sfixed32 => WIRE_FIXED32,
        Kind::String | Kind::Bytes | Kind::Message(_) => WIRE_LEN,
        _ => WIRE_VARINT,
    }
}

fn tag(w: &mut Vec<u8>, id: u32, wire: u32) {
    varint(w, u64::from((id << 3) | wire));
}

fn varint(w: &mut Vec<u8>, mut v: u64) {
    while v > 0x7f {
        w.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    w.push(v as u8);
}

fn delimited(w: &mut Vec<u8>, bytes: &[u8]) {
    varint(w, bytes.len() as u64);
    w.extend_from_slice(bytes);
}

/// `Writer.int32`: a negative number as ten bytes, the rest as `uint32`.
fn write_int32(w: &mut Vec<u8>, n: f64) {
    if n < 0.0 {
        varint(w, long::bits_from_number(n));
    } else {
        varint(w, u64::from(to_uint32(n)));
    }
}

fn write_value(w: &mut Vec<u8>, kind: &Kind, c: &Conv) -> Result<(), String> {
    match (kind, c) {
        (Kind::Enum(_) | Kind::Int32, Conv::Num(n)) => write_int32(w, *n),
        (Kind::Uint32, Conv::Num(n)) => varint(w, u64::from(to_uint32(*n))),
        (Kind::Sint32, Conv::Num(n)) => {
            let v = to_int32(*n);
            varint(w, u64::from(((v << 1) ^ (v >> 31)) as u32));
        }
        (Kind::Fixed32 | Kind::Sfixed32, Conv::Num(n)) => {
            w.extend_from_slice(&to_uint32(*n).to_le_bytes());
        }
        (Kind::Float, Conv::Num(n)) => w.extend_from_slice(&(*n as f32).to_le_bytes()),
        (Kind::Double, Conv::Num(n)) => w.extend_from_slice(&n.to_le_bytes()),
        (Kind::Sint64, Conv::Long(bits)) => varint(w, long::zigzag(*bits)),
        (Kind::Fixed64 | Kind::Sfixed64, Conv::Long(bits)) => {
            w.extend_from_slice(&bits.to_le_bytes());
        }
        (_, Conv::Long(bits)) => varint(w, *bits),
        (_, Conv::Bool(b)) => w.push(u8::from(*b)),
        (_, Conv::Str(s)) => delimited(w, s.as_bytes()),
        (_, Conv::Bytes(b)) => delimited(w, b),
        (_, Conv::Msg(m)) => delimited(w, &encode(m)?),
        (_, Conv::Num(n)) => varint(w, u64::from(to_uint32(*n))),
    }
    Ok(())
}

/// Map keys reach the writer as the object's string keys.
fn write_map_key(w: &mut Vec<u8>, kind: &Kind, key: &str) -> Result<(), String> {
    let number = || crate::jsval::string_to_number(key);
    match kind {
        Kind::Int32 => write_int32(w, number()),
        Kind::Uint32 => varint(w, u64::from(to_uint32(number()))),
        Kind::Sint32 => write_value(w, kind, &Conv::Num(number()))?,
        Kind::Fixed32 | Kind::Sfixed32 => w.extend_from_slice(&to_uint32(number()).to_le_bytes()),
        Kind::Int64 | Kind::Uint64 | Kind::Sint64 | Kind::Fixed64 | Kind::Sfixed64 => {
            let bits = long::from_string(key, false)?;
            write_value(w, kind, &Conv::Long(bits))?;
        }
        Kind::Bool => w.push(u8::from(!key.is_empty())),
        _ => delimited(w, key.as_bytes()),
    }
    Ok(())
}

#[cfg(test)]
#[expect(
    non_snake_case,
    reason = "tests are named givenX_whenY_thenZ (AGENTS.md)"
)]
mod tests {
    use super::*;
    use crate::schema::load_descriptor_set;
    use prost_reflect::DescriptorPool;

    fn echo() -> MessageDescriptor {
        let root = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/ws/src/main/proto"
        );
        let schema =
            crate::schema::load_proto_file(&format!("{root}/echo/echo.proto"), &[root.to_string()])
                .unwrap_or_else(|e| panic!("{e}"));
        schema
            .pool()
            .get_message_by_name("test.echo.EchoRequest")
            .unwrap_or_else(|| panic!("no EchoRequest"))
    }

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn givenEchoRequest_whenSerialized_thenFieldsByNumberWithExplicitZeros() {
        let bytes = serialize(
            &echo(),
            &json(r#"{"mode":"SUCCEED","amount":"0","text":"hi"}"#),
            true,
        );
        assert_eq!(bytes, Ok(vec![0x0a, 2, b'h', b'i', 0x10, 0, 0x20, 1]));
    }

    #[test]
    fn givenWrongShapes_whenSerialized_thenProtobufjsMessages() {
        let desc = echo();
        assert_eq!(
            serialize(&desc, &json("[]"), true),
            Err("Failed to serialize message: expected object with EchoRequest structure, got array instead".into())
        );
        assert_eq!(
            serialize(&desc, &json("1"), true),
            Err(".test.echo.EchoRequest: object expected".into())
        );
        assert_eq!(
            serialize(&desc, &json(r#"{"amount":"1-2"}"#), true),
            Err("interior hyphen".into())
        );
        assert_eq!(
            serialize(&desc, &json(r#"{"mode":-1}"#), true),
            Ok(vec![
                0x20, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1
            ])
        );
        assert_eq!(
            serialize(&desc, &json(r#"{"mode":"NOPE","text":7}"#), true),
            Ok(vec![0x0a, 1, b'7'])
        );
    }

    #[test]
    fn givenEmptySet_whenLoaded_thenNoServices() {
        let schema = load_descriptor_set(&[]).unwrap_or_else(|e| panic!("{e}"));
        assert!(schema.list_methods().is_empty());
        let _ = DescriptorPool::global();
    }
}

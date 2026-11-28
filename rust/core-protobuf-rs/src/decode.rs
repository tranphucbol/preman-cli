//! protobufjs `Type.decode` then `Type.toObject` with proto-loader's options (`keepCase`,
//! longs and enums as strings, bytes as base64, no defaults, oneofs): the response bytes as
//! the plain object grpc-js hands back. A port of `reader.js` and the generated decoder,
//! quirks included: reads run past the end of the buffer the way JS reads `undefined`.

use std::collections::HashMap;

use prost_reflect::{FieldDescriptor, Kind, MessageDescriptor};
use serde_json::{Map, Value};

use crate::encode::declared_values;
use crate::jsval::{js_number, js_order, number_to_string};
use crate::schema::field_key;
use crate::{base64, long};

const RECURSION_LIMIT: usize = 100;

#[derive(Debug, Clone)]
enum DVal {
    Num(f64),
    Long(u64, bool),
    Str(String),
    Bytes(Vec<u8>),
    Bool(bool),
    /// `None` is the `null` a map entry without a value leaves.
    Msg(Option<DMsg>),
}

#[derive(Debug, Clone)]
enum DSlot {
    One(DVal),
    Many(Vec<DVal>),
    Map(Vec<(String, DVal)>),
}

#[derive(Debug, Clone, Default)]
struct DMsg {
    fields: HashMap<u32, DSlot>,
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

fn out_of_range(pos: usize, write: u64, len: usize) -> String {
    format!("index out of range: {pos} + {} > {len}", write.max(1))
}

impl Reader<'_> {
    fn len(&self) -> usize {
        self.buf.len()
    }

    /// `buf[pos++]`: past the end it is `undefined`, which masks to 0 and is never `< 128`.
    fn next(&mut self) -> (u32, bool) {
        let byte = self.buf.get(self.pos).copied();
        self.pos += 1;
        (u32::from(byte.unwrap_or(0)), byte.is_some_and(|b| b < 128))
    }

    fn uint32(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for (shift, mask) in [(0, 127), (7, 127), (14, 127), (21, 127), (28, 15)] {
            let (byte, last) = self.next();
            value |= (byte & mask) << shift;
            if last {
                return Ok(value);
            }
        }
        self.pos += 5;
        if self.pos > self.len() {
            self.pos = self.len();
            return Err(out_of_range(self.pos, 10, self.len()));
        }
        Ok(value)
    }

    fn long_varint(&mut self) -> Result<u64, String> {
        let (mut lo, mut hi) = (0u32, 0u32);
        let mut i = 0;
        if self.len() as i64 - self.pos as i64 > 4 {
            while i < 4 {
                let (byte, last) = self.next();
                lo |= (byte & 127) << (i * 7);
                if last {
                    return Ok(join(lo, hi));
                }
                i += 1;
            }
            let (byte, last) = self.next();
            lo |= (byte & 127) << 28;
            hi |= (byte & 127) >> 4;
            if last {
                return Ok(join(lo, hi));
            }
            i = 0;
        } else {
            while i < 3 {
                if self.pos >= self.len() {
                    return Err(out_of_range(self.pos, 1, self.len()));
                }
                let (byte, last) = self.next();
                lo |= (byte & 127) << (i * 7);
                if last {
                    return Ok(join(lo, hi));
                }
                i += 1;
            }
            let (byte, _) = self.next();
            lo |= (byte & 127) << (i * 7);
            return Ok(join(lo, hi));
        }
        let fast = self.len() as i64 - self.pos as i64 > 4;
        while i < 5 {
            if !fast && self.pos >= self.len() {
                return Err(out_of_range(self.pos, 1, self.len()));
            }
            let (byte, last) = self.next();
            hi |= (byte & 127).wrapping_shl(i * 7 + 3);
            if last {
                return Ok(join(lo, hi));
            }
            i += 1;
        }
        Err("invalid varint encoding".to_string())
    }

    fn fixed32(&mut self, write: u64) -> Result<u32, String> {
        if self.pos + 4 > self.len() {
            return Err(out_of_range(self.pos, write, self.len()));
        }
        let mut b = [0u8; 4];
        b.copy_from_slice(&self.buf[self.pos..self.pos + 4]);
        self.pos += 4;
        Ok(u32::from_le_bytes(b))
    }

    fn fixed64(&mut self, write: u64) -> Result<u64, String> {
        if self.pos + 8 > self.len() {
            return Err(out_of_range(self.pos, write, self.len()));
        }
        let mut b = [0u8; 8];
        b.copy_from_slice(&self.buf[self.pos..self.pos + 8]);
        self.pos += 8;
        Ok(u64::from_le_bytes(b))
    }

    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let length = self.uint32()?;
        let end = self.pos + length as usize;
        if end > self.len() {
            return Err(out_of_range(self.pos, u64::from(length), self.len()));
        }
        let out = self.buf[self.pos..end].to_vec();
        self.pos = end;
        Ok(out)
    }

    fn string(&mut self) -> Result<String, String> {
        let length = self.uint32()? as usize;
        let start = self.pos;
        let end = (start + length).min(self.len());
        self.pos = end;
        Ok(self
            .buf
            .get(start..end)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default())
    }

    fn skip(&mut self, length: u64) -> Result<(), String> {
        if self.pos as u64 + length > self.len() as u64 {
            return Err(out_of_range(self.pos, length, self.len()));
        }
        self.pos += length as usize;
        Ok(())
    }

    fn skip_type(&mut self, wire: u32, depth: usize) -> Result<(), String> {
        if depth > RECURSION_LIMIT {
            return Err("maximum nesting depth exceeded".to_string());
        }
        match wire {
            0 => loop {
                if self.pos >= self.len() {
                    return Err(out_of_range(self.pos, 1, self.len()));
                }
                let (byte, _) = self.next();
                if byte & 128 == 0 {
                    return Ok(());
                }
            },
            1 => self.skip(8),
            2 => {
                let length = self.uint32()?;
                self.skip(u64::from(length))
            }
            3 => loop {
                let inner = self.uint32()? & 7;
                if inner == 4 {
                    return Ok(());
                }
                self.skip_type(inner, depth + 1)?;
            },
            5 => self.skip(4),
            other => Err(format!("invalid wire type {other} at offset {}", self.pos)),
        }
    }

    /// `r.<type>()` for a scalar or enum field.
    fn scalar(&mut self, kind: &Kind) -> Result<DVal, String> {
        Ok(match kind {
            Kind::Double => {
                let bits = self.fixed64(4)?;
                DVal::Num(f64::from_bits(bits))
            }
            Kind::Float => DVal::Num(f64::from(f32::from_bits(self.fixed32(4)?))),
            Kind::Int32 | Kind::Enum(_) => DVal::Num(f64::from(self.uint32()? as i32)),
            Kind::Uint32 => DVal::Num(f64::from(self.uint32()?)),
            Kind::Sint32 => {
                let v = self.uint32()?;
                DVal::Num(f64::from(((v >> 1) as i32) ^ -((v & 1) as i32)))
            }
            Kind::Fixed32 => DVal::Num(f64::from(self.fixed32(4)?)),
            Kind::Sfixed32 => DVal::Num(f64::from(self.fixed32(4)? as i32)),
            Kind::Int64 => DVal::Long(self.long_varint()?, false),
            Kind::Uint64 => DVal::Long(self.long_varint()?, true),
            Kind::Sint64 => DVal::Long(long::unzigzag(self.long_varint()?), false),
            Kind::Fixed64 => DVal::Long(self.fixed64(8)?, true),
            Kind::Sfixed64 => DVal::Long(self.fixed64(8)?, false),
            Kind::Bool => DVal::Bool(self.uint32()? != 0),
            Kind::String => DVal::Str(self.string()?),
            Kind::Bytes => DVal::Bytes(self.bytes()?),
            Kind::Message(_) => DVal::Msg(None),
        })
    }
}

fn join(lo: u32, hi: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}

/// proto-loader's `deserialize(buf)`; `Err` is the message grpc-js wraps as
/// `Response message parsing error: ...`.
pub fn deserialize(
    desc: &MessageDescriptor,
    bytes: &[u8],
    proto_file: bool,
) -> Result<Value, String> {
    let mut reader = Reader { buf: bytes, pos: 0 };
    let msg = decode(desc, &mut reader, None, None, 0)?;
    to_object(desc, Some(&msg), 0, proto_file)
}

fn decode(
    desc: &MessageDescriptor,
    r: &mut Reader,
    length: Option<u32>,
    end_tag: Option<u32>,
    n: usize,
) -> Result<DMsg, String> {
    if n > RECURSION_LIMIT {
        return Err("maximum nesting depth exceeded".to_string());
    }
    let end = length.map_or(r.len(), |l| r.pos + l as usize);
    let mut m = DMsg::default();
    while r.pos < end {
        let t = r.uint32()?;
        if Some(t) == end_tag {
            break;
        }
        let Some(field) = desc.get_field(t >> 3) else {
            r.skip_type(t & 7, n)?;
            continue;
        };
        let id = field.number();
        if field.is_map() {
            let entry = map_entry(&field, r, n)?;
            match m.fields.entry(id).or_insert_with(|| DSlot::Map(Vec::new())) {
                DSlot::Map(entries) => match entries.iter_mut().find(|(k, _)| *k == entry.0) {
                    Some(existing) => existing.1 = entry.1,
                    None => entries.push(entry),
                },
                slot => *slot = DSlot::Map(vec![entry]),
            }
        } else if field.is_list() {
            let kind = field.kind();
            let mut items = Vec::new();
            if t & 7 == 2 && !matches!(kind, Kind::String | Kind::Bytes | Kind::Message(_)) {
                let end2 = r.uint32()? as usize + r.pos;
                while r.pos < end2 {
                    items.push(r.scalar(&kind)?);
                }
            } else {
                items.push(element(&field, &kind, r, t, n)?);
            }
            match m
                .fields
                .entry(id)
                .or_insert_with(|| DSlot::Many(Vec::new()))
            {
                DSlot::Many(existing) => existing.extend(items),
                slot => *slot = DSlot::Many(items),
            }
        } else {
            let value = element(&field, &field.kind(), r, t, n)?;
            m.fields.insert(id, DSlot::One(value));
        }
    }
    for field in crate::encode::declared_fields(desc) {
        if field.cardinality() == prost_reflect::Cardinality::Required
            && !m.fields.contains_key(&field.number())
        {
            return Err(format!("missing required '{}'", field.name()));
        }
    }
    Ok(m)
}

fn element(
    field: &FieldDescriptor,
    kind: &Kind,
    r: &mut Reader,
    t: u32,
    n: usize,
) -> Result<DVal, String> {
    match kind {
        Kind::Message(inner) if field.is_group() => Ok(DVal::Msg(Some(decode(
            inner,
            r,
            None,
            Some((t & !7) | 4),
            n + 1,
        )?))),
        Kind::Message(inner) => {
            let length = r.uint32()?;
            Ok(DVal::Msg(Some(decode(
                inner,
                r,
                Some(length),
                None,
                n + 1,
            )?)))
        }
        other => r.scalar(other),
    }
}

fn map_entry(field: &FieldDescriptor, r: &mut Reader, n: usize) -> Result<(String, DVal), String> {
    let Kind::Message(entry) = field.kind() else {
        return Err(format!("missing map entry for {}", field.name()));
    };
    let key_kind = entry.map_entry_key_field().kind();
    let value_kind = entry.map_entry_value_field().kind();
    let end = r.uint32()? as usize + r.pos;
    let mut key = default_value(&key_kind);
    let mut value = default_value(&value_kind);
    while r.pos < end {
        let tag = r.uint32()?;
        match tag >> 3 {
            1 => key = r.scalar(&key_kind)?,
            2 => {
                value = match &value_kind {
                    Kind::Message(inner) => {
                        let length = r.uint32()?;
                        DVal::Msg(Some(decode(inner, r, Some(length), None, n + 1)?))
                    }
                    other => r.scalar(other)?,
                }
            }
            _ => r.skip_type(tag & 7, n)?,
        }
    }
    let key = match key {
        // A decoded 64-bit key is a Long, which protobufjs keys by its 8-byte hash.
        DVal::Long(bits, _) => bits.to_le_bytes().iter().map(|&b| char::from(b)).collect(),
        other => key_string(&other),
    };
    Ok((key, value))
}

fn key_string(value: &DVal) -> String {
    match value {
        DVal::Num(n) => number_to_string(*n),
        DVal::Long(bits, unsigned) => long::to_string(*bits, *unsigned),
        DVal::Str(s) => s.clone(),
        DVal::Bool(b) => b.to_string(),
        DVal::Bytes(_) | DVal::Msg(_) => String::new(),
    }
}

/// `types.defaults`: what a map entry holds before its key or value is read.
fn default_value(kind: &Kind) -> DVal {
    match kind {
        Kind::Int64 | Kind::Sint64 | Kind::Sfixed64 => DVal::Num(0.0),
        Kind::Uint64 | Kind::Fixed64 => DVal::Num(0.0),
        Kind::Bool => DVal::Bool(false),
        Kind::String => DVal::Str(String::new()),
        Kind::Bytes => DVal::Bytes(Vec::new()),
        Kind::Message(_) => DVal::Msg(None),
        _ => DVal::Num(0.0),
    }
}

fn to_object(
    desc: &MessageDescriptor,
    m: Option<&DMsg>,
    q: usize,
    proto_file: bool,
) -> Result<Value, String> {
    let mut fields: Vec<FieldDescriptor> = desc.fields().collect();
    if fields.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    if q > RECURSION_LIMIT {
        return Err("max depth exceeded".to_string());
    }
    let Some(m) = m else {
        return Err(format!(
            "Cannot read properties of null (reading '{}')",
            field_key(&fields[0], proto_file)
        ));
    };
    fields.sort_by_key(FieldDescriptor::number);
    let mut d = Map::new();
    for field in fields {
        let Some(slot) = m.fields.get(&field.number()) else {
            continue;
        };
        match slot {
            DSlot::Map(entries) if !entries.is_empty() => {
                let Kind::Message(entry) = field.kind() else {
                    continue;
                };
                let kind = entry.map_entry_value_field().kind();
                let mut object = Map::new();
                for (key, value) in entries {
                    object.insert(key.clone(), value_to_object(&kind, value, q, proto_file)?);
                }
                d.insert(
                    field_key(&field, proto_file),
                    Value::Object(js_order(object)),
                );
            }
            DSlot::Many(items) if !items.is_empty() => {
                let kind = field.kind();
                let array = items
                    .iter()
                    .map(|v| value_to_object(&kind, v, q, proto_file))
                    .collect::<Result<Vec<_>, _>>()?;
                d.insert(field_key(&field, proto_file), Value::Array(array));
            }
            DSlot::One(value) => {
                let converted = value_to_object(&field.kind(), value, q, proto_file)?;
                d.insert(field_key(&field, proto_file), converted);
                if let Some(oneof) = field.containing_oneof() {
                    d.insert(
                        oneof.name().to_string(),
                        Value::String(field_key(&field, proto_file)),
                    );
                }
            }
            _ => {}
        }
    }
    Ok(Value::Object(js_order(d)))
}

fn value_to_object(kind: &Kind, value: &DVal, q: usize, proto_file: bool) -> Result<Value, String> {
    Ok(match (kind, value) {
        (Kind::Message(inner), DVal::Msg(m)) => to_object(inner, m.as_ref(), q + 1, proto_file)?,
        (Kind::Enum(e), DVal::Num(n)) => {
            let names: Vec<_> = declared_values(e)
                .into_iter()
                .filter(|v| f64::from(v.number()) == *n)
                .map(|v| v.name().to_string())
                .collect();
            let name = if proto_file {
                names.first()
            } else {
                names.last()
            };
            name.map_or_else(|| js_number(*n), |s| Value::String(s.clone()))
        }
        (_, DVal::Num(n))
            if matches!(
                kind,
                Kind::Int64 | Kind::Uint64 | Kind::Sint64 | Kind::Fixed64 | Kind::Sfixed64
            ) =>
        {
            Value::String(number_to_string(*n))
        }
        (_, DVal::Num(n)) => js_number(*n),
        (_, DVal::Long(bits, unsigned)) => Value::String(long::to_string(*bits, *unsigned)),
        (_, DVal::Str(s)) => Value::String(s.clone()),
        (_, DVal::Bytes(b)) => Value::String(base64::encode(b)),
        (_, DVal::Bool(b)) => Value::Bool(*b),
        (_, DVal::Msg(_)) => Value::Null,
    })
}

//! Reading a record's key and value back: in the format the request names, or as Postman guesses
//! it (JSON when it parses, text when it prints, bytes otherwise).

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use preman_protobuf::Schema;
use serde_json::Value;

use crate::avro;
use crate::content::parse_json_content;
use crate::protobuf::decode_message;

pub const TEXT_FORMAT: &str = "text";
pub const JSON_FORMAT: &str = "json";
pub const HEX_FORMAT: &str = "hex";
pub const BASE64_FORMAT: &str = "base64";
pub const PROTOBUF_FORMAT: &str = "protobuf";
pub const AVRO_FORMAT: &str = "avro";
/// The formats a read may name for a key or a value, beside the guess.
pub const READ_FORMATS: [&str; 6] = [
    TEXT_FORMAT,
    JSON_FORMAT,
    HEX_FORMAT,
    BASE64_FORMAT,
    PROTOBUF_FORMAT,
    AVRO_FORMAT,
];

/// How one part of a record is read.
#[derive(Clone, Default)]
pub enum Format {
    /// Postman's guess.
    #[default]
    Auto,
    Text,
    Json,
    Hex,
    Base64,
    /// One message type of a `.proto` (a full name such as `shop.v1.Order`).
    Protobuf {
        schema: Arc<Schema>,
        message: String,
    },
    /// The Confluent wire format: the schema id in the bytes, the schema from the registry.
    Avro,
}

impl std::fmt::Debug for Format {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Protobuf { message, .. } => write!(formatter, "Protobuf({message})"),
            other => formatter.write_str(other.name()),
        }
    }
}

impl Format {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Text => TEXT_FORMAT,
            Self::Json => JSON_FORMAT,
            Self::Hex => HEX_FORMAT,
            Self::Base64 => BASE64_FORMAT,
            Self::Protobuf { .. } => PROTOBUF_FORMAT,
            Self::Avro => AVRO_FORMAT,
        }
    }
}

/// A part read back: the text a filter matches and a row shows, the value scripts get, and the
/// format it was read as.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub text: String,
    pub value: Value,
    pub format: &'static str,
    /// Why the named format did not read these bytes; they are shown as base64 instead.
    pub error: Option<String>,
}

/// The formats of one read, and the Avro schemas its records named, parsed once each.
#[derive(Debug, Default, Clone)]
pub struct Decoder {
    key: Format,
    value: Format,
    avro: HashMap<u32, Arc<apache_avro::Schema>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Key,
    Value,
}

impl Decoder {
    pub fn new(key: Format, value: Format) -> Self {
        Self {
            key,
            value,
            avro: HashMap::new(),
        }
    }

    /// The Avro schema ids these bytes name that are not loaded yet: fetch them from the registry
    /// and hand each to [`Self::add_avro_schema`] before decoding.
    pub fn missing_schema(&self, part: Part, bytes: &[u8]) -> Option<u32> {
        if !matches!(self.format(part), Format::Avro) {
            return None;
        }
        avro::unframe(bytes)
            .map(|(id, _)| id)
            .filter(|id| !self.avro.contains_key(id))
    }

    pub fn add_avro_schema(&mut self, id: u32, schema: &str) -> Result<(), String> {
        let parsed = avro::parse_schema(schema)?;
        self.avro.insert(id, Arc::new(parsed));
        Ok(())
    }

    pub fn decode(&self, part: Part, bytes: &[u8]) -> Decoded {
        let result = match self.format(part) {
            Format::Auto => Ok(guess(bytes)),
            Format::Text => Ok(text(bytes)),
            Format::Json => json(bytes),
            Format::Hex => Ok(hex(bytes)),
            Format::Base64 => Ok(base64(bytes)),
            Format::Protobuf { schema, message } => decode_message(schema, message, bytes)
                .map(|value| structured(value, PROTOBUF_FORMAT)),
            Format::Avro => self.avro_value(bytes),
        };
        result.unwrap_or_else(|error| Decoded {
            error: Some(error),
            ..base64(bytes)
        })
    }

    fn format(&self, part: Part) -> &Format {
        match part {
            Part::Key => &self.key,
            Part::Value => &self.value,
        }
    }

    fn avro_value(&self, bytes: &[u8]) -> Result<Decoded, String> {
        let (id, datum) = avro::unframe(bytes).ok_or_else(|| {
            "the value is not in the Confluent wire format (a zero byte and a schema id)".to_owned()
        })?;
        let schema = self
            .avro
            .get(&id)
            .ok_or_else(|| format!("Avro schema {id} was not found in the registry"))?;
        avro::decode_datum(schema, datum).map(|value| structured(value, AVRO_FORMAT))
    }
}

fn structured(value: Value, format: &'static str) -> Decoded {
    Decoded {
        text: value.to_string(),
        value,
        format,
        error: None,
    }
}

fn guess(bytes: &[u8]) -> Decoded {
    let Ok(utf8) = std::str::from_utf8(bytes) else {
        return base64(bytes);
    };
    if let Ok(value) = serde_json::from_str::<Value>(utf8) {
        return Decoded {
            text: utf8.to_owned(),
            value,
            format: JSON_FORMAT,
            error: None,
        };
    }
    if utf8
        .chars()
        .all(|character| !character.is_control() || character.is_whitespace())
    {
        return text(bytes);
    }
    base64(bytes)
}

fn text(bytes: &[u8]) -> Decoded {
    let text = String::from_utf8_lossy(bytes).into_owned();
    Decoded {
        value: Value::String(text.clone()),
        text,
        format: TEXT_FORMAT,
        error: None,
    }
}

fn json(bytes: &[u8]) -> Result<Decoded, String> {
    let utf8 = std::str::from_utf8(bytes).map_err(|_| "the value is not UTF-8".to_owned())?;
    let value = parse_json_content(utf8)?;
    Ok(Decoded {
        text: utf8.to_owned(),
        value,
        format: JSON_FORMAT,
        error: None,
    })
}

fn hex(bytes: &[u8]) -> Decoded {
    let text: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Decoded {
        value: Value::String(text.clone()),
        text,
        format: HEX_FORMAT,
        error: None,
    }
}

fn base64(bytes: &[u8]) -> Decoded {
    let text = STANDARD.encode(bytes);
    Decoded {
        value: Value::String(text.clone()),
        text,
        format: BASE64_FORMAT,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn given_no_format_when_decoded_then_json_text_and_bytes_are_told_apart() {
        let decoder = Decoder::default();
        let parsed = decoder.decode(Part::Value, br#"{"id": 1}"#);
        assert_eq!(parsed.format, JSON_FORMAT);
        assert_eq!(parsed.value, json!({"id": 1}));
        assert_eq!(parsed.text, r#"{"id": 1}"#);
        assert_eq!(decoder.decode(Part::Value, b"hello").format, TEXT_FORMAT);
        let bytes = decoder.decode(Part::Value, &[0, 159, 146, 150]);
        assert_eq!(
            (bytes.format, bytes.text.as_str()),
            (BASE64_FORMAT, "AJ+Slg==")
        );
    }

    #[test]
    fn given_hex_and_a_bad_json_value_when_decoded_then_hex_shows_and_the_json_error_is_named() {
        let decoder = Decoder::new(Format::Hex, Format::Json);
        assert_eq!(decoder.decode(Part::Key, b"\x01\xff").text, "01ff");
        let broken = decoder.decode(Part::Value, b"not json");
        assert_eq!(broken.format, BASE64_FORMAT);
        assert!(broken.error.is_some());
    }

    #[test]
    fn given_an_avro_value_when_its_schema_is_loaded_then_it_decodes_to_json() {
        let schema = r#"{"type":"record","name":"Order","fields":[{"name":"id","type":"string"}]}"#;
        let framed = avro::frame(
            3,
            &avro::encode_datum(schema, &json!({"id": "o-1"})).unwrap(),
        );
        let mut decoder = Decoder::new(Format::Auto, Format::Avro);
        assert_eq!(decoder.missing_schema(Part::Value, &framed), Some(3));
        decoder.add_avro_schema(3, schema).unwrap();
        assert_eq!(decoder.missing_schema(Part::Value, &framed), None);
        let decoded = decoder.decode(Part::Value, &framed);
        assert_eq!(decoded.value, json!({"id": "o-1"}));
        assert_eq!(decoded.format, AVRO_FORMAT);
    }
}

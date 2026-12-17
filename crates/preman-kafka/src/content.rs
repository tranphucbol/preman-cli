//! A Postman `kafka-message` key or value: `{contentType, content}` turned into the bytes on the
//! wire.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// Postman's `contentType` values.
pub const CONTENT_TYPES: [&str; 4] = ["text", "json", "hex", "base64"];
const HEX_RADIX: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentType {
    Text,
    Json,
    Hex,
    Base64,
}

impl ContentType {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "text" => Some(Self::Text),
            "json" => Some(Self::Json),
            "hex" => Some(Self::Hex),
            "base64" => Some(Self::Base64),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
            Self::Hex => "hex",
            Self::Base64 => "base64",
        }
    }
}

/// The bytes `content` stands for. Text and JSON go as written, in UTF-8: a JSON value is not
/// reformatted, so what the file shows is what a consumer reads.
pub fn content_bytes(content_type: ContentType, content: &str) -> Result<Vec<u8>, String> {
    match content_type {
        ContentType::Text | ContentType::Json => Ok(content.as_bytes().to_vec()),
        ContentType::Hex => decode_hex(content),
        ContentType::Base64 => STANDARD
            .decode(content.trim())
            .map_err(|error| format!("is not valid base64: {error}")),
    }
}

/// Hex digits, with any whitespace between them ignored so a dump can be pasted as it is.
fn decode_hex(content: &str) -> Result<Vec<u8>, String> {
    let mut digits = Vec::new();
    for c in content.chars().filter(|c| !c.is_whitespace()) {
        // `from_str_radix` alone would take a leading `+` as a sign.
        let Some(digit) = c.to_digit(HEX_RADIX) else {
            return Err(format!("is not valid hex: \"{c}\" is not a hex digit"));
        };
        digits.push(digit as u8);
    }
    let (pairs, odd) = digits.as_chunks::<2>();
    if !odd.is_empty() {
        return Err("is not valid hex: it has an odd number of digits".to_owned());
    }
    Ok(pairs.iter().map(|[high, low]| high << 4 | low).collect())
}

/// A protobuf or Avro key or value as the JSON it is encoded from. Comments are blanked first, as
/// a gRPC message's are, so what lint accepts is what the run reads.
pub fn parse_json_content(content: &str) -> Result<serde_json::Value, String> {
    let masked = preman_json::mask_comments(content.to_owned())?;
    serde_json::from_str(&masked).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_each_content_type_when_decoded_then_the_bytes_match() {
        assert_eq!(content_bytes(ContentType::Text, "hi").unwrap(), b"hi");
        assert_eq!(
            content_bytes(ContentType::Json, "{\"a\": 1}").unwrap(),
            b"{\"a\": 1}"
        );
        assert_eq!(
            content_bytes(ContentType::Hex, "de ad\nBE EF").unwrap(),
            [0xde, 0xad, 0xbe, 0xef]
        );
        assert_eq!(content_bytes(ContentType::Base64, "aGk=").unwrap(), b"hi");
    }

    #[test]
    fn given_bad_hex_or_base64_when_decoded_then_the_error_says_why() {
        assert!(
            content_bytes(ContentType::Hex, "abc")
                .unwrap_err()
                .contains("odd")
        );
        assert!(
            content_bytes(ContentType::Hex, "zz")
                .unwrap_err()
                .contains("\"z\"")
        );
        assert!(
            content_bytes(ContentType::Hex, "+f")
                .unwrap_err()
                .contains("\"+\"")
        );
    }

    #[test]
    fn given_json_with_comments_when_parsed_as_content_then_the_comments_are_ignored() {
        let value = parse_json_content("{\n  // the order\n  \"id\": \"o-1\" /* kept */\n}")
            .expect("JSON with comments");
        assert_eq!(value, serde_json::json!({ "id": "o-1" }));
        assert!(parse_json_content("{ id: 1 }").is_err());
        assert!(
            content_bytes(ContentType::Base64, "!!")
                .unwrap_err()
                .contains("base64")
        );
    }
}

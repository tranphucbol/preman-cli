//! A Postman `kafka-message` key or value: `{contentType, content}` turned into the bytes on the
//! wire.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// Postman's `contentType` values.
pub const CONTENT_TYPES: [&str; 4] = ["text", "json", "hex", "base64"];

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
    let digits: Vec<u8> = content
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let (pairs, odd) = digits.as_chunks::<2>();
    if !odd.is_empty() {
        return Err("is not valid hex: it has an odd number of digits".to_owned());
    }
    pairs
        .iter()
        .map(|pair| {
            let text = std::str::from_utf8(pair).unwrap_or_default();
            u8::from_str_radix(text, 16)
                .map_err(|_| format!("is not valid hex: \"{text}\" is not a hex byte"))
        })
        .collect()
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
                .contains("\"zz\"")
        );
        assert!(
            content_bytes(ContentType::Base64, "!!")
                .unwrap_err()
                .contains("base64")
        );
    }
}

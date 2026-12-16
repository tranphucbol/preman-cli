//! An Avro value in Confluent's wire format: a zero magic byte, the schema id as four big-endian
//! bytes, then the Avro binary datum (record 124).

use apache_avro::Schema;
use apache_avro::reader::datum::GenericDatumReader;
use apache_avro::types::Value as AvroValue;
use apache_avro::writer::datum::GenericDatumWriter;
use serde_json::Value;

/// Confluent's wire format starts every framed value with this byte.
pub const MAGIC_BYTE: u8 = 0;
const HEADER_LENGTH: usize = 5;

/// The Avro binary datum for `value`, read as JSON and resolved against `schema`: an integer
/// fits an `int` or a `long`, an object a record or a map, a string an enum, `bytes` or `fixed`,
/// and a union takes its value bare, as the first branch it fits.
pub fn encode_datum(schema: &str, value: &Value) -> Result<Vec<u8>, String> {
    let schema = Schema::parse_str(schema)
        .map_err(|error| format!("the Avro schema does not parse: {error}"))?;
    let avro = AvroValue::try_from(value.clone())
        .map_err(|error| format!("the value cannot be read as Avro: {error}"))?
        .resolve(&schema)
        .map_err(|error| format!("the value does not fit the Avro schema: {error}"))?;
    GenericDatumWriter::builder(&schema)
        .build()
        .and_then(|writer| writer.write_value_to_vec(avro))
        .map_err(|error| format!("the value does not fit the Avro schema: {error}"))
}

/// `payload` framed for a registry: magic byte and schema id in front.
/// The schema id and the datum of a value in the Confluent wire format; `None` when the bytes
/// do not start with its magic byte and a schema id.
pub fn unframe(bytes: &[u8]) -> Option<(u32, &[u8])> {
    if bytes.len() < HEADER_LENGTH || bytes[0] != MAGIC_BYTE {
        return None;
    }
    let id = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    Some((id, &bytes[HEADER_LENGTH..]))
}

/// One datum read through `schema`, as JSON.
pub fn decode_datum(schema: &Schema, datum: &[u8]) -> Result<Value, String> {
    let mut slice = datum;
    let value = GenericDatumReader::builder(schema)
        .build()
        .and_then(|reader| reader.read_value(&mut slice))
        .map_err(|error| format!("the value does not read through the Avro schema: {error}"))?;
    Value::try_from(value).map_err(|error| format!("the Avro value has no JSON form: {error}"))
}

/// A registry schema, parsed once for every record that names it.
pub fn parse_schema(schema: &str) -> Result<Schema, String> {
    Schema::parse_str(schema).map_err(|error| format!("the Avro schema does not parse: {error}"))
}

pub fn frame(schema_id: u32, payload: &[u8]) -> Vec<u8> {
    let mut framed = Vec::with_capacity(HEADER_LENGTH + payload.len());
    framed.push(MAGIC_BYTE);
    framed.extend_from_slice(&schema_id.to_be_bytes());
    framed.extend_from_slice(payload);
    framed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAYMENT: &str = r#"{"type":"record","name":"Payment","fields":[
        {"name":"id","type":"string"},
        {"name":"amount","type":"long"},
        {"name":"count","type":"int"},
        {"name":"note","type":["null","string"],"default":null},
        {"name":"state","type":{"type":"enum","name":"State","symbols":["NEW","DONE"]}}
    ]}"#;

    #[test]
    fn given_a_json_value_when_encoded_then_it_reads_back_through_the_schema() {
        let value =
            json!({"id": "p-1", "amount": 1500, "count": 2, "note": "first", "state": "DONE"});
        let datum = encode_datum(PAYMENT, &value).unwrap();
        let schema = Schema::parse_str(PAYMENT).unwrap();
        let read = GenericDatumReader::builder(&schema)
            .build()
            .unwrap()
            .read_value(&mut datum.as_slice())
            .unwrap();
        let fields = match read {
            AvroValue::Record(fields) => fields,
            other => panic!("not a record: {other:?}"),
        };
        assert_eq!(fields[1], ("amount".to_owned(), AvroValue::Long(1500)));
        assert_eq!(fields[2], ("count".to_owned(), AvroValue::Int(2)));
        assert_eq!(
            fields[3],
            (
                "note".to_owned(),
                AvroValue::Union(1, Box::new(AvroValue::String("first".to_owned())))
            )
        );
        assert_eq!(
            fields[4],
            ("state".to_owned(), AvroValue::Enum(1, "DONE".to_owned()))
        );
    }

    #[test]
    fn given_a_missing_optional_field_when_encoded_then_its_default_is_written() {
        let value = json!({"id": "p-2", "amount": 1, "count": 1, "state": "NEW"});
        assert!(encode_datum(PAYMENT, &value).is_ok());
    }

    #[test]
    fn given_a_value_that_does_not_fit_when_encoded_then_the_error_says_so() {
        let error = encode_datum(PAYMENT, &json!({"id": 7})).unwrap_err();
        assert!(
            error.starts_with("the value does not fit the Avro schema"),
            "{error}"
        );
        let error = encode_datum("{", &json!(1)).unwrap_err();
        assert!(
            error.starts_with("the Avro schema does not parse"),
            "{error}"
        );
    }

    #[test]
    fn given_a_payload_when_framed_then_the_magic_byte_and_id_lead() {
        assert_eq!(frame(2, &[9]), [0, 0, 0, 0, 2, 9]);
    }

    #[test]
    fn given_a_framed_datum_when_unframed_and_decoded_then_the_json_comes_back() {
        let value = json!({"id": "p-1", "amount": 1500, "count": 2, "note": null, "state": "NEW"});
        let framed = frame(7, &encode_datum(PAYMENT, &value).unwrap());
        let (id, datum) = unframe(&framed).unwrap();
        assert_eq!(id, 7);
        let decoded = decode_datum(&parse_schema(PAYMENT).unwrap(), datum).unwrap();
        assert_eq!(decoded, value);
        assert_eq!(unframe(b"{\"a\":1}"), None);
    }
}

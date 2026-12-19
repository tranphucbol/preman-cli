//! The length-prefixed messages of a gRPC body, read as grpc-js reads them: its `StreamDecoder`,
//! its compression filter and the deserializer. Unary and streaming calls share them.

use std::io::Read;

use bytes::{Buf, Bytes, BytesMut};
use preman_protobuf::Method;
use serde_json::Value;

use crate::client::status::{INTERNAL, Metadata, RESOURCE_EXHAUSTED, Status, http_status};

pub(crate) const MAX_MESSAGE: usize = 4 * 1024 * 1024;
const PREFIX_LEN: usize = 5;
const IDENTITY: &str = "identity";

/// The compression filter's `readMessage`; `None` is grpc-js's undefined status.
fn decompress(encoding: &str, payload: &[u8]) -> Result<Vec<u8>, Option<Status>> {
    let mut out = Vec::new();
    let read = match encoding {
        "deflate" => flate2::read::ZlibDecoder::new(payload)
            .take(MAX_MESSAGE as u64 + 1)
            .read_to_end(&mut out),
        "gzip" => flate2::read::MultiGzDecoder::new(payload)
            .take(MAX_MESSAGE as u64 + 1)
            .read_to_end(&mut out),
        _ => return Err(None),
    };
    match read {
        Err(_) => Err(Some(Status::new(
            INTERNAL,
            format!("Failed to decompress {encoding}-encoded message"),
        ))),
        Ok(_) if out.len() > MAX_MESSAGE => Err(Some(Status::new(
            RESOURCE_EXHAUSTED,
            format!("Received message that decompresses to a size larger than {MAX_MESSAGE}"),
        ))),
        Ok(_) => Ok(out),
    }
}

/// grpc-js's `StreamDecoder`: complete length-prefixed messages out of the data so far.
pub(crate) fn next_message(
    buffer: &mut BytesMut,
    http_status_code: u16,
) -> Result<Option<(bool, Bytes)>, Status> {
    if buffer.len() < PREFIX_LEN {
        return Ok(None);
    }
    let size = u32::from_be_bytes([buffer[1], buffer[2], buffer[3], buffer[4]]) as usize;
    if size > MAX_MESSAGE {
        if http_status_code != 200 {
            return Err(http_status(http_status_code));
        }
        return Err(Status::new(
            RESOURCE_EXHAUSTED,
            format!("Received message larger than max ({size} vs {MAX_MESSAGE})"),
        ));
    }
    if buffer.len() < PREFIX_LEN + size {
        return Ok(None);
    }
    let compressed = buffer[0] == 1;
    buffer.advance(PREFIX_LEN);
    Ok(Some((compressed, buffer.split_to(size).freeze())))
}

/// One message through the compression filter.
pub(crate) fn inflate(encoding: &str, compressed: bool, payload: &[u8]) -> Result<Vec<u8>, Status> {
    let undefined = || Status {
        code: None,
        details: None,
        metadata: Metadata::default(),
    };
    if compressed && encoding != IDENTITY {
        decompress(encoding, payload).map_err(|s| s.unwrap_or_else(undefined))
    } else if compressed {
        Err(undefined())
    } else {
        Ok(payload.to_vec())
    }
}

/// One message through the compression filter and the deserializer.
pub(crate) fn decode(
    method: &Method,
    encoding: &str,
    compressed: bool,
    payload: &[u8],
) -> Result<Value, Status> {
    let bytes = inflate(encoding, compressed, payload)?;
    method.deserialize(&bytes).map_err(|message| {
        Status::new(
            INTERNAL,
            format!("Response message parsing error: {message}"),
        )
    })
}

/// One uncompressed message, prefixed as grpc-js writes it.
pub(crate) fn encode(message: &[u8]) -> Bytes {
    let mut body = BytesMut::with_capacity(message.len() + PREFIX_LEN);
    body.extend_from_slice(&[0]);
    body.extend_from_slice(
        &u32::try_from(message.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    body.extend_from_slice(message);
    body.freeze()
}

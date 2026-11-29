//! The two base64 readers a gRPC call meets: protobufjs's strict one for `bytes` fields, and
//! Node's forgiving `Buffer.from(text, "base64")` for an embedded `methodDescriptor`.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const PAD: u16 = 61;
const INVALID_ENCODING: &str = "invalid encoding";

fn standard(unit: u16) -> Option<u8> {
    let byte = u8::try_from(unit).ok()?;
    // INFALLIBLE: the position is below 64.
    ALPHABET.iter().position(|&c| c == byte).map(|i| i as u8)
}

/// `util.base64.length`, as `Buffer.allocUnsafe` truncates it.
fn pbjs_length(units: &[u16]) -> usize {
    let len = units.len();
    if len == 0 {
        return 0;
    }
    let mut p = len;
    let mut padding = 0;
    loop {
        p -= 1;
        if p % 4 > 1 && units[p] == PAD {
            padding += 1;
        } else {
            break;
        }
    }
    (len * 3 / 4).saturating_sub(padding)
}

/// `util.base64.decode` into a buffer of `util.base64.length` bytes; `Err` is its `Error`.
pub fn pbjs_decode(text: &str) -> Result<Vec<u8>, String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut buffer = vec![0u8; pbjs_length(&units)];
    let mut offset = 0;
    let mut put = |byte: u8| {
        if let Some(slot) = buffer.get_mut(offset) {
            *slot = byte;
        }
        offset += 1;
    };
    let (mut j, mut t) = (0, 0u8);
    for &unit in &units {
        if unit == PAD && j > 1 {
            break;
        }
        let c = standard(unit).ok_or_else(|| INVALID_ENCODING.to_string())?;
        match j {
            0 => {
                t = c;
                j = 1;
            }
            1 => {
                put((t << 2) | ((c & 48) >> 4));
                t = c;
                j = 2;
            }
            2 => {
                put(((t & 15) << 4) | ((c & 60) >> 2));
                t = c;
                j = 3;
            }
            _ => {
                put(((t & 3) << 6) | c);
                j = 0;
            }
        }
    }
    if j == 1 {
        return Err(INVALID_ENCODING.to_string());
    }
    Ok(buffer)
}

/// `util.base64.encode`: standard alphabet, padded.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let sextets = [
            b[0] >> 2,
            ((b[0] & 3) << 4) | (b[1] >> 4),
            ((b[1] & 15) << 2) | (b[2] >> 6),
            b[2] & 63,
        ];
        for (i, s) in sextets.iter().enumerate() {
            out.push(if i <= chunk.len() {
                char::from(ALPHABET[usize::from(*s)])
            } else {
                '='
            });
        }
    }
    out
}

fn forgiving(byte: u8) -> Option<u8> {
    match byte {
        b'-' => Some(62),
        b'_' => Some(63),
        // INFALLIBLE: the position is below 64.
        _ => ALPHABET.iter().position(|&c| c == byte).map(|i| i as u8),
    }
}

/// `Buffer.from(text, "base64")`: both alphabets, anything else skipped, the first `=` ends it,
/// and at most the length Node estimated from the text.
pub fn node_decode(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut length = units.len();
    if length > 0 && units[length - 1] == PAD {
        length -= 1;
    }
    if length > 1 && units[length - 1] == PAD {
        length -= 1;
    }
    let estimate = (length * 3) >> 2;
    let mut out = Vec::with_capacity(estimate);
    let mut sextets = Vec::with_capacity(4);
    for unit in units {
        // Node reads a two-byte string's code units through a byte-wide lens.
        let byte = (unit & 0xff) as u8;
        if byte == b'=' {
            break;
        }
        let Some(value) = forgiving(byte) else {
            continue;
        };
        sextets.push(value);
        if sextets.len() == 4 {
            out.extend_from_slice(&group(&sextets));
            sextets.clear();
        }
    }
    if sextets.len() > 1 {
        let bytes = group(&sextets);
        out.extend_from_slice(&bytes[..sextets.len() - 1]);
    }
    out.truncate(estimate);
    out
}

fn group(sextets: &[u8]) -> [u8; 3] {
    let s = |i: usize| *sextets.get(i).unwrap_or(&0);
    [
        (s(0) << 2) | (s(1) >> 4),
        (s(1) << 4) | (s(2) >> 2),
        (s(2) << 6) | s(3),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbjs_sizes_its_buffer_from_the_text() {
        assert_eq!(pbjs_decode("QUJD"), Ok(b"ABC".to_vec()));
        assert_eq!(pbjs_decode("QQ=="), Ok(b"A".to_vec()));
        assert_eq!(pbjs_decode("QQ"), Ok(b"A".to_vec()));
        assert_eq!(pbjs_decode("QUJD===="), Err(INVALID_ENCODING.to_string()));
        assert_eq!(pbjs_decode("Q"), Err(INVALID_ENCODING.to_string()));
        assert_eq!(pbjs_decode("QQ-_"), Err(INVALID_ENCODING.to_string()));
    }

    #[test]
    fn encode_pads() {
        assert_eq!(encode(b"A"), "QQ==");
        assert_eq!(encode(b"AB"), "QUI=");
        assert_eq!(encode(b""), "");
    }

    #[test]
    fn node_decode_forgives() {
        assert_eq!(node_decode("QU JD"), b"ABC".to_vec());
        assert_eq!(node_decode("QQ==QQ=="), b"A".to_vec());
        assert_eq!(node_decode("@@@"), Vec::<u8>::new());
    }
}

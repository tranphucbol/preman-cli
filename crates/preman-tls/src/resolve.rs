//! The recorded half of `packages/core/src/tls/certs.ts`, over JS-shaped values.
//!
//! [`resolve`] (`resolveTlsCerts`) reads the layered `--ssl-*` paths and, like the original's `assertUsable`,
//! refuses certificate material that a TLS stack could not load. The original asks Node's
//! `createSecureContext` (OpenSSL); this port parses the PEM itself with the RustCrypto crates
//! and keeps OpenSSL's accept/reject rules: which blocks are read, which labels hold which key
//! formats, legacy `Proc-Type` encryption, and a key that must match a certificate of its kind.
//! `secureContextOptions`, `httpsRequestOptions` and `grpcChannelCredentials` stay in TypeScript.

#![forbid(unsafe_code)]

use der::{Decode, Encode, SliceReader};
use preman_errors::PremanError;
use serde_json::{Map, Value, json};

use crate::js;

const PATH_FIELDS: [&str; 3] = ["extraCaCerts", "clientCert", "clientKey"];
const UNTRUSTED_CHAIN_CODES: [&str; 5] = [
    "DEPTH_ZERO_SELF_SIGNED_CERT",
    "SELF_SIGNED_CERT_IN_CHAIN",
    "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
    "UNABLE_TO_GET_ISSUER_CERT_LOCALLY",
    "CERT_UNTRUSTED",
];
const UNTRUSTED_CHAIN_PROSE: [&str; 4] = [
    "unable to verify the first certificate",
    "unable to get local issuer certificate",
    "self signed certificate",
    "self-signed certificate",
];
const HOSTNAME_MISMATCH_CODE: &str = "ERR_TLS_CERT_ALTNAME_INVALID";
const UNTRUSTED_CHAIN_HINT: &str = "the server certificate is not trusted; pass --ssl-extra-ca-certs <path> to trust its CA, or -k to skip verification";
const HOSTNAME_MISMATCH_HINT: &str = "the server certificate does not cover the host you dialled; dial a host it covers, or pass -k to skip verification";
/// Labels OpenSSL reads the leaf with (`PEM_read_bio_X509_AUX`), then the rest of the chain with.
const LEAF_LABELS: [&str; 3] = ["CERTIFICATE", "X509 CERTIFICATE", "TRUSTED CERTIFICATE"];
const CHAIN_LABELS: [&str; 2] = ["CERTIFICATE", "X509 CERTIFICATE"];
const OID_RSA: &str = "1.2.840.113549.1.1.1";
const OID_RSA_PSS: &str = "1.2.840.113549.1.1.10";
const OID_EC: &str = "1.2.840.10045.2.1";
const OID_DSA: &str = "1.2.840.10040.4.1";
const OID_ED25519: &str = "1.3.101.112";
const OID_ED448: &str = "1.3.101.113";
/// Keys OpenSSL decodes but no certificate slot takes: loading one fails outright.
const UNUSABLE_KEY_OIDS: [&str; 2] = ["1.3.101.110", "1.3.101.111"];

/// Why `resolveTlsCerts` failed: preman's own error, or the JS runtime's on a malformed layer.
#[derive(Debug)]
pub enum TlsError {
    Preman(PremanError),
    Js(String),
}

impl From<TlsError> for String {
    fn from(error: TlsError) -> Self {
        match error {
            TlsError::Preman(e) => e.message,
            TlsError::Js(message) => message,
        }
    }
}

/// The hints for a TLS failure, from its OpenSSL `code`, its message and its `reason`.
pub fn failure_hints(code: Option<&str>, text: &str, reason: Option<&str>) -> Vec<String> {
    if code == Some(HOSTNAME_MISMATCH_CODE) || text.contains(HOSTNAME_MISMATCH_CODE) {
        return vec![match reason {
            Some(reason) => format!("{HOSTNAME_MISMATCH_HINT} ({reason})"),
            None => HOSTNAME_MISMATCH_HINT.to_owned(),
        }];
    }
    let coded = code.is_some_and(|c| UNTRUSTED_CHAIN_CODES.contains(&c));
    if coded
        || UNTRUSTED_CHAIN_CODES
            .iter()
            .chain(&UNTRUSTED_CHAIN_PROSE)
            .any(|t| text.contains(t))
    {
        return vec![UNTRUSTED_CHAIN_HINT.to_owned()];
    }
    Vec::new()
}

fn flag(field: &str) -> &'static str {
    match field {
        "extraCaCerts" => "--ssl-extra-ca-certs",
        "clientCert" => "--ssl-client-cert",
        "clientKey" => "--ssl-client-key",
        "clientPassphrase" => "--ssl-client-passphrase",
        _ => "--insecure",
    }
}

pub fn resolve(layers: &Value) -> Result<Value, TlsError> {
    let layers = iterate(layers)?;
    let (mut sources, mut paths, mut warnings) = (Map::new(), Map::new(), Vec::new());
    let mut buffers = Vec::new();
    for field in PATH_FIELDS {
        let Some((layer, value)) = pick(&layers, field)? else {
            buffers.push(None);
            continue;
        };
        let label = js_string(prop(Some(layer), "label")?);
        let path = resolve_path(prop(Some(layer), "baseDir")?, value)?;
        sources.insert(field.to_owned(), Value::String(format!("{label} ({path})")));
        paths.insert(field.to_owned(), Value::String(path.clone()));
        let bytes = std::fs::read(&path).map_err(|e| {
            TlsError::Preman(
                PremanError::new(format!("cannot read {} file", flag(field))).with_details([
                    format!("set by {label}"),
                    format!("resolved to {path}"),
                    format!("reason: {}", errno(&e)),
                ]),
            )
        })?;
        buffers.push(Some(bytes));
    }
    let (extra, cert, key) = (buffers[0].take(), buffers[1].take(), buffers[2].take());
    let passphrase = pick(&layers, "clientPassphrase")?;
    if let Some((layer, _)) = passphrase {
        sources.insert("clientPassphrase".to_owned(), raw_label(layer)?);
    }
    let insecure = pick(&layers, "insecure")?;
    if let Some((layer, _)) = insecure {
        sources.insert("insecure".to_owned(), raw_label(layer)?);
    }
    let (key_flag, cert_flag) = (flag("clientKey"), flag("clientCert"));
    if key.is_some() && cert.is_none() {
        return Err(TlsError::Preman(
            PremanError::new(format!("{key_flag} needs {cert_flag}")).with_details([
                "a private key on its own cannot identify the client".to_owned(),
                format!("pass {cert_flag} <path> with the matching certificate"),
            ]),
        ));
    }
    if passphrase.is_some() && cert.is_none() {
        warnings.push(Value::String(format!(
            "{} ignored: no {cert_flag} was given",
            flag("clientPassphrase")
        )));
    }
    if let Some(cert) = &cert {
        let secret = passphrase.map(|(_, v)| v);
        usable(cert, key.as_deref().unwrap_or(cert), secret).map_err(|reason| {
            TlsError::Preman(
                PremanError::new("cannot use the supplied certificate material").with_details([
                    format!("reason: {reason}"),
                    format!(
                        "if the key is encrypted, pass {} <text>",
                        flag("clientPassphrase")
                    ),
                ]),
            )
        })?;
    }
    let buffer = |b: Option<Vec<u8>>| b.map_or_else(js::undefined, |b| json!({ "$buffer": b })); // recorded-literal: the bindings' marker for a Node Buffer
    Ok(json!({
        "extraCaCerts": buffer(extra),
        "clientCert": buffer(cert),
        "clientKey": buffer(key),
        "clientPassphrase": passphrase.map_or_else(js::undefined, |(_, v)| v.clone()),
        "insecure": insecure.is_some_and(|(_, v)| *v == Value::Bool(true)),
        "paths": paths,
        "sources": sources,
        "warnings": warnings,
    }))
}

/// `for (const layer of layers)`: an array, or a string by code point.
fn iterate(layers: &Value) -> Result<Vec<Value>, TlsError> {
    if let Value::Array(items) = layers {
        return Ok(items.clone());
    }
    let units = js::string_units(layers)
        .ok_or_else(|| TlsError::Js("layers is not iterable".to_owned()))?; // recorded-literal: V8's TypeError for `for...of` over a value that is not iterable
    Ok(char::decode_utf16(units)
        .map(|c| Value::String(c.unwrap_or(char::REPLACEMENT_CHARACTER).into()))
        .collect())
}

/// `target[name]`, `None` for `undefined`, with V8's error for reading off `null`/`undefined`.
fn prop<'a>(target: Option<&'a Value>, name: &str) -> Result<Option<&'a Value>, TlsError> {
    let nullish = match target {
        None => "undefined",
        Some(v) if js::is_undefined(v) => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Object(o)) => return Ok(o.get(name).filter(|v| !js::is_undefined(v))),
        Some(_) => return Ok(None),
    };
    Err(TlsError::Js(format!(
        "Cannot read properties of {nullish} (reading '{name}')"
    )))
}

/// The first layer that sets `field` to something other than `undefined` or `""`.
fn pick<'a>(layers: &'a [Value], field: &str) -> Result<Option<(&'a Value, &'a Value)>, TlsError> {
    for layer in layers {
        match prop(prop(Some(layer), "input")?, field)? {
            Some(value) if value.as_str() != Some("") => return Ok(Some((layer, value))),
            _ => {}
        }
    }
    Ok(None)
}

fn raw_label(layer: &Value) -> Result<Value, TlsError> {
    Ok(prop(Some(layer), "label")?
        .cloned()
        .unwrap_or_else(js::undefined))
}

/// JS `String(value)`, as a template literal formats a label.
fn js_string(value: Option<&Value>) -> String {
    let Some(value) = value.filter(|v| !js::is_undefined(v)) else {
        return "undefined".to_owned();
    };
    if let Some(units) = js::string_units(value) {
        return String::from_utf16_lossy(&units);
    }
    if let Some(n) = js::as_number(value) {
        return js::number_to_string(n);
    }
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => {
            let item = |v: &Value| {
                if v.is_null() || js::is_undefined(v) {
                    String::new()
                } else {
                    js_string(Some(v))
                }
            };
            items.iter().map(item).collect::<Vec<_>>().join(",")
        }
        _ => "[object Object]".to_owned(),
    }
}

/// Node's `validateString` message for a `path.resolve` argument.
fn path_arg(value: Option<&Value>, index: usize) -> Result<String, TlsError> {
    if let Some(units) = value.and_then(js::string_units) {
        return Ok(String::from_utf16_lossy(&units));
    }
    let received = match value.filter(|v| !js::is_undefined(v)) {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(Value::Bool(b)) => format!("type boolean ({b})"),
        Some(Value::Array(_)) => "an instance of Array".to_owned(),
        Some(v) => match js::as_number(v) {
            Some(n) if n == 0.0 && n.is_sign_negative() => "type number (-0)".to_owned(),
            Some(n) => format!("type number ({})", js::number_to_string(n)),
            None => "an instance of Object".to_owned(),
        },
    };
    Err(TlsError::Js(format!(
        "The \"paths[{index}]\" argument must be of type string. Received {received}"
    )))
}

/// Node's POSIX `path.resolve(baseDir, value)`: arguments are checked last to first, and stop
/// once one is absolute.
fn resolve_path(base: Option<&Value>, value: &Value) -> Result<String, TlsError> {
    let value = path_arg(Some(value), 1)?;
    let mut joined = value.clone();
    if !value.starts_with('/') {
        let base = path_arg(base, 0)?;
        joined = format!("{base}/{value}");
        if !base.starts_with('/') {
            let cwd = std::env::current_dir().map_err(|e| TlsError::Js(e.to_string()))?;
            joined = format!("{}/{joined}", cwd.to_string_lossy());
        }
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

fn errno(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound => "ENOENT".to_owned(),
        ErrorKind::PermissionDenied => "EACCES".to_owned(),
        ErrorKind::IsADirectory => "EISDIR".to_owned(),
        ErrorKind::NotADirectory => "ENOTDIR".to_owned(),
        _ => error.to_string(),
    }
}

/// One PEM block: its label, its `Key: value` headers, and its decoded body.
struct Block {
    label: String,
    headers: Vec<String>,
    der: Option<Vec<u8>>,
}

fn lines(pem: &[u8]) -> Vec<&[u8]> {
    pem.split(|b| *b == b'\n')
        .map(|l| l.trim_ascii_end())
        .collect()
}

fn begin_label(line: &[u8]) -> Option<&[u8]> {
    line.strip_prefix(b"-----BEGIN ")?.strip_suffix(b"-----")
}

/// OpenSSL's `PEM_read_bio` from line `at`: the block, the line after it, or `Err` for a
/// malformed one (no END line, a wrong END line). `None` means no BEGIN line is left.
fn read_block(lines: &[&[u8]], mut at: usize) -> Option<Result<(Block, usize), ()>> {
    while at < lines.len() && begin_label(lines[at]).is_none() {
        at += 1;
    }
    let label = String::from_utf8_lossy(begin_label(lines.get(at)?)?).into_owned();
    let (mut headers, mut body, mut in_header) = (Vec::new(), Vec::new(), false);
    for (i, line) in lines.iter().enumerate().skip(at + 1) {
        if let Some(end) = line.strip_prefix(b"-----END ") {
            if end != format!("{label}-----").as_bytes() || in_header {
                return Some(Err(()));
            }
            let der = base64_decode(&body);
            return Some(Ok((
                Block {
                    label,
                    headers,
                    der,
                },
                i + 1,
            )));
        }
        if i == at + 1 && line.contains(&b':') {
            in_header = true;
        }
        if in_header {
            in_header = !line.is_empty();
            if in_header {
                headers.push(String::from_utf8_lossy(line).into_owned());
            }
        } else {
            body.extend_from_slice(line);
        }
    }
    Some(Err(()))
}

fn base64_decode(body: &[u8]) -> Option<Vec<u8>> {
    use base64::Engine;
    let text: Vec<u8> = body
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    engine.decode(text).ok()
}

/// A public key reduced to what OpenSSL compares between a certificate and its private key.
#[derive(Debug, PartialEq)]
enum Public {
    Rsa {
        pss: bool,
        n: Vec<u8>,
        e: Vec<u8>,
    },
    Ec {
        curve: Vec<u8>,
        point: Option<Vec<u8>>,
    },
    Dsa,
    Ed {
        wide: bool,
        key: Option<Vec<u8>>,
    },
}

impl Public {
    /// OpenSSL checks a key only against a certificate of the same kind; a key of another kind
    /// fills its own slot.
    fn fits(&self, cert: &Self) -> bool {
        match (self, cert) {
            (
                Self::Rsa { pss, n, e },
                Self::Rsa {
                    pss: cert_pss,
                    n: cn,
                    e: ce,
                },
            ) => pss != cert_pss || (n == cn && e == ce),
            (
                Self::Ec { curve, point },
                Self::Ec {
                    curve: cc,
                    point: Some(cp),
                },
            ) => {
                curve == cc
                    && point
                        .as_ref()
                        .is_none_or(|p| x_coordinate(p) == x_coordinate(cp))
            }
            (
                Self::Ed { wide, key },
                Self::Ed {
                    wide: cert_wide,
                    key: ck,
                },
            ) => wide != cert_wide || key.is_none() || key == ck,
            _ => true,
        }
    }
}

/// An EC point's x coordinate, so a compressed and an uncompressed encoding compare equal.
fn x_coordinate(point: &[u8]) -> &[u8] {
    match point.split_first() {
        Some((4, rest)) => &rest[..rest.len() / 2],
        Some((_, rest)) => rest,
        None => point,
    }
}

fn rsa(pss: bool, der: &[u8], private: bool) -> Result<Public, String> {
    let (n, e) = if private {
        let key = pkcs1::RsaPrivateKeyRef::from_der(der).map_err(|e| e.to_string())?;
        (
            key.modulus.as_bytes().to_vec(),
            key.public_exponent.as_bytes().to_vec(),
        )
    } else {
        let key = pkcs1::RsaPublicKeyRef::from_der(der).map_err(|e| e.to_string())?;
        (
            key.modulus.as_bytes().to_vec(),
            key.public_exponent.as_bytes().to_vec(),
        )
    };
    Ok(Public::Rsa { pss, n, e })
}

/// The certificate's public key, or why OpenSSL would refuse it.
fn cert_public(der: &[u8], strict: bool) -> Result<Public, String> {
    let cert = if strict {
        x509_cert::Certificate::from_der(der)
    } else {
        SliceReader::new(der).and_then(|mut r| x509_cert::Certificate::decode(&mut r))
    };
    let spki = cert
        .map_err(|e| e.to_string())?
        .tbs_certificate()
        .subject_public_key_info()
        .clone();
    let bits = spki.subject_public_key.raw_bytes();
    let curve = || {
        spki.algorithm
            .parameters
            .as_ref()
            .and_then(|p| p.to_der().ok())
            .unwrap_or_default()
    };
    match spki.algorithm.oid.to_string().as_str() {
        OID_RSA => rsa(false, bits, false),
        OID_RSA_PSS => rsa(true, bits, false),
        OID_EC => Ok(Public::Ec {
            curve: curve(),
            point: Some(bits.to_vec()),
        }),
        OID_DSA => Ok(Public::Dsa),
        OID_ED25519 => Ok(Public::Ed {
            wide: false,
            key: Some(bits.to_vec()),
        }),
        OID_ED448 => Ok(Public::Ed {
            wide: true,
            key: Some(bits.to_vec()),
        }),
        oid => Err(format!("unknown certificate type {oid}")),
    }
}

/// A SEC1 `ECPrivateKey`, with the curve its PKCS#8 wrapper named when it names none itself.
fn ec(der: &[u8], curve: Option<Vec<u8>>, point: Option<&[u8]>) -> Result<Public, String> {
    let key = sec1::EcPrivateKey::from_der(der).map_err(|e| e.to_string())?;
    let own = key.parameters.as_ref().and_then(|p| p.to_der().ok());
    let curve = curve.or(own).ok_or("EC key names no curve")?;
    Ok(Public::Ec {
        curve,
        point: key.public_key.or(point).map(<[u8]>::to_vec),
    })
}

/// A PKCS#8 `PrivateKeyInfo`, or why it is not a usable one.
fn pkcs8_public(der: &[u8]) -> Result<Result<Public, String>, String> {
    let info = pkcs8::PrivateKeyInfoRef::from_der(der).map_err(|e| e.to_string())?;
    let (key, public) = (
        info.private_key.as_bytes(),
        info.public_key.map(|b| b.raw_bytes()),
    );
    let oid = info.algorithm.oid.to_string();
    if UNUSABLE_KEY_OIDS.contains(&oid.as_str()) {
        return Ok(Err(format!("unknown certificate type {oid}")));
    }
    let ed = |wide| Public::Ed {
        wide,
        key: public.map(<[u8]>::to_vec),
    };
    Ok(Ok(match oid.as_str() {
        OID_RSA => rsa(false, key, true)?,
        OID_RSA_PSS => rsa(true, key, true)?,
        OID_EC => ec(
            key,
            info.algorithm.parameters.and_then(|p| p.to_der().ok()),
            public,
        )?,
        OID_DSA => Public::Dsa,
        OID_ED25519 => ed(false),
        OID_ED448 => ed(true),
        _ => return Err(format!("unsupported key algorithm {oid}")),
    }))
}

/// `EVP_BytesToKey` with MD5 and one iteration: the key of a legacy `Proc-Type` PEM.
fn bytes_to_key(passphrase: &[u8], salt: &[u8], len: usize) -> Vec<u8> {
    use md5::Digest;
    let (mut key, mut block) = (Vec::new(), Vec::new());
    while key.len() < len {
        block = md5::Md5::new()
            .chain_update(&block)
            .chain_update(passphrase)
            .chain_update(salt)
            .finalize()
            .to_vec();
        key.extend_from_slice(&block);
    }
    key.truncate(len);
    key
}

fn cbc_decrypt<C: cbc::cipher::BlockCipherDecrypt + cbc::cipher::KeyInit>(
    key: &[u8],
    iv: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, String> {
    use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
    let decryptor = cbc::Decryptor::<C>::new_from_slices(key, iv).map_err(|e| e.to_string())?;
    decryptor
        .decrypt_padded_vec::<Pkcs7>(data)
        .map_err(|_| "bad decrypt".to_owned())
}

/// The body of a legacy encrypted PEM (`Proc-Type: 4,ENCRYPTED` and `DEK-Info`).
fn legacy_decrypt(
    headers: &[String],
    der: &[u8],
    passphrase: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let header = |name: &str| {
        headers
            .iter()
            .find_map(|h| h.strip_prefix(name))
            .map(str::trim)
    };
    if header("Proc-Type:") != Some("4,ENCRYPTED") {
        return Err("not proc type".to_owned());
    }
    let (cipher, iv) = header("DEK-Info:")
        .and_then(|d| d.split_once(','))
        .ok_or("bad DEK-Info")?;
    let iv: Vec<u8> = (0..iv.len() / 2)
        .map(|i| u8::from_str_radix(iv.get(2 * i..2 * i + 2).unwrap_or("x"), 16))
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let passphrase = passphrase.ok_or("bad password read")?;
    let salt = iv.get(..8).ok_or("bad iv")?;
    match cipher {
        "DES-EDE3-CBC" => {
            cbc_decrypt::<des::TdesEde3>(&bytes_to_key(passphrase, salt, 24), &iv, der)
        }
        "AES-128-CBC" => cbc_decrypt::<aes::Aes128>(&bytes_to_key(passphrase, salt, 16), &iv, der),
        "AES-192-CBC" => cbc_decrypt::<aes::Aes192>(&bytes_to_key(passphrase, salt, 24), &iv, der),
        "AES-256-CBC" => cbc_decrypt::<aes::Aes256>(&bytes_to_key(passphrase, salt, 32), &iv, der),
        _ => Err(format!("unsupported encryption {cipher}")),
    }
}

/// The DER form a decrypted private key is in, as a TLS stack takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyForm {
    Pkcs8,
    Pkcs1,
    Sec1,
}

/// The decrypted DER in one PEM block, or `Err` when the block holds no key OpenSSL would decode.
fn block_der(block: &Block, passphrase: Option<&[u8]>) -> Result<(KeyForm, Vec<u8>), String> {
    let mut der = block.der.clone().ok_or("bad base64 decode")?;
    if !block.headers.is_empty() {
        der = legacy_decrypt(&block.headers, &der, passphrase)?;
    }
    match block.label.as_str() {
        "PRIVATE KEY" => Ok((KeyForm::Pkcs8, der)),
        "ENCRYPTED PRIVATE KEY" => match pkcs8::EncryptedPrivateKeyInfoRef::from_der(&der) {
            Ok(encrypted) => {
                let plain = encrypted
                    .decrypt(passphrase.ok_or("bad password read")?)
                    .map_err(|e| e.to_string())?;
                Ok((KeyForm::Pkcs8, plain.as_bytes().to_vec()))
            }
            Err(_) => Ok((KeyForm::Pkcs8, der)),
        },
        "RSA PRIVATE KEY" if rsa(false, &der, true).is_ok() => Ok((KeyForm::Pkcs1, der)),
        "EC PRIVATE KEY" if ec(&der, None, None).is_ok() => Ok((KeyForm::Sec1, der)),
        "RSA PRIVATE KEY" | "EC PRIVATE KEY" => Ok((KeyForm::Pkcs8, der)),
        label => Err(format!("no private key in a {label} block")),
    }
}

/// The private key in one PEM block: `Err` when it holds none OpenSSL decodes, `Ok(Err)` when unusable.
fn block_key(block: &Block, passphrase: Option<&[u8]>) -> Result<Result<Public, String>, String> {
    match block_der(block, passphrase)? {
        (KeyForm::Pkcs8, der) => pkcs8_public(&der),
        (KeyForm::Pkcs1, der) => rsa(false, &der, true).map(Ok),
        (KeyForm::Sec1, der) => ec(&der, None, None).map(Ok),
    }
}

/// The certificate blocks OpenSSL reads a chain from (the leaf may be a `TRUSTED CERTIFICATE`),
/// ending with `Err` at a malformed block.
fn cert_blocks(pem: &[u8]) -> Vec<Result<Block, ()>> {
    let lines = lines(pem);
    let (mut at, mut out) = (0, Vec::new());
    while let Some(read) = read_block(&lines, at) {
        let Ok((block, next)) = read else {
            out.push(Err(()));
            break;
        };
        at = next;
        if (if out.is_empty() {
            &LEAF_LABELS[..]
        } else {
            &CHAIN_LABELS[..]
        })
        .contains(&block.label.as_str())
        {
            out.push(Ok(block));
        }
    }
    out
}

/// The first block of `key` that holds a private key, with what decoding it gave.
fn key_block(key: &[u8], secret: Option<&[u8]>) -> Option<(Block, Result<Public, String>)> {
    let lines = lines(key);
    (0..lines.len())
        .filter(|i| begin_label(lines[*i]).is_some())
        .find_map(|i| match read_block(&lines, i) {
            Some(Ok((block, _))) => block_key(&block, secret).ok().map(|public| (block, public)),
            _ => None,
        })
}

/// Every certificate in a PEM bundle as DER, the leaf first, up to the first malformed one.
pub fn pem_certificates(pem: &[u8]) -> Vec<Vec<u8>> {
    // A `TRUSTED CERTIFICATE` carries trust settings after the certificate itself.
    let decode = |der: Vec<u8>| {
        SliceReader::new(&der)
            .and_then(|mut r| x509_cert::Certificate::decode(&mut r))?
            .to_der()
    };
    cert_blocks(pem)
        .into_iter()
        .map_while(|block| decode(block.ok()?.der?).ok())
        .collect()
}

/// The private key `createSecureContext` would pick out of `key`, decrypted, as [`usable`] finds it.
pub fn pem_private_key(key: &[u8], passphrase: Option<&str>) -> Result<(KeyForm, Vec<u8>), String> {
    let secret = passphrase.map(str::as_bytes);
    let (block, _) = key_block(key, secret).ok_or("unsupported private key")?;
    block_der(&block, secret)
}

/// What `createSecureContext({ cert, key, passphrase })` refuses: a leaf and chain that do not
/// parse, no private key, a passphrase that does not open it, or a key that is not the leaf's.
pub(crate) fn usable(cert: &[u8], key: &[u8], passphrase: Option<&Value>) -> Result<(), String> {
    let passphrase = match passphrase {
        Some(Value::Null) | None => None,
        Some(v) => Some(String::from_utf16_lossy(
            &js::string_units(v).ok_or("options.passphrase must be a string")?,
        )),
    };
    let mut leaf = None;
    for block in cert_blocks(cert) {
        let block = block.map_err(|()| "bad end line")?;
        let public = cert_public(&block.der.ok_or("bad base64 decode")?, leaf.is_some())?;
        leaf.get_or_insert(public);
    }
    let leaf = leaf.ok_or("no start line")?;
    let public = key_block(key, passphrase.as_ref().map(String::as_bytes))
        .ok_or("unsupported private key")?
        .1?;
    if public.fits(&leaf) {
        Ok(())
    } else {
        Err("key values mismatch".to_owned())
    }
}

#[cfg(test)]
mod tests;

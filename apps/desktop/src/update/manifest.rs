//! The signed update manifest: port of `manifest.ts`.
//!
//! The signature is checked over the exact bytes fetched, before they are parsed: nothing an
//! attacker wrote is ever interpreted. Schema 1 is Electron's, unchanged, so one manifest can be
//! read by both builds; this build adds an optional `platform` (absent means `darwin`, the only
//! one Electron shipped), which Electron ignores as it ignores every field it does not name.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde_json::Value;

use crate::update::Target;

/// The keys a manifest may be signed with; `.github/sign-manifest.mjs` signs with one of them.
/// A list so the next rotation can ship its new key in an update signed by the old one, before the
/// release job switches over (record 054). The first key, used until 0.11.0, was lost and dropped.
pub const UPDATE_PUBLIC_KEYS: &[&str] = &[
    "-----BEGIN PUBLIC KEY-----\nMCowBQYDK2VwAyEADTyVJAM0RckmgaZgX6MQJrQTFp0Jf2+BqUiLMWTiW0M=\n-----END PUBLIC KEY-----\n",
];
pub const MANIFEST_SCHEMA: u64 = 1;
/// What a manifest without a `platform` field is for: every one Electron's release wrote.
const DEFAULT_PLATFORM: &str = "darwin";
const ASSET_URL_PREFIX: &str = "https://";
const SHA256_HEX_LENGTH: usize = 64;
/// An Ed25519 SubjectPublicKeyInfo is this fixed DER header followed by the 32 key bytes.
const ED25519_SPKI_PREFIX: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];
const ED25519_KEY_LENGTH: usize = 32;
const PEM_BOUNDARY: &str = "-----";

/// An Ed25519 public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey([u8; ED25519_KEY_LENGTH]);

impl PublicKey {
    /// The key a PEM `PUBLIC KEY` block holds, as Node's `createPublicKey` reads it.
    pub fn from_pem(pem: &str) -> Result<PublicKey, String> {
        let body: String = pem
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with(PEM_BOUNDARY))
            .collect();
        let der = STANDARD
            .decode(body)
            .map_err(|error| format!("the update key is not base64: {error}"))?;
        let key = der
            .strip_prefix(&ED25519_SPKI_PREFIX)
            .ok_or_else(|| "the update key is not an Ed25519 public key".to_owned())?;
        let bytes: [u8; ED25519_KEY_LENGTH] = key
            .try_into()
            .map_err(|_| "the update key is not an Ed25519 public key".to_owned())?;
        Ok(PublicKey(bytes))
    }

    /// The keys every release build trusts.
    pub fn release() -> Vec<PublicKey> {
        // Constants this file holds: a test proves each parses, so none is ever dropped here.
        UPDATE_PUBLIC_KEYS
            .iter()
            .filter_map(|pem| PublicKey::from_pem(pem).ok())
            .collect()
    }

    fn verifies(&self, body: &[u8], signature: &[u8]) -> bool {
        UnparsedPublicKey::new(&ED25519, &self.0)
            .verify(body, signature)
            .is_ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub asset: Asset,
    pub notes_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    Signature,
    Schema,
    Malformed,
    Architecture,
    NotNewer,
}

impl Rejection {
    /// The word `manifest.ts` names it by, which the log line quotes.
    pub fn as_str(self) -> &'static str {
        match self {
            Rejection::Signature => "signature",
            Rejection::Schema => "schema",
            Rejection::Malformed => "malformed",
            Rejection::Architecture => "architecture",
            Rejection::NotNewer => "notNewer",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejected {
    pub reason: Rejection,
    pub detail: String,
}

fn reject(reason: Rejection, detail: impl Into<String>) -> Rejected {
    Rejected {
        reason,
        detail: detail.into(),
    }
}

/// What a manifest may name and still be offered. Release builds take `https://` only; the e2e
/// build adds the loopback server its spec starts.
#[derive(Clone, Debug)]
pub struct Trust {
    pub keys: Vec<PublicKey>,
    pub asset_url_prefixes: Vec<String>,
}

impl Trust {
    pub fn release() -> Trust {
        Trust {
            keys: PublicKey::release(),
            asset_url_prefixes: vec![ASSET_URL_PREFIX.to_owned()],
        }
    }
}

/// `verifyManifest`: the manifest `body` offers, if `signature` is preman's, it is for `target`,
/// and its version is newer than `current`.
pub fn verify_manifest(
    body: &[u8],
    signature: &[u8],
    current: &str,
    target: Target,
    trust: &Trust,
) -> Result<Manifest, Rejected> {
    if !trust.keys.iter().any(|key| key.verifies(body, signature)) {
        return Err(reject(
            Rejection::Signature,
            "the update manifest was not signed by preman",
        ));
    }
    let parsed: Value =
        serde_json::from_slice(body).map_err(|_| reject(Rejection::Malformed, "the update manifest is not JSON"))?;
    if parsed.get("schema").and_then(Value::as_f64) != Some(MANIFEST_SCHEMA as f64) {
        return Err(reject(
            Rejection::Schema,
            format!("this build reads update manifests of schema {MANIFEST_SCHEMA}"),
        ));
    }
    let arch = parsed.get("arch");
    let platform = parsed.get("platform");
    let platform_matches = match platform {
        None => target.platform == DEFAULT_PLATFORM,
        Some(value) => value.as_str() == Some(target.platform),
    };
    if arch.and_then(Value::as_str) != Some(target.arch) || !platform_matches {
        let described = match platform {
            None => js_string(arch),
            Some(_) => format!("{} {}", js_string(platform), js_string(arch)),
        };
        return Err(reject(
            Rejection::Architecture,
            format!("the published update is for {described}"),
        ));
    }
    let manifest = manifest_from(&parsed, &trust.asset_url_prefixes)
        .ok_or_else(|| reject(Rejection::Malformed, "the update manifest is missing a field it needs"))?;
    if compare_versions(&manifest.version, current) != std::cmp::Ordering::Greater {
        return Err(reject(
            Rejection::NotNewer,
            format!("{} is not newer than {current}", manifest.version),
        ));
    }
    Ok(manifest)
}

/// `looksLikeManifest`, returning what it looked at.
fn manifest_from(value: &Value, url_prefixes: &[String]) -> Option<Manifest> {
    let version = value.get("version")?.as_str()?;
    Semver::parse(version)?;
    let notes_url = value.get("notesUrl")?.as_str()?;
    let asset = value.get("asset")?.as_object()?;
    let url = asset.get("url")?.as_str()?;
    if !url_prefixes.iter().any(|prefix| url.starts_with(prefix.as_str())) {
        return None;
    }
    let size = asset.get("sizeBytes")?.as_f64()?;
    if size.fract() != 0.0 || size <= 0.0 || size > u64::MAX as f64 {
        return None;
    }
    let sha256 = asset.get("sha256")?.as_str()?;
    if sha256.len() != SHA256_HEX_LENGTH || !sha256.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    Some(Manifest {
        version: version.to_owned(),
        notes_url: notes_url.to_owned(),
        asset: Asset {
            url: url.to_owned(),
            size_bytes: size as u64,
            sha256: sha256.to_owned(),
        },
    })
}

/// JavaScript's `String(value)` for the JSON values a manifest can hold, `undefined` when absent.
fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                other => js_string(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
        Some(other) => other.to_string(),
    }
}

struct Semver<'a> {
    core: [u64; 3],
    pre: Option<&'a str>,
}

impl<'a> Semver<'a> {
    /// `^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.]+))?$`
    fn parse(text: &'a str) -> Option<Semver<'a>> {
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        if let Some(pre) = pre
            && (pre.is_empty() || !pre.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.'))
        {
            return None;
        }
        let mut parts = core.split('.');
        let mut numbers = [0u64; 3];
        for slot in &mut numbers {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            // JavaScript's `Number` of a long digit run is a large float, not an error.
            *slot = part.parse().unwrap_or(u64::MAX);
        }
        if parts.next().is_some() {
            return None;
        }
        Some(Semver { core: numbers, pre })
    }
}

/// `compareVersions`: an unparsable version compares equal, so it is never offered.
pub fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (Some(a), Some(b)) = (Semver::parse(left), Semver::parse(right)) else {
        return Ordering::Equal;
    };
    match a.core.cmp(&b.core) {
        Ordering::Equal => {}
        unequal => return unequal,
    }
    match (a.pre, b.pre) {
        (x, y) if x == y => Ordering::Equal,
        (None, _) => Ordering::Greater,
        (_, None) => Ordering::Less,
        // UTF-16 code unit order, which for these ASCII strings is byte order.
        (Some(x), Some(y)) => x.cmp(y),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    pub(crate) const MAC: Target = Target {
        platform: "darwin",
        arch: "arm64",
    };
    pub(crate) const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    pub(crate) struct Signer(Ed25519KeyPair);

    impl Signer {
        pub(crate) fn new() -> Signer {
            let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("generate");
            Signer(Ed25519KeyPair::from_pkcs8(document.as_ref()).expect("parse"))
        }

        pub(crate) fn sign(&self, body: &[u8]) -> Vec<u8> {
            self.0.sign(body).as_ref().to_vec()
        }

        pub(crate) fn trust(&self) -> Trust {
            let mut der = ED25519_SPKI_PREFIX.to_vec();
            der.extend_from_slice(self.0.public_key().as_ref());
            let pem = format!(
                "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
                STANDARD.encode(der)
            );
            Trust {
                keys: vec![PublicKey::from_pem(&pem).expect("pem")],
                asset_url_prefixes: vec![ASSET_URL_PREFIX.to_owned()],
            }
        }
    }

    pub(crate) fn manifest_json(version: &str, extra: &[(&str, Value)]) -> Vec<u8> {
        let mut value = serde_json::json!({
            "schema": 1,
            "version": version,
            "arch": "arm64",
            "asset": { "url": "https://example.test/preman.zip", "sizeBytes": 4, "sha256": SHA },
            "notesUrl": "https://example.test/notes",
        });
        for (key, field) in extra {
            value[*key] = field.clone();
        }
        serde_json::to_vec_pretty(&value).expect("json")
    }

    fn rejection(result: Result<Manifest, Rejected>) -> Option<Rejection> {
        result.err().map(|rejected| rejected.reason)
    }

    #[test]
    fn given_the_release_keys_when_parsed_then_each_is_a_32_byte_ed25519_key() {
        assert!(!UPDATE_PUBLIC_KEYS.is_empty());
        for pem in UPDATE_PUBLIC_KEYS {
            assert!(PublicKey::from_pem(pem).is_ok());
        }
        assert_eq!(PublicKey::release().len(), UPDATE_PUBLIC_KEYS.len());
        assert!(PublicKey::from_pem("-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----\n").is_err());
    }

    #[test]
    fn given_a_signed_newer_manifest_when_verified_then_it_is_offered() {
        let signer = Signer::new();
        let body = manifest_json("1.3.0", &[("extra", Value::from(true))]);
        let manifest = verify_manifest(&body, &signer.sign(&body), "1.2.3", MAC, &signer.trust()).expect("accepted");
        assert_eq!(manifest.version, "1.3.0");
        assert_eq!(manifest.asset.size_bytes, 4);
        assert_eq!(manifest.notes_url, "https://example.test/notes");
    }

    #[test]
    fn given_a_tampered_body_or_another_key_when_verified_then_the_signature_is_refused() {
        let signer = Signer::new();
        let body = manifest_json("1.3.0", &[]);
        let signature = signer.sign(&body);
        let mut tampered = body.clone();
        tampered.push(b' ');
        assert_eq!(
            rejection(verify_manifest(&tampered, &signature, "1.2.3", MAC, &signer.trust())),
            Some(Rejection::Signature)
        );
        assert_eq!(
            rejection(verify_manifest(&body, &signature, "1.2.3", MAC, &Signer::new().trust())),
            Some(Rejection::Signature)
        );
        assert_eq!(
            rejection(verify_manifest(&body, &signature, "1.2.3", MAC, &Trust::release())),
            Some(Rejection::Signature)
        );
    }

    #[test]
    fn given_two_trusted_keys_when_either_signs_then_the_manifest_is_offered() {
        let (old, new) = (Signer::new(), Signer::new());
        let trust = Trust {
            keys: [old.trust().keys, new.trust().keys].concat(),
            asset_url_prefixes: vec![ASSET_URL_PREFIX.to_owned()],
        };
        let body = manifest_json("1.3.0", &[]);
        for signer in [&old, &new] {
            assert!(verify_manifest(&body, &signer.sign(&body), "1.2.3", MAC, &trust).is_ok());
        }
        assert_eq!(
            rejection(verify_manifest(&body, &Signer::new().sign(&body), "1.2.3", MAC, &trust)),
            Some(Rejection::Signature)
        );
    }

    #[test]
    fn given_a_signed_manifest_of_another_schema_or_machine_when_verified_then_each_is_named() {
        let signer = Signer::new();
        let check = |body: Vec<u8>, target: Target| {
            verify_manifest(&body, &signer.sign(&body), "1.2.3", target, &signer.trust()).err()
        };
        let schema = check(manifest_json("1.3.0", &[("schema", Value::from(2))]), MAC).expect("rejected");
        assert_eq!(schema.reason, Rejection::Schema);
        assert_eq!(schema.detail, "this build reads update manifests of schema 1");
        let x64 = check(manifest_json("1.3.0", &[("arch", Value::from("x64"))]), MAC).expect("rejected");
        assert_eq!(x64.reason, Rejection::Architecture);
        assert_eq!(x64.detail, "the published update is for x64");
        let windows = Target {
            platform: "win32",
            arch: "x64",
        };
        let mac_for_windows =
            check(manifest_json("1.3.0", &[("arch", Value::from("x64"))]), windows).expect("rejected");
        assert_eq!(mac_for_windows.reason, Rejection::Architecture);
        let for_windows = manifest_json(
            "1.3.0",
            &[("arch", Value::from("x64")), ("platform", Value::from("win32"))],
        );
        assert!(check(for_windows.clone(), windows).is_none());
        let windows_on_mac = check(for_windows, Target { arch: "x64", ..MAC }).expect("rejected");
        assert_eq!(windows_on_mac.detail, "the published update is for win32 x64");
    }

    #[test]
    fn given_the_running_an_older_or_a_prerelease_version_when_verified_then_it_is_not_newer() {
        let signer = Signer::new();
        for (version, current) in [("1.2.3", "1.2.3"), ("1.2.0", "1.2.3"), ("1.3.0-rc.1", "1.3.0")] {
            let body = manifest_json(version, &[]);
            let result = verify_manifest(&body, &signer.sign(&body), current, MAC, &signer.trust());
            assert_eq!(rejection(result), Some(Rejection::NotNewer), "{version} over {current}");
        }
        let body = manifest_json("1.2.0", &[]);
        let detail = verify_manifest(&body, &signer.sign(&body), "1.2.3", MAC, &signer.trust())
            .err()
            .map(|rejected| rejected.detail);
        assert_eq!(detail.as_deref(), Some("1.2.0 is not newer than 1.2.3"));
    }

    #[test]
    fn given_garbage_when_verified_then_unsigned_is_a_signature_and_signed_is_malformed() {
        let signer = Signer::new();
        assert_eq!(
            rejection(verify_manifest(b"not json", &[0; 64], "1.2.3", MAC, &signer.trust())),
            Some(Rejection::Signature)
        );
        assert_eq!(
            rejection(verify_manifest(
                b"not json",
                &signer.sign(b"not json"),
                "1.2.3",
                MAC,
                &signer.trust()
            )),
            Some(Rejection::Malformed)
        );
        let insecure = serde_json::json!({
            "schema": 1, "version": "1.3.0", "arch": "arm64", "notesUrl": "n",
            "asset": { "url": "http://example.test/preman.zip", "sizeBytes": 4, "sha256": SHA },
        })
        .to_string();
        assert_eq!(
            rejection(verify_manifest(
                insecure.as_bytes(),
                &signer.sign(insecure.as_bytes()),
                "1.2.3",
                MAC,
                &signer.trust()
            )),
            Some(Rejection::Malformed)
        );
    }

    #[test]
    fn given_versions_when_compared_then_prereleases_sort_below_their_release() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        assert_eq!(compare_versions("1.10.0", "1.9.9"), Greater);
        assert_eq!(compare_versions("1.3.0", "1.3.0-rc.1"), Greater);
        assert_eq!(compare_versions("1.3.0-rc.1", "1.3.0-rc.2"), Less);
        assert_eq!(compare_versions("1.3", "1.2.0"), Equal);
        assert_eq!(compare_versions("1.3.0-", "1.2.0"), Equal);
    }
}

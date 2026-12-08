//! A new `.flow` file, written the way Postman's Local Mode exports one (decision 104): the same
//! keys in the same order, tab-indented, every map empty until the canvas fills it.

use std::time::{SystemTime, UNIX_EPOCH};

use preman_errors::PremanError;
use preman_workspace::atomic::write_file_atomic;
use preman_workspace::path;
use preman_workspace::paths::{FLOW_SUFFIX, flow_path_for, flows_dir_for, sanitise_segment};
use serde::Serialize;
use serde_json::ser::{PrettyFormatter, Serializer};
use serde_json::{Value, json};

use crate::flow_tree::refuse_taken;
use crate::fs::{io_error, usage};

const FLOW_INDENT: &[u8] = b"\t";
const EXPORTED_USING: &str = "Postman/Local Mode";
const FLOW_VERSION: u32 = 1;
const SECONDS_PER_DAY: u64 = 86_400;
const SECONDS_PER_HOUR: u64 = 3600;
const SECONDS_PER_MINUTE: u64 = 60;
const MS_PER_SECOND: u64 = 1000;
const UUID_BYTES: usize = 16;
/// RFC 4122 version 4: the version nibble and the variant bits.
const UUID_VERSION: u8 = 0x40;
const UUID_VARIANT: u8 = 0x80;
const LOW_NIBBLE: u8 = 0x0f;
const LOW_SIX_BITS: u8 = 0x3f;
const NAME_KEY: &str = "name";
const INFO_KEY: &str = "info";
const POSTMAN_ID_KEY: &str = "_postman_id";
const COPY_SUFFIX: &str = "copy";
const NOT_AN_OBJECT: &str = "a flow file is a JSON object";

/// Writes `<name>.flow` into `dir`, `postman/flows` or one of its folders when `None`
/// (decision 116), and answers its path.
pub fn create_flow_file(root: &str, dir: Option<&str>, name: &str) -> Result<String, PremanError> {
    let clean = sanitise_segment(name)?;
    let dir = dir.map_or_else(|| flows_dir_for(root), str::to_owned);
    std::fs::create_dir_all(&dir).map_err(|e| io_error(&e, "mkdir", &dir))?;
    let file = flow_path_for(&dir, &clean)?;
    write_file_atomic(&file, &skeleton(&clean, &uuid()?, &now_iso()))?;
    Ok(file)
}

/// Writes a copy of the flow at `target` beside it, `<name> copy.flow`, with its own name and id,
/// and answers its path.
pub fn duplicate_flow_file(target: &str) -> Result<String, PremanError> {
    let text = std::fs::read_to_string(target).map_err(|e| io_error(&e, "read", target))?;
    let base = path::basename(target);
    let stem = base.strip_suffix(FLOW_SUFFIX).unwrap_or(&base);
    let mut doc: Value = serde_json::from_str(&text)
        .map_err(|error| usage(format!("{stem} is not a flow"), [error.to_string()]))?;
    let Some(fields) = doc.as_object_mut() else {
        return Err(usage(format!("{stem} is not a flow"), [NOT_AN_OBJECT]));
    };
    let name = fields
        .get(NAME_KEY)
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(stem)
        .to_owned();
    let file = flow_path_for(&path::dirname(target), &format!("{name} {COPY_SUFFIX}"))?;
    let copy = path::basename(&file);
    let copy = copy.strip_suffix(FLOW_SUFFIX).unwrap_or(&copy).to_owned();
    fields.insert(NAME_KEY.to_owned(), Value::String(copy));
    if let Some(info) = fields.get_mut(INFO_KEY).and_then(Value::as_object_mut) {
        info.insert(POSTMAN_ID_KEY.to_owned(), Value::String(uuid()?));
    }
    write_file_atomic(&file, &pretty(&doc))?;
    Ok(file)
}

/// Renames the flow at `target` to `<name>.flow` beside it and writes `name` into it, every other
/// byte as it was (record 069), and answers its path. A name another flow beside it has is
/// refused (decision 116); `root` names where it is in that error.
pub fn rename_flow_file(root: &str, target: &str, name: &str) -> Result<String, PremanError> {
    let clean = sanitise_segment(name)?;
    let text = std::fs::read_to_string(target).map_err(|e| io_error(&e, "read", target))?;
    let base = path::basename(target);
    let stem = base.strip_suffix(FLOW_SUFFIX).unwrap_or(&base);
    let span = top_level_string(&text, NAME_KEY)
        .map_err(|reason| usage(format!("{stem} is not a flow"), [reason]))?;
    let next = path::join(&[&path::dirname(target), &format!("{clean}{FLOW_SUFFIX}")]);
    refuse_taken(root, target, &next)?;
    if let Some((start, end)) = span {
        let quoted = serde_json::to_string(&clean).expect("a string always serializes");
        let renamed = format!("{}{quoted}{}", &text[..start], &text[end..]);
        // Write through the old path first: a failure then leaves one intact file, not two.
        write_file_atomic(target, &renamed)?;
    }
    if next != target {
        std::fs::rename(target, &next).map_err(|e| io_error(&e, "rename", target))?;
    }
    Ok(next)
}

/// The byte span of the string a top-level `key` holds, quotes included; `None` when the object
/// has no such key or holds something else there.
fn top_level_string(text: &str, key: &str) -> Result<Option<(usize, usize)>, String> {
    serde_json::from_str::<Value>(text)
        .map_err(|error| error.to_string())?
        .as_object()
        .ok_or_else(|| NOT_AN_OBJECT.to_owned())?;
    let bytes = text.as_bytes();
    let mut at = skip_space(bytes, 0) + 1;
    loop {
        at = skip_space(bytes, at);
        if bytes.get(at) != Some(&b'"') {
            return Ok(None);
        }
        let key_end = value_end(bytes, at);
        let found: String = serde_json::from_str(&text[at..key_end]).map_err(|e| e.to_string())?;
        at = skip_space(bytes, key_end) + 1;
        let start = skip_space(bytes, at);
        let end = value_end(bytes, start);
        if found == key {
            return Ok((bytes.get(start) == Some(&b'"')).then_some((start, end)));
        }
        at = skip_space(bytes, end) + 1;
    }
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

/// Where the JSON value starting at `at` ends, in text serde already found valid.
fn value_end(bytes: &[u8], mut at: usize) -> usize {
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    while let Some(&byte) = bytes.get(at) {
        at += 1;
        if quoted {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => {
                    quoted = false;
                    if depth == 0 {
                        return at;
                    }
                }
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => quoted = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' if depth == 0 => return at - 1,
            b'}' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return at;
                }
            }
            b',' if depth == 0 => return at - 1,
            _ if depth == 0 && byte.is_ascii_whitespace() => return at - 1,
            _ => {}
        }
    }
    at
}

/// Postman's empty flow, as `flow-file` reads it back.
#[must_use]
pub fn skeleton(name: &str, id: &str, exported_at: &str) -> String {
    let doc = json!({
        "version": FLOW_VERSION,
        "name": name,
        "description": "",
        "flow": {
            "description": "",
            "nodes": {},
            "connections": {},
            "annotations": {},
            "groups": {},
            "webhook": { "payloadContent": "body-only", "responseType": "default" },
            "forms": {},
            "modules": {},
            "io": {},
            "ports": {},
            "meta": {},
            "scenes": {},
            "scenarios": {},
            "config": { "definitions": {}, "constants": {} }
        },
        "lockbox": {},
        "info": { "_postman_id": id },
        "_postman_exported_at": exported_at,
        "_postman_exported_using": EXPORTED_USING,
    });
    pretty(&doc)
}

/// Tab-indented with a final newline, as Postman writes a flow.
fn pretty(doc: &Value) -> String {
    let mut out = Vec::new();
    let mut serializer =
        Serializer::with_formatter(&mut out, PrettyFormatter::with_indent(FLOW_INDENT));
    doc.serialize(&mut serializer)
        .expect("a JSON value always serializes");
    let mut text = String::from_utf8(out).expect("serde_json writes UTF-8");
    text.push('\n');
    text
}

fn uuid() -> Result<String, PremanError> {
    let mut bytes = [0u8; UUID_BYTES];
    getrandom::fill(&mut bytes)
        .map_err(|error| usage("cannot draw a flow id", [error.to_string()]))?;
    bytes[6] = (bytes[6] & LOW_NIBBLE) | UUID_VERSION;
    bytes[8] = (bytes[8] & LOW_SIX_BITS) | UUID_VARIANT;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// `new Date().toISOString()`.
fn now_iso() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(0));
    iso_from_ms(ms)
}

/// `new Date(ms).toISOString()`.
pub fn iso_from_ms(ms: u64) -> String {
    let seconds = ms / MS_PER_SECOND;
    let days = seconds / SECONDS_PER_DAY;
    let of_day = seconds % SECONDS_PER_DAY;
    let (year, month, day) = civil_from_days(i64::try_from(days).unwrap_or(0));
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / SECONDS_PER_HOUR,
        of_day / SECONDS_PER_MINUTE % SECONDS_PER_MINUTE,
        of_day % SECONDS_PER_MINUTE,
        ms % MS_PER_SECOND
    )
}

/// Howard Hinnant's `civil_from_days`: the proleptic Gregorian date `days` after 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (
        year,
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

/// What a flow's reference names among the workspace's flows.
#[derive(Debug, PartialEq, Eq)]
pub enum FlowMatch {
    One(usize),
    None,
    /// Every flow the reference could mean, in the order given: never a guess between them.
    Many(Vec<usize>),
}

/// The flow `given` names among `flows` (each its catalog id and its name): its id, or else its
/// file name with or without `.flow`, or its name. A file name and another flow's name that
/// both fit are as ambiguous as two flows of one name.
pub fn match_flow(flows: &[(&str, &str)], given: &str) -> FlowMatch {
    if let Some(at) = flows.iter().position(|(id, _)| *id == given) {
        return FlowMatch::One(at);
    }
    let bare = given.strip_suffix(FLOW_SUFFIX).unwrap_or(given);
    let fits: Vec<usize> = flows
        .iter()
        .enumerate()
        .filter(|(_, (id, name))| {
            let stem = id
                .rsplit('/')
                .next()
                .and_then(|file| file.strip_suffix(FLOW_SUFFIX));
            stem == Some(bare) || *name == given
        })
        .map(|(at, _)| at)
        .collect();
    match fits.as_slice() {
        [] => FlowMatch::None,
        [one] => FlowMatch::One(*one),
        _ => FlowMatch::Many(fits),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLOWS: [(&str, &str); 3] = [
        ("postman/flows/login.flow", "Login"),
        ("postman/flows/checkout.flow", "login"),
        ("postman/flows/refund.flow", "Refund"),
    ];

    #[test]
    fn given_a_file_name_another_flow_is_named_when_matched_then_both_are_the_answer() {
        assert_eq!(match_flow(&FLOWS, "login"), FlowMatch::Many(vec![0, 1]));
        assert_eq!(match_flow(&FLOWS, "login.flow"), FlowMatch::One(0));
        assert_eq!(match_flow(&FLOWS, "Refund"), FlowMatch::One(2));
        assert_eq!(match_flow(&FLOWS, "refund"), FlowMatch::One(2));
        assert_eq!(
            match_flow(&FLOWS, "postman/flows/checkout.flow"),
            FlowMatch::One(1)
        );
        assert_eq!(match_flow(&FLOWS, "pay"), FlowMatch::None);
    }

    #[test]
    fn given_a_time_when_formatted_then_it_reads_like_to_iso_string() {
        assert_eq!(iso_from_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_from_ms(1_764_493_964_512), "2025-11-30T09:12:44.512Z");
    }

    #[test]
    fn given_a_flow_when_renamed_then_only_its_name_and_file_change() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let from = dir.path().join("Checkout.flow");
        let text = "{\r\n\t\"version\": 1,\r\n\t\"name\": \"Check\\\"out\",\r\n\t\"flow\": {\"name\": \"inner\"}\r\n}\r\n";
        std::fs::write(&from, text).expect("written");
        let root = dir.path().to_string_lossy();
        let to = rename_flow_file(&root, &from.to_string_lossy(), "Pay now").expect("renamed");
        assert!(to.ends_with("Pay now.flow"), "{to}");
        assert!(!from.exists());
        assert_eq!(
            std::fs::read_to_string(&to).expect("read"),
            text.replace("\"Check\\\"out\"", "\"Pay now\""),
        );
    }

    #[test]
    fn given_a_flow_without_a_name_when_renamed_then_only_its_file_moves() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let from = dir.path().join("Old.flow");
        let text = "{ \"flow\": { \"name\": [1, 2] }, \"version\": 1 }\n";
        std::fs::write(&from, text).expect("written");
        let root = dir.path().to_string_lossy();
        let to = rename_flow_file(&root, &from.to_string_lossy(), "New").expect("renamed");
        assert_eq!(std::fs::read_to_string(&to).expect("read"), text);
    }

    #[test]
    fn given_a_drawn_id_when_formatted_then_it_is_a_version_four_uuid() {
        let id = uuid().expect("an id");
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }

    #[test]
    fn given_the_skeleton_when_parsed_then_it_has_postmans_keys_in_order() {
        let text = skeleton("Checkout", "id", "2026-01-01T00:00:00.000Z");
        let doc: Value = serde_json::from_str(&text).expect("JSON");
        let keys: Vec<&str> = doc
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "version",
                "name",
                "description",
                "flow",
                "lockbox",
                "info",
                "_postman_exported_at",
                "_postman_exported_using"
            ]
        );
        assert!(text.starts_with("{\n\t\"version\": 1,\n\t\"name\": \"Checkout\","));
        assert_eq!(doc["flow"]["nodes"], json!({}));
    }
}

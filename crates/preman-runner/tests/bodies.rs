//! `test/bodies.test.ts`, ported (ADR-028).
#![allow(non_snake_case)]

use core_errors_rs::PremanError;
use core_runner_rs::BodyStore;

const PREVIEW_BYTES: usize = 256 * 1024;
const FORMAT_LIMIT_BYTES: usize = 2 * 1024 * 1024;
const BODY_RETENTION: usize = 20;
const JSON_TYPE: &str = "application/json";
const SEARCH_LIMIT: u64 = 500;
const SEARCH_PREVIEW_CHARS: usize = 200;
const MINIFIED_BODY_BYTES: usize = 50 * 1024 * 1024;
const NEEDLE: &str = "needle";
/// Three bytes in UTF-8, so any window boundary inside one is a split codepoint.
const SNOWMAN: &str = "\u{2603}";

type Result<T = ()> = std::result::Result<T, PremanError>;

fn body(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn json_type() -> Option<String> {
    Some(JSON_TYPE.to_owned())
}

#[test]
fn givenSmallResponse_whenPublished_thenPreviewIsCompleteAndNotTruncated() {
    let mut store = BodyStore::new();
    let published = store.publish(body("{\"ok\":true}"), json_type());
    assert_eq!(published.preview, "{\"ok\":true}");
    assert!(!published.truncated);
    assert_eq!(published.byte_length, 11);
    assert_eq!(published.content_type.as_deref(), Some(JSON_TYPE));
}

#[test]
fn givenLargeResponse_whenPublished_thenPreviewIsCappedAndTruncatedIsTrue() {
    let mut store = BodyStore::new();
    let published = store.publish(vec![b'a'; PREVIEW_BYTES + 1], Some("text/plain".into()));
    assert_eq!(published.byte_length, (PREVIEW_BYTES + 1) as u64);
    assert_eq!(published.preview.len(), PREVIEW_BYTES);
    assert!(published.truncated);
}

#[test]
fn givenEmptyResponse_whenPublished_thenPreviewIsEmptyAndComplete() {
    let mut store = BodyStore::new();
    let published = store.publish(Vec::new(), None);
    assert_eq!(published.preview, "");
    assert!(!published.truncated);
    assert_eq!(published.byte_length, 0);
}

#[test]
fn givenHandle_whenWindowSpansMultibyteChar_thenSliceIsValidUtf8() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body(&SNOWMAN.repeat(4)), None);
    let first = store.window(&handle, 0, 4)?;
    assert_eq!(first.text, SNOWMAN);
    assert_eq!(first.next_offset, 3);
    assert!(!first.eof);
    let second = store.window(&handle, first.next_offset, 12)?;
    assert_eq!(second.text, SNOWMAN.repeat(3));
    assert!(second.eof);
    Ok(())
}

#[test]
fn givenOffsetInsideACodepoint_whenWindowed_thenStartMovesToTheBoundary() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body(&format!("{SNOWMAN}ok")), None);
    let window = store.window(&handle, 1, 16)?;
    assert_eq!(window.offset, 3);
    assert_eq!(window.text, "ok");
    Ok(())
}

#[test]
fn givenWindowsWalkedToTheEnd_whenConcatenated_thenTheWholeBodyIsRecovered() -> Result {
    let mut store = BodyStore::new();
    let text = format!("{SNOWMAN}line one\nline two{SNOWMAN}\n");
    let handle = store.put(body(&text), None);
    let mut offset = 0;
    let mut seen = String::new();
    loop {
        let window = store.window(&handle, offset, 5)?;
        seen.push_str(&window.text);
        if window.eof {
            break;
        }
        assert!(window.next_offset > offset);
        offset = window.next_offset;
    }
    assert_eq!(seen, text);
    Ok(())
}

#[test]
fn givenOffsetPastTheEnd_whenWindowed_thenEmptyAndEof() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body("short"), None);
    let window = store.window(&handle, 500, 10)?;
    assert_eq!(window.text, "");
    assert!(window.eof);
    Ok(())
}

#[test]
fn givenFindInLargeBody_whenSearching_thenEngineReturnsMatchOffsets() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body("alpha\nbeta needle\ngamma\nneedle again\n"), None);
    let matches = store.search(&handle, "needle", None)?;
    assert_eq!(matches.iter().map(|m| m.line).collect::<Vec<_>>(), [2, 4]);
    assert_eq!(
        matches.iter().map(|m| m.offset).collect::<Vec<_>>(),
        [11, 24]
    );
    assert_eq!(matches[0].preview, "beta needle");
    Ok(())
}

#[test]
fn givenMatchOffset_whenWindowedFromIt_thenTheQueryIsAtTheStart() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body(&format!("{SNOWMAN}padding\nfindme here")), None);
    let matches = store.search(&handle, "findme", None)?;
    let found = matches.first().map_or(u64::MAX, |m| m.offset);
    assert_eq!(store.window(&handle, found, 6)?.text, "findme");
    Ok(())
}

#[test]
fn givenLimit_whenSearching_thenNoMoreThanThatManyMatches() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body(&"x".repeat(50)), None);
    assert_eq!(store.search(&handle, "x", Some(5))?.len(), 5);
    Ok(())
}

#[test]
fn givenMinifiedBody_whenSearching_thenEachPreviewIsBoundedAndShowsItsHit() -> Result {
    let mut store = BodyStore::new();
    let fill = format!("{{\"{NEEDLE}\":1}},");
    let bytes: Vec<u8> = fill.bytes().cycle().take(MINIFIED_BODY_BYTES).collect();
    let handle = store.put(bytes, json_type());
    let matches = store.search(&handle, NEEDLE, Some(SEARCH_LIMIT))?;
    assert_eq!(matches.len() as u64, SEARCH_LIMIT);
    for found in matches {
        assert_eq!(found.line, 1);
        assert!(found.preview.encode_utf16().count() <= SEARCH_PREVIEW_CHARS);
        assert!(found.preview.contains(NEEDLE));
    }
    Ok(())
}

#[test]
fn givenHitFarIntoALongLine_whenSearching_thenThePreviewStartsJustBeforeIt() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body(&format!("first\n{}{NEEDLE}", "a".repeat(5000))), None);
    let matches = store.search(&handle, NEEDLE, None)?;
    assert_eq!(matches[0].line, 2);
    assert!(matches[0].preview.ends_with(NEEDLE));
    Ok(())
}

#[test]
fn givenEmptyQuery_whenSearching_thenNoMatches() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body("anything"), None);
    assert!(store.search(&handle, "", None)?.is_empty());
    Ok(())
}

#[test]
fn givenJsonBody_whenFormatted_thenItIsIndented() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(body("{\"a\":1,\"b\":[2]}"), json_type());
    assert_eq!(
        store.format(&handle)?,
        "{\n  \"a\": 1,\n  \"b\": [\n    2\n  ]\n}"
    );
    Ok(())
}

#[test]
fn givenNonJsonBody_whenFormatted_thenItComesBackUnchanged() -> Result {
    let mut store = BodyStore::new();
    let handle = store.put(
        body("<html><body>hi</body></html>"),
        Some("text/html".into()),
    );
    assert_eq!(store.format(&handle)?, "<html><body>hi</body></html>");
    Ok(())
}

#[test]
fn givenBodyAboveFormatLimit_whenFormat_thenPremanError() {
    let mut store = BodyStore::new();
    let handle = store.put(vec![b' '; FORMAT_LIMIT_BYTES + 1], json_type());
    let error = store.format(&handle).err().map(|e| e.message);
    assert_eq!(
        error.as_deref(),
        Some("this response is too large to pretty-print (2097153 bytes)")
    );
}

#[test]
fn givenMoreBodiesThanRetained_whenReadingTheOldest_thenPremanErrorNamesTheHandle() {
    let mut store = BodyStore::new();
    let first = store.put(body("first"), None);
    for n in 0..BODY_RETENTION {
        store.put(body(&format!("body {n}")), None);
    }
    assert_eq!(store.size(), BODY_RETENTION);
    let error = store.head(&first).err();
    assert_eq!(
        error.as_ref().map(|e| e.message.as_str()),
        Some("response body body-1 is no longer available")
    );
    assert_eq!(
        error.map(|e| e.details).unwrap_or_default(),
        [
            "the last 20 response bodies are kept",
            "send the request again to see it"
        ]
    );
}

#[test]
fn givenAnOldBodyStillBeingRead_whenNewOnesArrive_thenItIsNotEvicted() -> Result {
    let mut store = BodyStore::new();
    let watched = store.put(body("watched"), None);
    for n in 0..BODY_RETENTION - 1 {
        store.put(body(&format!("body {n}")), None);
        assert_eq!(store.head(&watched)?.byte_length, 7);
    }
    store.put(body("one more"), None);
    assert_eq!(store.head(&watched)?.byte_length, 7);
    Ok(())
}

#[test]
fn givenReleasedHandle_whenRead_thenPremanError() {
    let mut store = BodyStore::new();
    let handle = store.put(body("gone soon"), None);
    store.release(&handle);
    assert_eq!(store.size(), 0);
    assert!(store.head(&handle).is_err());
}

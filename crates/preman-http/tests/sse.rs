//! `test/sse.test.ts`, ported (ADR-028): the server-sent events reader, exercised without a
//! socket. Most of these assert a chunk boundary rather than a syntax, because a stream arrives
//! split wherever the network felt like splitting it.

use core_http_rs::port::sse::{SseFrame, SseParser, is_event_stream};

const AT: f64 = 1_700_000_000_000.0;
const LATER: f64 = AT + 5.0;
const NO_FRAMES: usize = 0;
const ONE_FRAME: usize = 1;
const TWO_FRAMES: usize = 2;
const FIRST: usize = 0;
const SECOND: usize = 1;
const FIRST_SEQ: u64 = 1;
const SECOND_SEQ: u64 = 2;

fn feed(parser: &mut SseParser, text: &str) -> Vec<SseFrame> {
    feed_at(parser, text, AT)
}

fn feed_at(parser: &mut SseParser, text: &str, at: f64) -> Vec<SseFrame> {
    parser.push(text.as_bytes(), at)
}

/// Push the whole text as one chunk and close, the way a short stream behaves.
fn read(text: &str) -> Vec<SseFrame> {
    let mut parser = SseParser::new();
    let mut frames = feed(&mut parser, text);
    frames.extend(parser.end(LATER));
    frames
}

// reading a text/event-stream

#[test]
fn given_one_block_when_read_then_dispatches_one_frame() {
    let frames = read("data: hello\n\n");
    assert_eq!(frames.len(), ONE_FRAME);
    assert_eq!(frames[FIRST].data, "hello");
    assert_eq!(frames[FIRST].seq, FIRST_SEQ);
    assert_eq!(frames[FIRST].at, AT);
}

#[test]
fn given_several_data_lines_when_read_then_joins_them_with_newlines() {
    let frames = read("data: one\ndata: two\ndata: three\n\n");
    assert_eq!(frames[FIRST].data, "one\ntwo\nthree");
}

#[test]
fn given_named_event_when_read_then_carries_the_name_and_clears_it_afterwards() {
    let frames = read("event: delta\ndata: a\n\ndata: b\n\n");
    assert_eq!(frames.len(), TWO_FRAMES);
    assert_eq!(frames[FIRST].event, "delta");
    assert_eq!(frames[SECOND].event, "");
    assert_eq!(frames[SECOND].seq, SECOND_SEQ);
}

#[test]
fn given_an_id_when_later_frame_omits_it_then_the_id_persists() {
    let frames = read("id: 7\ndata: a\n\ndata: b\n\n");
    assert_eq!(frames[FIRST].id, "7");
    assert_eq!(frames[SECOND].id, "7");
}

#[test]
fn given_id_containing_nul_when_read_then_the_id_is_ignored() {
    let frames = read("id: bad\u{0}id\ndata: a\n\n");
    assert_eq!(frames[FIRST].id, "");
}

#[test]
fn given_keep_alive_comments_when_read_then_nothing_is_dispatched() {
    assert_eq!(read(": ping\n\n: ping\n\n").len(), NO_FRAMES);
}

#[test]
fn given_retry_field_when_read_then_it_is_not_mistaken_for_data() {
    let frames = read("retry: 3000\ndata: a\n\n");
    assert_eq!(frames.len(), ONE_FRAME);
    assert_eq!(frames[FIRST].data, "a");
}

#[test]
fn given_field_with_no_colon_when_read_then_the_value_is_empty() {
    let frames = read("data\n\n");
    assert_eq!(frames[FIRST].data, "");
}

#[test]
fn given_value_with_two_leading_spaces_when_read_then_only_one_is_syntax() {
    let frames = read("data:  spaced\n\n");
    assert_eq!(frames[FIRST].data, " spaced");
}

#[test]
fn given_unknown_field_when_read_then_it_is_ignored() {
    let frames = read("banana: yes\ndata: a\n\n");
    assert_eq!(frames[FIRST].data, "a");
}

#[test]
fn given_blank_lines_only_when_read_then_nothing_is_dispatched() {
    assert_eq!(read("\n\n\n\n").len(), NO_FRAMES);
}

#[test]
fn given_event_without_data_when_read_then_nothing_is_dispatched() {
    assert_eq!(read("event: ready\n\n").len(), NO_FRAMES);
}

// reading a stream split across chunks

#[test]
fn given_chunk_split_mid_line_when_read_then_the_frame_is_whole() {
    let mut parser = SseParser::new();
    assert_eq!(feed(&mut parser, "data: hel").len(), NO_FRAMES);
    let frames = feed_at(&mut parser, "lo\n\n", LATER);
    assert_eq!(frames[FIRST].data, "hello");
    assert_eq!(frames[FIRST].at, LATER);
}

#[test]
fn given_chunk_split_between_cr_and_lf_when_read_then_the_blank_line_is_not_doubled() {
    let mut parser = SseParser::new();
    let first = feed(&mut parser, "data: hello\r\n\r");
    assert_eq!(first.len(), NO_FRAMES);
    assert_eq!(feed(&mut parser, "\n").len(), ONE_FRAME);
}

#[test]
fn given_chunk_split_inside_a_codepoint_when_read_then_the_character_survives() {
    let text = "data: 😀\n\n";
    let bytes = text.as_bytes();
    let cut = text.find('😀').unwrap_or_default() + 2;
    let mut parser = SseParser::new();
    parser.push(&bytes[..cut], AT);
    let frames = parser.push(&bytes[cut..], AT);
    assert_eq!(frames[FIRST].data, "😀");
}

#[test]
fn given_byte_order_mark_when_read_then_it_is_not_part_of_the_first_field() {
    let frames = read("\u{feff}data: hello\n\n");
    assert_eq!(frames[FIRST].data, "hello");
}

#[test]
fn given_byte_order_mark_split_from_the_rest_when_read_then_it_is_still_stripped() {
    let text = "\u{feff}data: hello\n\n";
    let bytes = text.as_bytes();
    let mut parser = SseParser::new();
    parser.push(&bytes[..1], AT);
    let frames = parser.push(&bytes[1..], AT);
    assert_eq!(frames[FIRST].data, "hello");
}

#[test]
fn given_carriage_returns_only_when_read_then_they_terminate_lines() {
    assert_eq!(read("data: a\r\rdata: b\r\r").len(), TWO_FRAMES);
}

// closing a text/event-stream

#[test]
fn given_block_without_trailing_blank_line_when_ended_then_it_is_still_dispatched() {
    let mut parser = SseParser::new();
    assert_eq!(feed(&mut parser, "data: last").len(), NO_FRAMES);
    let frames = parser.end(LATER);
    assert_eq!(frames.len(), ONE_FRAME);
    assert_eq!(frames[FIRST].data, "last");
    assert_eq!(frames[FIRST].at, LATER);
}

#[test]
fn given_nothing_pending_when_ended_then_no_frame_is_invented() {
    let mut parser = SseParser::new();
    feed(&mut parser, "data: a\n\n");
    assert_eq!(parser.end(LATER).len(), NO_FRAMES);
}

#[test]
fn given_empty_stream_when_ended_then_nothing_is_dispatched() {
    assert_eq!(read("").len(), NO_FRAMES);
}

// recognising the media type

#[test]
fn given_event_stream_with_charset_when_checked_then_it_is_a_stream() {
    assert!(is_event_stream(Some("text/event-stream; charset=utf-8")));
}

#[test]
fn given_mixed_case_and_padding_when_checked_then_it_is_a_stream() {
    assert!(is_event_stream(Some("  Text/Event-Stream  ")));
}

#[test]
fn given_json_when_checked_then_it_is_not_a_stream() {
    assert!(!is_event_stream(Some("application/json")));
}

#[test]
fn given_no_content_type_when_checked_then_it_is_not_a_stream() {
    assert!(!is_event_stream(None));
}

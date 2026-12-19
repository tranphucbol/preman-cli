//! Port of `scripts/chain.ts`: which declared scripts a request runs, and in what order.
//!
//! [`ScriptGroup`] and [`RequestScript`] hold only the fields of `GroupDefinition` and
//! `RequestScript` this reads; [`ScriptOrigin`] is preman-workspace's, which an inherited auth
//! carries too.

/// The wire protocols preman can invoke (`Protocol`), also the legal group-level prefixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Grpc,
    Http,
    Kafka,
    Sql,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Grpc => "grpc",
            Self::Http => "http",
            Self::Kafka => "kafka",
            Self::Sql => "sql",
        }
    }
}

/// `PRE_SCRIPT_TYPES`.
pub const PRE_SCRIPT_TYPES: [&str; 4] =
    ["beforeinvoke", "beforerequest", "prerequest", "pre-request"];
/// `MESSAGE_SCRIPT_TYPES`.
pub const MESSAGE_SCRIPT_TYPES: [&str; 1] = ["onmessage"];
/// `POST_SCRIPT_TYPES`.
pub const POST_SCRIPT_TYPES: [&str; 4] = ["afterresponse", "test", "postresponse", "post-response"];

/// Postman's Kafka producer events (record 124), which a Kafka request runs beside the
/// general ones.
pub const KAFKA_PRE_SCRIPT_TYPES: [&str; 5] = [
    "beforeinvoke",
    "beforerequest",
    "prerequest",
    "pre-request",
    "beforeproduce",
];
pub const KAFKA_POST_SCRIPT_TYPES: [&str; 5] = [
    "afterresponse",
    "test",
    "postresponse",
    "post-response",
    "afterproduce",
];
/// Postman's Kafka consumer events.
pub const KAFKA_CONSUME_SCRIPT_TYPES: [&str; 3] =
    ["beforeconsume", "onincomingmessage", "afterconsume"];
/// What a consumer runs before it reads: the general pre-request events and `beforeConsume`.
pub const KAFKA_CONSUME_PRE_SCRIPT_TYPES: [&str; 5] = [
    "beforeinvoke",
    "beforerequest",
    "prerequest",
    "pre-request",
    "beforeconsume",
];
/// What a consumer runs once its read stopped: the general post-response events and
/// `afterConsume`.
pub const KAFKA_CONSUME_POST_SCRIPT_TYPES: [&str; 5] = [
    "afterresponse",
    "test",
    "postresponse",
    "post-response",
    "afterconsume",
];
/// Postman runs it on each record as it arrives; preman runs no script while a read is open.
pub const KAFKA_MESSAGE_SCRIPT_TYPE: &str = "onincomingmessage";

const SCRIPT_SCOPE_SEPARATOR: char = ':';
/// The prefixes the unrecognised-prefix warning lists. `kafka` and `sql` are accepted beside them
/// but left out of that text, which predates it and stays byte for byte (record 065).
const SCRIPT_PROTOCOL_PREFIXES: [Protocol; 2] = [Protocol::Grpc, Protocol::Http];

/// `KNOWN_SCRIPT_TYPES`, in the order the TypeScript set iterates.
pub fn known_script_types() -> impl Iterator<Item = &'static str> {
    PRE_SCRIPT_TYPES
        .into_iter()
        .chain(MESSAGE_SCRIPT_TYPES)
        .chain(POST_SCRIPT_TYPES)
}

/// Postman's Kafka producer events.
pub const KAFKA_PRODUCE_SCRIPT_TYPES: [&str; 2] = ["beforeproduce", "afterproduce"];

/// Which side of a Kafka request runs: each runs only its own Postman events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KafkaMode {
    Producer,
    Consumer,
}

impl KafkaMode {
    fn name(self) -> &'static str {
        match self {
            Self::Producer => "producer",
            Self::Consumer => "consumer",
        }
    }

    /// The Kafka events this mode runs.
    fn own_types(self) -> &'static [&'static str] {
        match self {
            Self::Producer => &KAFKA_PRODUCE_SCRIPT_TYPES,
            Self::Consumer => &KAFKA_CONSUME_SCRIPT_TYPES,
        }
    }

    /// The other mode's events: Postman's, but never run by this one.
    fn other_types(self) -> &'static [&'static str] {
        match self {
            Self::Producer => &KAFKA_CONSUME_SCRIPT_TYPES,
            Self::Consumer => &KAFKA_PRODUCE_SCRIPT_TYPES,
        }
    }
}

/// The script types a request of `protocol` recognises: the general ones, and for Kafka its own
/// producer and consumer events after them.
pub fn known_script_types_for(protocol: Protocol) -> Vec<&'static str> {
    let mut known: Vec<&'static str> = known_script_types().collect();
    if protocol == Protocol::Kafka {
        known.extend(KAFKA_PRODUCE_SCRIPT_TYPES);
        known.extend(KAFKA_CONSUME_SCRIPT_TYPES);
    }
    known
}

/// The script types a Kafka request in `mode` runs: the general ones, then its mode's own.
pub fn known_kafka_script_types(mode: KafkaMode) -> Vec<&'static str> {
    let mut known: Vec<&'static str> = known_script_types().collect();
    known.extend(mode.own_types());
    known
}

pub use preman_workspace::definitions::GroupKind;
pub use preman_workspace::files::{ScriptLevel, ScriptOrigin};

/// `attribute`: only non-request origins are tagged (decision 8).
fn attribute(origin: &ScriptOrigin, message: String) -> String {
    if origin.inherited() {
        format!("{} {message}", origin.label)
    } else {
        message
    }
}

/// The fields of `RequestScript` the chain reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestScript {
    pub script_type: String,
    pub code: Option<String>,
}

/// The fields of `GroupDefinition` the chain reads: `kind` is `collection` or `folder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptGroup {
    pub kind: GroupKind,
    pub name: String,
    pub scripts: Vec<RequestScript>,
}

/// `OwnedScript`: `event` is the lowercased type without its prefix, `raw_type` verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedScript {
    pub origin: ScriptOrigin,
    pub event: String,
    pub raw_type: String,
    pub code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptChain {
    pub scripts: Vec<OwnedScript>,
    pub warnings: Vec<String>,
}

/// JavaScript's `trim()`: Unicode's White_Space less U+0085, which JavaScript keeps, plus U+FEFF.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}

fn split_type(raw_type: &str) -> (Option<String>, String) {
    match raw_type.split_once(SCRIPT_SCOPE_SEPARATOR) {
        None => (None, js_trim(raw_type).to_lowercase()),
        Some((prefix, event)) => (
            Some(js_trim(prefix).to_lowercase()),
            js_trim(event).to_lowercase(),
        ),
    }
}

fn classify(
    script: &RequestScript,
    origin: &ScriptOrigin,
    protocol: Protocol,
    mode: Option<KafkaMode>,
) -> (Option<OwnedScript>, Option<String>) {
    let raw_type = &script.script_type;
    let (prefix, event) = split_type(raw_type);

    let Some(prefix) = prefix else {
        return classify_event(script, origin, event, protocol, mode);
    };
    if prefix != Protocol::Kafka.as_str()
        && prefix != Protocol::Sql.as_str()
        && !SCRIPT_PROTOCOL_PREFIXES
            .iter()
            .any(|p| p.as_str() == prefix)
    {
        let known = SCRIPT_PROTOCOL_PREFIXES.map(Protocol::as_str).join(", ");
        let warning = format!(
            "script type \"{raw_type}\" has an unrecognised protocol prefix, so it was not run (known prefixes: {known})"
        );
        return (None, Some(attribute(origin, warning)));
    }
    if prefix != protocol.as_str() {
        // Decision 4: silent, or every request of the other protocol in a mixed folder warns.
        return (None, None);
    }
    classify_event(script, origin, event, protocol, mode)
}

fn classify_event(
    script: &RequestScript,
    origin: &ScriptOrigin,
    event: String,
    protocol: Protocol,
    mode: Option<KafkaMode>,
) -> (Option<OwnedScript>, Option<String>) {
    let raw_type = &script.script_type;
    let unprefixed = !raw_type.contains(SCRIPT_SCOPE_SEPARATOR);
    if unprefixed && origin.inherited() {
        // Decision 3: an unprefixed type above the request cannot say which protocol it targets.
        let warning = format!(
            "script type \"{raw_type}\" has no protocol prefix, so it was not run (expected \"grpc:<event>\" or \"http:<event>\")"
        );
        return (None, Some(attribute(origin, warning)));
    }
    let known_types = match mode {
        Some(mode) => known_kafka_script_types(mode),
        None => known_script_types_for(protocol),
    };
    if let Some(mode) = mode
        && mode.other_types().contains(&event.as_str())
    {
        if origin.inherited() {
            // As decision 4: a folder may hold both modes, and every request of one would warn.
            return (None, None);
        }
        let known = known_types.join(", ");
        let warning = format!(
            "script type \"{raw_type}\" does not run for a Kafka {}, so it was not run (known types: {known})",
            mode.name()
        );
        return (None, Some(warning));
    }
    if !known_types.contains(&event.as_str()) {
        let known = known_types.join(", ");
        let warning = format!(
            "script type \"{raw_type}\" is not recognised, so it was not run (known types: {known})"
        );
        return (None, Some(attribute(origin, warning)));
    }
    let code = script.code.clone().unwrap_or_default();
    if js_trim(&code).is_empty() {
        // An empty script is a Postman placeholder, not a mistake worth reporting.
        return (None, None);
    }
    let owned = OwnedScript {
        origin: origin.clone(),
        event,
        raw_type: raw_type.clone(),
        code,
    };
    (Some(owned), None)
}

/// `resolveScriptChain`: outermost first, then the request's own (decision 5).
pub fn resolve_script_chain(
    ancestors: &[ScriptGroup],
    request_scripts: Option<&[RequestScript]>,
    protocol: Protocol,
) -> ScriptChain {
    resolve_chain(ancestors, request_scripts, protocol, None)
}

/// [`resolve_script_chain`] for a Kafka request in `mode`: the other mode's events do not run,
/// and the request's own say so.
pub fn resolve_kafka_script_chain(
    ancestors: &[ScriptGroup],
    request_scripts: Option<&[RequestScript]>,
    mode: KafkaMode,
) -> ScriptChain {
    resolve_chain(ancestors, request_scripts, Protocol::Kafka, Some(mode))
}

fn resolve_chain(
    ancestors: &[ScriptGroup],
    request_scripts: Option<&[RequestScript]>,
    protocol: Protocol,
    mode: Option<KafkaMode>,
) -> ScriptChain {
    let mut chain = ScriptChain::default();
    let mut collect = |declared: &[RequestScript], origin: &ScriptOrigin| {
        for script in declared {
            let (owned, warning) = classify(script, origin, protocol, mode);
            chain.scripts.extend(owned);
            chain.warnings.extend(warning);
        }
    };
    for ancestor in ancestors {
        collect(
            &ancestor.scripts,
            &ScriptOrigin::of(ancestor.kind, &ancestor.name),
        );
    }
    collect(
        request_scripts.unwrap_or_default(),
        &ScriptOrigin::request(),
    );
    chain
}

/// `hasScriptOf`.
pub fn has_script_of(scripts: &[OwnedScript], types: &[&str]) -> bool {
    scripts
        .iter()
        .any(|script| types.contains(&script.event.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT_CODE: &str = "pm.variables.set('x', 1);";

    fn group(kind: GroupKind, name: &str, scripts: Vec<RequestScript>) -> ScriptGroup {
        ScriptGroup {
            kind,
            name: name.into(),
            scripts,
        }
    }

    fn script(script_type: &str, code: &str) -> RequestScript {
        RequestScript {
            script_type: script_type.into(),
            code: Some(code.into()),
        }
    }

    fn typed(script_type: &str) -> RequestScript {
        script(script_type, DEFAULT_CODE)
    }

    #[test]
    fn given_no_scripts_anywhere_when_resolved_then_chain_is_empty() {
        let result = resolve_script_chain(
            &[group(GroupKind::Collection, "payment", vec![])],
            None,
            Protocol::Grpc,
        );
        assert_eq!(result, ScriptChain::default());
    }

    #[test]
    fn given_collection_folder_and_request_scripts_when_resolved_then_order_is_outer_to_inner() {
        let result = resolve_script_chain(
            &[
                group(
                    GroupKind::Collection,
                    "payment",
                    vec![script("grpc:beforeInvoke", "// c")],
                ),
                group(
                    GroupKind::Folder,
                    "nested",
                    vec![script("grpc:beforeInvoke", "// f")],
                ),
            ],
            Some(&[script("beforeInvoke", "// r")]),
            Protocol::Grpc,
        );
        let codes: Vec<_> = result.scripts.iter().map(|s| s.code.as_str()).collect();
        let labels: Vec<_> = result
            .scripts
            .iter()
            .map(|s| s.origin.label.as_str())
            .collect();
        assert_eq!(codes, ["// c", "// f", "// r"]);
        assert_eq!(labels, ["collection payment", "folder nested", "request"]);
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn given_prefixed_script_when_protocol_matches_then_event_is_stripped_and_raw_type_kept() {
        let result = resolve_script_chain(
            &[group(
                GroupKind::Folder,
                "ZAS",
                vec![typed("http:beforeRequest")],
            )],
            None,
            Protocol::Http,
        );
        assert_eq!(result.scripts.len(), 1);
        assert_eq!(result.scripts[0].event, "beforerequest");
        assert_eq!(result.scripts[0].raw_type, "http:beforeRequest");
        assert_eq!(
            result.scripts[0].origin,
            ScriptOrigin::of(GroupKind::Folder, "ZAS")
        );
    }

    #[test]
    fn given_grpc_prefixed_group_script_when_http_request_resolves_then_skipped_silently() {
        let result = resolve_script_chain(
            &[group(
                GroupKind::Folder,
                "mixed",
                vec![typed("grpc:beforeInvoke")],
            )],
            None,
            Protocol::Http,
        );
        assert_eq!(result, ScriptChain::default());
    }

    #[test]
    fn given_unprefixed_group_script_when_resolved_then_warns_and_skips() {
        let result = resolve_script_chain(
            &[group(
                GroupKind::Folder,
                "ZAS",
                vec![typed("beforeRequest")],
            )],
            None,
            Protocol::Http,
        );
        assert!(result.scripts.is_empty());
        assert_eq!(
            result.warnings,
            [
                "folder ZAS script type \"beforeRequest\" has no protocol prefix, so it was not run (expected \"grpc:<event>\" or \"http:<event>\")"
            ]
        );
    }

    #[test]
    fn given_unknown_prefix_in_group_script_when_resolved_then_warns_and_skips() {
        let result = resolve_script_chain(
            &[group(
                GroupKind::Collection,
                "payment",
                vec![typed("ws:beforeInvoke")],
            )],
            None,
            Protocol::Grpc,
        );
        assert!(result.scripts.is_empty());
        assert_eq!(
            result.warnings,
            [
                "collection payment script type \"ws:beforeInvoke\" has an unrecognised protocol prefix, so it was not run (known prefixes: grpc, http)"
            ]
        );
    }

    #[test]
    fn given_unknown_event_in_group_script_when_resolved_then_warns_and_skips() {
        let result = resolve_script_chain(
            &[group(
                GroupKind::Folder,
                "nested",
                vec![typed("grpc:onLunarEclipse")],
            )],
            None,
            Protocol::Grpc,
        );
        assert!(result.scripts.is_empty());
        assert_eq!(
            result.warnings,
            [
                "folder nested script type \"grpc:onLunarEclipse\" is not recognised, so it was not run (known types: beforeinvoke, beforerequest, prerequest, pre-request, onmessage, afterresponse, test, postresponse, post-response)"
            ]
        );
    }

    #[test]
    fn given_unknown_event_in_request_script_when_resolved_then_warning_is_not_attributed() {
        let result = resolve_script_chain(
            &[group(GroupKind::Collection, "payment", vec![])],
            Some(&[typed("onLunarEclipse")]),
            Protocol::Grpc,
        );
        assert!(result.warnings[0].starts_with("script type \"onLunarEclipse\" is not recognised"));
    }

    #[test]
    fn given_prefixed_request_script_when_protocol_matches_then_prefix_is_honoured() {
        let result = resolve_script_chain(
            &[group(GroupKind::Collection, "payment", vec![])],
            Some(&[typed("grpc:afterResponse")]),
            Protocol::Grpc,
        );
        let events: Vec<_> = result.scripts.iter().map(|s| s.event.as_str()).collect();
        assert_eq!(events, ["afterresponse"]);
    }

    #[test]
    fn given_prefixed_request_script_when_protocol_differs_then_skipped_silently() {
        let result = resolve_script_chain(
            &[group(GroupKind::Collection, "admin", vec![])],
            Some(&[typed("grpc:afterResponse")]),
            Protocol::Http,
        );
        assert_eq!(result, ScriptChain::default());
    }

    #[test]
    fn given_blank_code_when_resolved_then_skipped_without_warning() {
        let no_code = RequestScript {
            script_type: "beforeInvoke".into(),
            code: None,
        };
        let result = resolve_script_chain(
            &[group(
                GroupKind::Folder,
                "nested",
                vec![script("grpc:beforeInvoke", "   \n")],
            )],
            Some(&[no_code]),
            Protocol::Grpc,
        );
        assert_eq!(result, ScriptChain::default());
    }

    #[test]
    fn given_mixed_case_and_padded_type_when_resolved_then_normalised_for_matching() {
        let result = resolve_script_chain(
            &[group(
                GroupKind::Folder,
                "nested",
                vec![typed(" GRPC : BeforeInvoke ")],
            )],
            None,
            Protocol::Grpc,
        );
        let events: Vec<_> = result.scripts.iter().map(|s| s.event.as_str()).collect();
        assert_eq!(events, ["beforeinvoke"]);
        assert_eq!(result.scripts[0].raw_type, " GRPC : BeforeInvoke ");
    }

    #[test]
    fn given_chain_when_asked_for_a_stage_then_has_script_of_matches_events() {
        let result = resolve_script_chain(&[], Some(&[typed("test")]), Protocol::Http);
        assert!(has_script_of(&result.scripts, &POST_SCRIPT_TYPES));
        assert!(!has_script_of(&result.scripts, &PRE_SCRIPT_TYPES));
    }

    #[test]
    fn given_a_consumer_with_an_after_produce_script_when_resolved_then_it_is_dropped_with_a_warning()
     {
        let result = resolve_kafka_script_chain(
            &[],
            Some(&[typed("afterProduce"), typed("afterConsume")]),
            KafkaMode::Consumer,
        );
        let events: Vec<&str> = result.scripts.iter().map(|s| s.event.as_str()).collect();
        assert_eq!(events, ["afterconsume"]);
        assert_eq!(result.warnings.len(), 1);
        assert!(
            result.warnings[0].starts_with(
                "script type \"afterProduce\" does not run for a Kafka consumer, so it was not run"
            ),
            "{:?}",
            result.warnings
        );
    }

    #[test]
    fn given_a_producer_with_a_before_consume_script_when_resolved_then_it_is_dropped_with_a_warning()
     {
        let result = resolve_kafka_script_chain(
            &[],
            Some(&[typed("kafka:beforeConsume"), typed("beforeProduce")]),
            KafkaMode::Producer,
        );
        let events: Vec<&str> = result.scripts.iter().map(|s| s.event.as_str()).collect();
        assert_eq!(events, ["beforeproduce"]);
        assert!(
            result.warnings[0].starts_with(
                "script type \"kafka:beforeConsume\" does not run for a Kafka producer"
            ),
            "{:?}",
            result.warnings
        );
    }

    #[test]
    fn given_a_folder_script_of_the_other_kafka_mode_when_resolved_then_it_is_skipped_silently() {
        let result = resolve_kafka_script_chain(
            &[group(
                GroupKind::Folder,
                "orders",
                vec![typed("kafka:afterProduce"), typed("kafka:afterConsume")],
            )],
            None,
            KafkaMode::Consumer,
        );
        let events: Vec<&str> = result.scripts.iter().map(|s| s.event.as_str()).collect();
        assert_eq!(events, ["afterconsume"]);
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    }
}

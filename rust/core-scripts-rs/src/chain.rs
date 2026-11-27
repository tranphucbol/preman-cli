//! Port of `scripts/chain.ts`: which declared scripts a request runs, and in what order.
//!
//! `workspace/` is ported elsewhere, so [`ScriptGroup`] and [`RequestScript`] mirror only the
//! fields of `GroupDefinition` and `RequestScript` this reads.

use serde::Serialize;

/// The two wire protocols preman can invoke (`Protocol`), also the legal group-level prefixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Grpc,
    Http,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Grpc => "grpc",
            Self::Http => "http",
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

const SCRIPT_SCOPE_SEPARATOR: char = ':';
const SCRIPT_PROTOCOL_PREFIXES: [Protocol; 2] = [Protocol::Grpc, Protocol::Http];
const REQUEST_LEVEL: &str = "request";

/// `KNOWN_SCRIPT_TYPES`, in the order the TypeScript set iterates.
pub fn known_script_types() -> impl Iterator<Item = &'static str> {
    PRE_SCRIPT_TYPES
        .into_iter()
        .chain(MESSAGE_SCRIPT_TYPES)
        .chain(POST_SCRIPT_TYPES)
}

/// Where a script came from (`ScriptOrigin`): `request`, or the collection or folder it inherits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScriptOrigin {
    pub level: String,
    pub label: String,
}

impl ScriptOrigin {
    /// `REQUEST_ORIGIN`.
    pub fn request() -> Self {
        Self {
            level: REQUEST_LEVEL.into(),
            label: REQUEST_LEVEL.into(),
        }
    }

    /// `originOf(group)`: `{ level: kind, label: "<kind> <name>" }`.
    pub fn of(kind: &str, name: &str) -> Self {
        Self {
            level: kind.into(),
            label: format!("{kind} {name}"),
        }
    }

    pub(crate) fn inherited(&self) -> bool {
        self.level != REQUEST_LEVEL
    }

    /// `attribute`: only non-request origins are tagged (decision 8).
    fn attribute(&self, message: String) -> String {
        if self.inherited() {
            format!("{} {message}", self.label)
        } else {
            message
        }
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
    pub kind: String,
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
) -> (Option<OwnedScript>, Option<String>) {
    let raw_type = &script.script_type;
    let (prefix, event) = split_type(raw_type);

    let Some(prefix) = prefix else {
        return classify_event(script, origin, event);
    };
    if !SCRIPT_PROTOCOL_PREFIXES
        .iter()
        .any(|p| p.as_str() == prefix)
    {
        let known = SCRIPT_PROTOCOL_PREFIXES.map(Protocol::as_str).join(", ");
        let warning = format!(
            "script type \"{raw_type}\" has an unrecognised protocol prefix, so it was not run (known prefixes: {known})"
        );
        return (None, Some(origin.attribute(warning)));
    }
    if prefix != protocol.as_str() {
        // Decision 4: silent, or every request of the other protocol in a mixed folder warns.
        return (None, None);
    }
    classify_event(script, origin, event)
}

fn classify_event(
    script: &RequestScript,
    origin: &ScriptOrigin,
    event: String,
) -> (Option<OwnedScript>, Option<String>) {
    let raw_type = &script.script_type;
    let unprefixed = !raw_type.contains(SCRIPT_SCOPE_SEPARATOR);
    if unprefixed && origin.inherited() {
        // Decision 3: an unprefixed type above the request cannot say which protocol it targets.
        let warning = format!(
            "script type \"{raw_type}\" has no protocol prefix, so it was not run (expected \"grpc:<event>\" or \"http:<event>\")"
        );
        return (None, Some(origin.attribute(warning)));
    }
    if !known_script_types().any(|known| known == event) {
        let known = known_script_types().collect::<Vec<_>>().join(", ");
        let warning = format!(
            "script type \"{raw_type}\" is not recognised, so it was not run (known types: {known})"
        );
        return (None, Some(origin.attribute(warning)));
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
    let mut chain = ScriptChain::default();
    let mut collect = |declared: &[RequestScript], origin: &ScriptOrigin| {
        for script in declared {
            let (owned, warning) = classify(script, origin, protocol);
            chain.scripts.extend(owned);
            chain.warnings.extend(warning);
        }
    };
    for ancestor in ancestors {
        collect(
            &ancestor.scripts,
            &ScriptOrigin::of(&ancestor.kind, &ancestor.name),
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

    fn group(kind: &str, name: &str, scripts: Vec<RequestScript>) -> ScriptGroup {
        ScriptGroup {
            kind: kind.into(),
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
            &[group("collection", "payment", vec![])],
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
                    "collection",
                    "payment",
                    vec![script("grpc:beforeInvoke", "// c")],
                ),
                group(
                    "folder",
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
            &[group("folder", "ZAS", vec![typed("http:beforeRequest")])],
            None,
            Protocol::Http,
        );
        assert_eq!(result.scripts.len(), 1);
        assert_eq!(result.scripts[0].event, "beforerequest");
        assert_eq!(result.scripts[0].raw_type, "http:beforeRequest");
        assert_eq!(result.scripts[0].origin, ScriptOrigin::of("folder", "ZAS"));
    }

    #[test]
    fn given_grpc_prefixed_group_script_when_http_request_resolves_then_skipped_silently() {
        let result = resolve_script_chain(
            &[group("folder", "mixed", vec![typed("grpc:beforeInvoke")])],
            None,
            Protocol::Http,
        );
        assert_eq!(result, ScriptChain::default());
    }

    #[test]
    fn given_unprefixed_group_script_when_resolved_then_warns_and_skips() {
        let result = resolve_script_chain(
            &[group("folder", "ZAS", vec![typed("beforeRequest")])],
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
                "collection",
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
                "folder",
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
            &[group("collection", "payment", vec![])],
            Some(&[typed("onLunarEclipse")]),
            Protocol::Grpc,
        );
        assert!(result.warnings[0].starts_with("script type \"onLunarEclipse\" is not recognised"));
    }

    #[test]
    fn given_prefixed_request_script_when_protocol_matches_then_prefix_is_honoured() {
        let result = resolve_script_chain(
            &[group("collection", "payment", vec![])],
            Some(&[typed("grpc:afterResponse")]),
            Protocol::Grpc,
        );
        let events: Vec<_> = result.scripts.iter().map(|s| s.event.as_str()).collect();
        assert_eq!(events, ["afterresponse"]);
    }

    #[test]
    fn given_prefixed_request_script_when_protocol_differs_then_skipped_silently() {
        let result = resolve_script_chain(
            &[group("collection", "admin", vec![])],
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
                "folder",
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
                "folder",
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
}

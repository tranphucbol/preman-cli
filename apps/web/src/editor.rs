//! The CodeMirror island (ADR-015): the editor stays TypeScript, and this is the whole of what the
//! page knows about it.
//!
//! `apps/web/island/main.ts` is bundled into `editor.js`, which sets `window.PremanEditor` before the
//! wasm loads. It is driven by messages, both ways: the page posts an [`EditorCommand`], the island
//! emits an [`EditorEvent`]. `apps/web/island/protocol.ts` declares the same two unions, and
//! `messages_have_the_island_shape` below pins the JSON both sides agree on.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use appearance::theme::Variant;
use dioxus::prelude::*;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use crate::model::body::CodeLanguage;
use crate::model::suggest::{NameEntry, ScriptContext, VariableNames};

/// What a view is built from. A change to any of these but `doc` builds a new view, as
/// `CodeEditor.tsx`'s mount effect does: the component remounts the island rather than
/// reconfiguring it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorInit {
    pub doc: String,
    pub variant: &'static str,
    pub read_only: bool,
    pub language: &'static str,
    pub gutter: bool,
    pub placeholder: String,
    pub token_clicks: bool,
    pub edges: bool,
    pub remote_find: bool,
    /// Which text the engine checks it as; `None` asks nothing (record 123).
    pub check: Option<protocol::TextKind>,
    /// Ask to lay the text out on the format key or a [`EditorCommand::Format`] (record 133).
    pub format: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EditorCommand {
    SetDoc {
        doc: String,
    },
    SetVariant {
        variant: &'static str,
    },
    SetReadOnly {
        read_only: bool,
    },
    /// Names the engine could not resolve, underlined as `{{name}}` warnings; `None` clears them.
    SetUnresolved {
        unresolved: Option<Unresolved>,
    },
    /// The names offered after `{{` (record 121): names and scopes, never values.
    SetVariables {
        variables: VariablesMessage,
    },
    /// A gRPC message's fields and enum values (record 121); `None` when the schema did not
    /// resolve, which clears a shape sent before.
    SetMessageShape {
        shape: Option<protocol::MessageShape>,
    },
    /// Where a script runs, which decides the pm members its list offers (record 121).
    SetScriptContext {
        context: ScriptContext,
    },
    Focus,
    /// Select a range, in UTF-16 units, and scroll it to the middle.
    Reveal {
        from: u32,
        to: u32,
    },
    OpenFind,
    /// The toolbar's Format: the same ask as the key, answered as an [`EditorEvent::FormatRequest`].
    Format,
    /// The answer to a [`EditorEvent::FormatRequest`]; `None` when the engine refused.
    FormatResult {
        serial: u32,
        text: Option<String>,
    },
    /// The answer to a [`EditorEvent::FindSearch`]; `None` when the search failed.
    FindResult {
        serial: u32,
        result: Option<FindTotals>,
    },
    /// The engine's answer to the [`EditorEvent::CheckRequest`] with the same `serial`.
    CheckResult {
        serial: u32,
        findings: Vec<protocol::TextProblem>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unresolved {
    pub names: Vec<String>,
    pub environment: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VariablesMessage {
    pub names: Vec<NameEntry>,
    pub dynamic: Vec<String>,
}

impl From<&VariableNames> for VariablesMessage {
    fn from(names: &VariableNames) -> Self {
        Self {
            names: names.entries.to_vec(),
            dynamic: names.dynamic.to_vec(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct FindTotals {
    pub total: u32,
    pub capped: bool,
}

/// One selection to make, once: a new `serial` makes the same range reveal again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reveal {
    pub from: u32,
    pub to: u32,
    pub serial: u32,
}

/// A reply to the find bar's question, posted as [`EditorCommand::FindResult`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindReply {
    pub serial: u32,
    pub result: Option<FindTotals>,
}

/// The engine's answer to a [`EditorEvent::FormatRequest`], posted as
/// [`EditorCommand::FormatResult`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatReply {
    pub serial: u32,
    pub text: Option<String>,
}

/// Where a clicked token is painted, in viewport pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct TokenRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScrollEdge {
    Top,
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EditorEvent {
    Ready,
    /// The text, on blur and after a pause in typing: the editor's own copy is the live one.
    Commit {
        doc: String,
    },
    /// The editor took the focus: what it offers is fetched on the first one, not on mount.
    Focus,
    TokenClick {
        name: String,
        at: TokenRect,
    },
    Edge {
        edge: ScrollEdge,
    },
    /// The find bar asks the page to count `query` over the whole body; answer with `serial`.
    FindSearch {
        serial: u32,
        query: String,
    },
    FindStep {
        index: u32,
    },
    /// The text to check; [`CodeEditor`] answers it itself with [`EditorCommand::CheckResult`].
    CheckRequest {
        serial: u32,
        doc: String,
    },
    /// The text to lay out, the selection or the whole document; answer with `serial` through
    /// `format_reply`.
    FormatRequest {
        serial: u32,
        text: String,
    },
}

#[wasm_bindgen]
extern "C" {
    type IslandHandle;

    #[wasm_bindgen(js_namespace = PremanEditor, js_name = create, catch)]
    fn create_island(
        parent: &web_sys::Element,
        init: JsValue,
        emit: &Closure<dyn FnMut(JsValue)>,
    ) -> Result<IslandHandle, JsValue>;

    #[wasm_bindgen(js_namespace = PremanEditor, js_name = flush, catch)]
    fn flush_island() -> Result<(), JsValue>;

    #[wasm_bindgen(method)]
    fn post(this: &IslandHandle, command: JsValue);

    #[wasm_bindgen(method)]
    fn destroy(this: &IslandHandle);
}

/// Commit whatever the focused editor holds, so a save takes what was typed a moment ago.
pub fn flush() {
    if let Err(error) = flush_island() {
        web_sys::console::error_1(&error);
    }
}

/// A live editor and the callback it emits through, which must live exactly as long as it.
struct Island {
    handle: IslandHandle,
    _emit: Closure<dyn FnMut(JsValue)>,
    check: Option<protocol::TextKind>,
}

impl Island {
    fn post(&self, command: &EditorCommand) {
        if let Ok(value) = crate::bridge::to_js(command) {
            self.handle.post(value);
        }
    }
}

impl Drop for Island {
    fn drop(&mut self) {
        self.handle.destroy();
    }
}

type Slot = Rc<RefCell<Option<Island>>>;

/// The wire name of a kind, for the key that remounts the island when it changes.
fn text_kind_name(kind: protocol::TextKind) -> &'static str {
    match kind {
        protocol::TextKind::GrpcMessage => "grpc-message",
        protocol::TextKind::GraphqlVariables => "graphql-variables",
        protocol::TextKind::HttpJsonBody => "http-json-body",
        protocol::TextKind::Script => "script",
    }
}

/// Asks the engine about `doc` and posts the answer to the island that asked, if it is still the
/// one mounted. A failed call shows nothing: a check that cannot run must not claim the text is bad.
async fn answer_check(slot: Slot, generation: Rc<Cell<u32>>, asked_by: u32, serial: u32, doc: String) {
    let Some(kind) = slot.borrow().as_ref().map(|island| island.check) else {
        return;
    };
    let Some(check) = kind else {
        return;
    };
    let findings =
        crate::bridge::engine::<Vec<protocol::TextProblem>>(protocol::EngineCall::CheckText { check, text: doc })
            .await
            .unwrap_or_default();
    if generation.get() != asked_by {
        return;
    }
    if let Some(island) = slot.borrow().as_ref() {
        island.post(&EditorCommand::CheckResult { serial, findings });
    }
}

#[component]
pub fn CodeEditor(
    /// The document the editor opens with; later changes reach it as `SetDoc`.
    doc: ReadSignal<String>,
    variant: ReadSignal<Variant>,
    #[props(default = CodeLanguage::Text)] language: CodeLanguage,
    #[props(default)] read_only: ReadSignal<bool>,
    #[props(default = true)] gutter: bool,
    #[props(default)] placeholder: String,
    #[props(default)] token_clicks: bool,
    #[props(default)] edges: bool,
    #[props(default)] remote_find: bool,
    /// Ask the engine what is wrong with the text, read as this kind (record 123).
    #[props(default)]
    check: Option<protocol::TextKind>,
    #[props(default)] unresolved: ReadSignal<Option<Unresolved>>,
    /// The names its list offers after `{{`; `None` until the editor's first focus asked for them.
    #[props(default)]
    variables: ReadSignal<Option<VariableNames>>,
    /// The fields its list offers in a gRPC message; `None` until the engine answered.
    #[props(default)]
    shape: ReadSignal<Option<protocol::MessageShape>>,
    /// Where its script runs; `None` for an editor that holds no script.
    #[props(default)]
    script: ReadSignal<Option<ScriptContext>>,
    /// Each change moves the caret into the editor.
    #[props(default)]
    focus_requests: ReadSignal<u32>,
    /// Each change opens the find bar.
    #[props(default)]
    find_requests: ReadSignal<u32>,
    #[props(default)] reveal: ReadSignal<Option<Reveal>>,
    #[props(default)] find_reply: ReadSignal<Option<FindReply>>,
    /// Lay the text out on the format key; each change of `format_requests` asks the same.
    #[props(default)]
    format: bool,
    #[props(default)] format_requests: ReadSignal<u32>,
    #[props(default)] format_reply: ReadSignal<Option<FormatReply>>,
    on_event: EventHandler<EditorEvent>,
    #[props(default)] class: String,
) -> Element {
    let slot: Slot = use_hook(|| Rc::new(RefCell::new(None)));
    // Which island a check answer belongs to: a remount starts its serials again, so an answer
    // asked by the island before must not reach the one after.
    let generation: Rc<Cell<u32>> = use_hook(|| Rc::new(Cell::new(0)));
    // The island calls back from a JavaScript listener, outside Dioxus's event dispatch, so its
    // events cross a channel and reach `on_event` from a task the runtime owns.
    let (sender, receiver) = use_hook(|| {
        let (sender, receiver) = futures_channel::mpsc::unbounded::<(u32, EditorEvent)>();
        (sender, Rc::new(RefCell::new(Some(receiver))))
    });
    {
        let slot = slot.clone();
        let generation = generation.clone();
        use_future(move || {
            let receiver = receiver.borrow_mut().take();
            let slot = slot.clone();
            let generation = generation.clone();
            async move {
                let Some(mut receiver) = receiver else {
                    return;
                };
                while let Some((asked_by, event)) = receiver.next().await {
                    match event {
                        EditorEvent::CheckRequest { serial, doc } => {
                            spawn(answer_check(slot.clone(), generation.clone(), asked_by, serial, doc));
                        }
                        event => on_event.call(event),
                    }
                }
            }
        });
    }

    let config = format!(
        "{}|{gutter}|{token_clicks}|{edges}|{remote_find}|{format}|{}|{placeholder}",
        language.as_str(),
        check.map_or("", text_kind_name)
    );
    let mount = {
        let slot = slot.clone();
        let placeholder = placeholder.clone();
        move |event: MountedEvent| {
            let Some(element) = event.data().downcast::<web_sys::Element>().cloned() else {
                return;
            };
            let init = EditorInit {
                doc: doc.peek().clone(),
                variant: variant.peek().as_str(),
                read_only: *read_only.peek(),
                language: language.as_str(),
                gutter,
                placeholder: placeholder.clone(),
                token_clicks,
                edges,
                remote_find,
                check,
                format,
            };
            let Ok(init) = crate::bridge::to_js(&init) else {
                return;
            };
            let sender = sender.clone();
            let mounted = generation.get().wrapping_add(1);
            generation.set(mounted);
            let emit = Closure::<dyn FnMut(JsValue)>::new(move |value: JsValue| {
                if let Ok(event) = serde_wasm_bindgen::from_value::<EditorEvent>(value) {
                    drop(sender.unbounded_send((mounted, event)));
                }
            });
            // Dropping the previous island destroys it: a remount replaces it, never stacks.
            slot.borrow_mut().take();
            match create_island(&element, init, &emit) {
                Ok(handle) => {
                    *slot.borrow_mut() = Some(Island {
                        handle,
                        _emit: emit,
                        check,
                    })
                }
                Err(error) => web_sys::console::error_1(&error),
            }
            let unresolved = unresolved.peek().clone();
            if unresolved.is_some()
                && let Some(island) = slot.borrow().as_ref()
            {
                island.post(&EditorCommand::SetUnresolved { unresolved });
            }
            if let Some(names) = variables.peek().as_ref()
                && let Some(island) = slot.borrow().as_ref()
            {
                island.post(&EditorCommand::SetVariables {
                    variables: names.into(),
                });
            }
            // An island starts with no shape, so a `None` here has nothing to clear.
            let shape = shape.peek().clone();
            if shape.is_some()
                && let Some(island) = slot.borrow().as_ref()
            {
                island.post(&EditorCommand::SetMessageShape { shape });
            }
            if let Some(context) = *script.peek()
                && let Some(island) = slot.borrow().as_ref()
            {
                island.post(&EditorCommand::SetScriptContext { context });
            }
        }
    };

    let post = {
        let slot = slot.clone();
        move |command: EditorCommand| {
            if let Some(island) = slot.borrow().as_ref() {
                island.post(&command);
            }
        }
    };
    {
        let post = post.clone();
        use_effect(move || {
            post(EditorCommand::SetVariant {
                variant: variant().as_str(),
            });
        });
    }
    {
        let post = post.clone();
        use_effect(move || post(EditorCommand::SetDoc { doc: doc() }));
    }
    {
        let post = post.clone();
        use_effect(move || {
            post(EditorCommand::SetReadOnly { read_only: read_only() });
        });
    }
    {
        let post = post.clone();
        use_effect(move || {
            post(EditorCommand::SetUnresolved {
                unresolved: unresolved(),
            });
        });
    }
    {
        let post = post.clone();
        use_effect(move || {
            if let Some(names) = variables().as_ref() {
                post(EditorCommand::SetVariables {
                    variables: names.into(),
                });
            }
        });
    }
    {
        let post = post.clone();
        use_effect(move || post(EditorCommand::SetMessageShape { shape: shape() }));
    }
    {
        let post = post.clone();
        use_effect(move || {
            if let Some(context) = script() {
                post(EditorCommand::SetScriptContext { context });
            }
        });
    }
    {
        let post = post.clone();
        use_effect(move || {
            if focus_requests() != 0 {
                post(EditorCommand::Focus);
            }
        });
    }
    {
        let post = post.clone();
        use_effect(move || {
            if find_requests() != 0 {
                post(EditorCommand::OpenFind);
            }
        });
    }
    {
        let post = post.clone();
        use_effect(move || {
            if let Some(Reveal { from, to, .. }) = reveal() {
                post(EditorCommand::Reveal { from, to });
            }
        });
    }
    {
        let post = post.clone();
        use_effect(move || {
            if let Some(FindReply { serial, result }) = find_reply() {
                post(EditorCommand::FindResult { serial, result });
            }
        });
    }
    {
        let post = post.clone();
        use_effect(move || {
            if format_requests() != 0 {
                post(EditorCommand::Format);
            }
        });
    }
    {
        let post = post.clone();
        use_effect(move || {
            if let Some(FormatReply { serial, text }) = format_reply() {
                post(EditorCommand::FormatResult { serial, text });
            }
        });
    }
    {
        let slot = slot.clone();
        use_drop(move || {
            slot.borrow_mut().take();
        });
    }

    // A one-item list, so a new configuration remounts the host and with it the island.
    rsx! {
        for key in std::iter::once(config) {
            div {
                key: "{key}",
                class: "min-h-0 flex-1 overflow-hidden {class}",
                "data-editor": language.as_str(),
                onmounted: mount.clone(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::suggest::ScriptPhase;

    #[test]
    fn messages_have_the_island_shape() {
        let json = |command: EditorCommand| serde_json::to_string(&command).unwrap_or_default();
        assert_eq!(
            json(EditorCommand::SetDoc { doc: "{}".into() }),
            r#"{"type":"setDoc","doc":"{}"}"#
        );
        assert_eq!(
            json(EditorCommand::SetReadOnly { read_only: true }),
            r#"{"type":"setReadOnly","readOnly":true}"#
        );
        assert_eq!(
            json(EditorCommand::SetVariant { variant: "light" }),
            r#"{"type":"setVariant","variant":"light"}"#
        );
        assert_eq!(json(EditorCommand::Focus), r#"{"type":"focus"}"#);
        assert_eq!(json(EditorCommand::OpenFind), r#"{"type":"openFind"}"#);
        assert_eq!(json(EditorCommand::Format), r#"{"type":"format"}"#);
        assert_eq!(
            json(EditorCommand::FormatResult {
                serial: 2,
                text: Some("SELECT\n  1".into()),
            }),
            r#"{"type":"formatResult","serial":2,"text":"SELECT\n  1"}"#
        );
        assert_eq!(
            json(EditorCommand::FormatResult { serial: 3, text: None }),
            r#"{"type":"formatResult","serial":3,"text":null}"#
        );
        assert_eq!(
            json(EditorCommand::Reveal { from: 1, to: 4 }),
            r#"{"type":"reveal","from":1,"to":4}"#
        );
        assert_eq!(
            json(EditorCommand::FindResult {
                serial: 2,
                result: Some(FindTotals {
                    total: 3,
                    capped: false
                })
            }),
            r#"{"type":"findResult","serial":2,"result":{"total":3,"capped":false}}"#
        );
        assert_eq!(
            json(EditorCommand::FindResult {
                serial: 2,
                result: None
            }),
            r#"{"type":"findResult","serial":2,"result":null}"#
        );
        assert_eq!(
            json(EditorCommand::SetUnresolved {
                unresolved: Some(Unresolved {
                    names: vec!["host".into()],
                    environment: "Local".into()
                })
            }),
            r#"{"type":"setUnresolved","unresolved":{"names":["host"],"environment":"Local"}}"#
        );
        assert_eq!(
            json(EditorCommand::SetVariables {
                variables: VariablesMessage {
                    names: vec![NameEntry {
                        name: "greeting".into(),
                        scope: "environment".into(),
                        layer: "LOCAL".into(),
                        shadowed: vec!["globals".into()],
                    }],
                    dynamic: vec!["$guid".into()],
                }
            }),
            r#"{"type":"setVariables","variables":{"names":[{"name":"greeting","scope":"environment","layer":"LOCAL","shadowed":["globals"]}],"dynamic":["$guid"]}}"#
        );
        let mode = protocol::FieldShape {
            key: "mode".into(),
            kind: protocol::FieldKind::Enum,
            repeated: false,
            map: false,
            message: None,
            values: vec!["SUCCEED".into()],
            oneof: None,
        };
        let shape = protocol::MessageShape {
            root: "test.echo.EchoRequest".into(),
            messages: [(
                "test.echo.EchoRequest".to_owned(),
                protocol::MessageFields { fields: vec![mode] },
            )]
            .into(),
            warnings: Vec::new(),
        };
        assert_eq!(
            json(EditorCommand::SetMessageShape { shape: Some(shape) }),
            r#"{"type":"setMessageShape","shape":{"root":"test.echo.EchoRequest","messages":{"test.echo.EchoRequest":{"fields":[{"key":"mode","kind":"enum","repeated":false,"map":false,"values":["SUCCEED"]}]}},"warnings":[]}}"#
        );
        assert_eq!(
            json(EditorCommand::SetMessageShape { shape: None }),
            r#"{"type":"setMessageShape","shape":null}"#
        );
        assert_eq!(
            json(EditorCommand::SetScriptContext {
                context: ScriptContext::new(true, Some(ScriptPhase::After)),
            }),
            r#"{"type":"setScriptContext","context":{"protocol":"grpc","phase":"after"}}"#
        );
        assert_eq!(
            json(EditorCommand::SetScriptContext {
                context: ScriptContext::new(false, None),
            }),
            r#"{"type":"setScriptContext","context":{"protocol":"http"}}"#
        );
        let init = EditorInit {
            doc: "{}".into(),
            variant: "dark",
            read_only: false,
            language: CodeLanguage::JsonTemplate.as_str(),
            gutter: true,
            placeholder: String::new(),
            token_clicks: true,
            edges: false,
            remote_find: false,
            check: Some(protocol::TextKind::GrpcMessage),
            format: false,
        };
        assert_eq!(
            serde_json::to_string(&init).unwrap_or_default(),
            r#"{"doc":"{}","variant":"dark","readOnly":false,"language":"json-template","gutter":true,"placeholder":"","tokenClicks":true,"edges":false,"remoteFind":false,"check":"grpc-message","format":false}"#
        );
        assert_eq!(
            json(EditorCommand::CheckResult {
                serial: 3,
                findings: vec![protocol::TextProblem {
                    severity: protocol::ProblemSeverity::Error,
                    message: "m".into(),
                    remedy: "r".into(),
                    from: 1,
                    to: 2,
                }],
            }),
            r#"{"type":"checkResult","serial":3,"findings":[{"severity":"error","message":"m","remedy":"r","from":1,"to":2}]}"#
        );
        for kind in [
            protocol::TextKind::GrpcMessage,
            protocol::TextKind::GraphqlVariables,
            protocol::TextKind::HttpJsonBody,
            protocol::TextKind::Script,
        ] {
            assert_eq!(
                serde_json::to_string(&kind).unwrap_or_default(),
                format!("\"{}\"", text_kind_name(kind))
            );
        }
        let event = |text: &str| serde_json::from_str::<EditorEvent>(text).ok();
        assert_eq!(event(r#"{"type":"ready"}"#), Some(EditorEvent::Ready));
        assert_eq!(event(r#"{"type":"focus"}"#), Some(EditorEvent::Focus));
        assert_eq!(
            event(r#"{"type":"commit","doc":"x"}"#),
            Some(EditorEvent::Commit { doc: "x".into() })
        );
        assert_eq!(
            event(r#"{"type":"tokenClick","name":"host","at":{"left":1,"top":2,"width":3,"height":4}}"#),
            Some(EditorEvent::TokenClick {
                name: "host".into(),
                at: TokenRect {
                    left: 1.0,
                    top: 2.0,
                    width: 3.0,
                    height: 4.0
                }
            })
        );
        assert_eq!(
            event(r#"{"type":"edge","edge":"bottom"}"#),
            Some(EditorEvent::Edge {
                edge: ScrollEdge::Bottom
            })
        );
        assert_eq!(
            event(r#"{"type":"findSearch","serial":1,"query":"id"}"#),
            Some(EditorEvent::FindSearch {
                serial: 1,
                query: "id".into()
            })
        );
        assert_eq!(
            event(r#"{"type":"findStep","index":0}"#),
            Some(EditorEvent::FindStep { index: 0 })
        );
        assert_eq!(
            event(r#"{"type":"formatRequest","serial":1,"text":"select 1"}"#),
            Some(EditorEvent::FormatRequest {
                serial: 1,
                text: "select 1".into()
            })
        );
        assert_eq!(
            event(r#"{"type":"checkRequest","serial":1,"doc":"{"}"#),
            Some(EditorEvent::CheckRequest {
                serial: 1,
                doc: "{".into()
            })
        );
    }
}

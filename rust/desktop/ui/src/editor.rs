//! The CodeMirror island (ADR-015): the editor stays TypeScript, and this is the whole of what the
//! page knows about it.
//!
//! `web/island/main.ts` is bundled into `editor.js`, which sets `window.PremanEditor` before the
//! wasm loads. It is driven by messages, both ways: the page posts an [`EditorCommand`], the island
//! emits an [`EditorEvent`]. `web/island/protocol.ts` declares the same two unions, and
//! `messages_have_the_island_shape` below pins the JSON both sides agree on.

use std::cell::RefCell;
use std::rc::Rc;

use appearance::theme::Variant;
use dioxus::prelude::*;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorInit {
    pub doc: String,
    pub variant: &'static str,
    pub read_only: bool,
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
    Focus,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unresolved {
    pub names: Vec<String>,
    pub environment: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EditorEvent {
    Ready,
    /// The text, on blur and after a pause in typing: the editor's own copy is the live one.
    Commit {
        doc: String,
    },
    TokenClick {
        name: String,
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

    #[wasm_bindgen(method)]
    fn post(this: &IslandHandle, command: JsValue);

    #[wasm_bindgen(method)]
    fn destroy(this: &IslandHandle);
}

/// A live editor and the callback it emits through, which must live exactly as long as it.
struct Island {
    handle: IslandHandle,
    _emit: Closure<dyn FnMut(JsValue)>,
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

#[component]
pub fn CodeEditor(
    /// The document the editor opens with; later changes reach it as `SetDoc`.
    doc: ReadSignal<String>,
    variant: ReadSignal<Variant>,
    #[props(default)] read_only: ReadSignal<bool>,
    #[props(default)] unresolved: ReadSignal<Option<Unresolved>>,
    /// Each change moves the caret into the editor.
    #[props(default)]
    focus_requests: ReadSignal<u32>,
    on_event: EventHandler<EditorEvent>,
    #[props(default)] class: String,
) -> Element {
    let slot: Slot = use_hook(|| Rc::new(RefCell::new(None)));
    // The island calls back from a JavaScript listener, outside Dioxus's event dispatch, so its
    // events cross a channel and reach `on_event` from a task the runtime owns.
    let (sender, receiver) = use_hook(|| {
        let (sender, receiver) = futures_channel::mpsc::unbounded::<EditorEvent>();
        (sender, Rc::new(RefCell::new(Some(receiver))))
    });
    use_future(move || {
        let receiver = receiver.borrow_mut().take();
        async move {
            let Some(mut receiver) = receiver else {
                return;
            };
            while let Some(event) = receiver.next().await {
                on_event.call(event);
            }
        }
    });

    let mount = {
        let slot = slot.clone();
        move |event: MountedEvent| {
            let Some(element) = event.data().downcast::<web_sys::Element>().cloned() else {
                return;
            };
            let init = EditorInit {
                doc: doc.peek().clone(),
                variant: variant.peek().as_str(),
                read_only: *read_only.peek(),
            };
            let Ok(init) = crate::bridge::to_js(&init) else {
                return;
            };
            let sender = sender.clone();
            let emit = Closure::<dyn FnMut(JsValue)>::new(move |value: JsValue| {
                if let Ok(event) = serde_wasm_bindgen::from_value::<EditorEvent>(value) {
                    drop(sender.unbounded_send(event));
                }
            });
            match create_island(&element, init, &emit) {
                Ok(handle) => *slot.borrow_mut() = Some(Island { handle, _emit: emit }),
                Err(error) => web_sys::console::error_1(&error),
            }
        }
    };

    {
        let slot = slot.clone();
        use_effect(move || {
            let variant = variant();
            if let Some(island) = slot.borrow().as_ref() {
                island.post(&EditorCommand::SetVariant {
                    variant: variant.as_str(),
                });
            }
        });
    }
    {
        let slot = slot.clone();
        use_effect(move || {
            let doc = doc();
            if let Some(island) = slot.borrow().as_ref() {
                island.post(&EditorCommand::SetDoc { doc });
            }
        });
    }
    {
        let slot = slot.clone();
        use_effect(move || {
            let read_only = read_only();
            if let Some(island) = slot.borrow().as_ref() {
                island.post(&EditorCommand::SetReadOnly { read_only });
            }
        });
    }
    {
        let slot = slot.clone();
        use_effect(move || {
            let unresolved = unresolved();
            if let Some(island) = slot.borrow().as_ref() {
                island.post(&EditorCommand::SetUnresolved { unresolved });
            }
        });
    }
    {
        let slot = slot.clone();
        use_effect(move || {
            if focus_requests() == 0 {
                return;
            }
            if let Some(island) = slot.borrow().as_ref() {
                island.post(&EditorCommand::Focus);
            }
        });
    }
    {
        let slot = slot.clone();
        use_drop(move || {
            slot.borrow_mut().take();
        });
    }

    rsx! {
        div { class: "min-h-0 flex-1 {class}", "data-editor": "json", onmounted: mount }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            json(EditorCommand::SetUnresolved {
                unresolved: Some(Unresolved {
                    names: vec!["host".into()],
                    environment: "Local".into()
                })
            }),
            r#"{"type":"setUnresolved","unresolved":{"names":["host"],"environment":"Local"}}"#
        );
        let event = |text: &str| serde_json::from_str::<EditorEvent>(text).ok();
        assert_eq!(event(r#"{"type":"ready"}"#), Some(EditorEvent::Ready));
        assert_eq!(
            event(r#"{"type":"commit","doc":"x"}"#),
            Some(EditorEvent::Commit { doc: "x".into() })
        );
        assert_eq!(
            event(r#"{"type":"tokenClick","name":"host"}"#),
            Some(EditorEvent::TokenClick { name: "host".into() })
        );
    }
}

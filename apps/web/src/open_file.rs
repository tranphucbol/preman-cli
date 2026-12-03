//! Opening the file a proto failure points at: at its line and column in the user's editor when
//! the shell found one that takes a line, at its top in the default app otherwise (record 093).

use dioxus::core::spawn_forever;
use dioxus::prelude::*;

use crate::bridge;
use crate::controls::{Tier, Variant, button_class};
use crate::model::protos::OpenAt;
use crate::session::SessionStore;

/// The editor the shell would open a line in, by name: one answer for the whole page.
#[derive(Clone, Copy)]
pub struct LineEditor(Signal<Option<String>>);

impl Default for LineEditor {
    fn default() -> Self {
        Self(Signal::new(None))
    }
}

/// That editor, asked again each time a caller mounts: the last answer draws the label at once,
/// and an editor installed while the app runs is found the next time a failure shows.
pub fn use_line_editor() -> Signal<Option<String>> {
    let own = use_signal(|| None);
    let mut known = try_use_context::<LineEditor>().map_or(own, |shared| shared.0);
    use_hook(move || {
        spawn(async move {
            if let Ok(name) = bridge::line_editor().await
                && *known.peek() != name
            {
                known.set(name);
            }
        });
    });
    known
}

/// `Open <file> at L:C` beside a failure that says where it is: the same action as the method
/// picker's, wherever else a proto failure shows its place. `before` runs first, as a popover's
/// dismissal does.
#[component]
pub fn OpenFileButton(
    #[props(default)] id: Option<&'static str>,
    open: OpenAt,
    #[props(default)] before: Option<EventHandler<()>>,
) -> Element {
    let session = use_context::<SessionStore>();
    let line_editor = use_line_editor();
    let editor = line_editor.read().clone();
    let label = open.label(editor.is_some());
    let hint = open.hint(editor.as_deref());
    rsx! {
        button {
            id,
            r#type: "button",
            class: button_class(Variant::Neutral, Some(Tier::Chrome)),
            title: "{hint}",
            "data-open-file": "{open.file}",
            onclick: move |_| {
                if let Some(before) = before {
                    before.call(());
                }
                open_file(session, open.clone());
            },
            "{label}"
        }
    }
}

/// Hands `open` to the shell. Not tied to the caller: a popover that closes on the click still
/// gets its failure, if there is one, onto the banner.
pub fn open_file(session: SessionStore, open: OpenAt) {
    spawn_forever(async move {
        if let Err(error) = bridge::open_file(&open).await {
            session.fail(error);
        }
    });
}

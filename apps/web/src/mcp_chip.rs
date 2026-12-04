//! The MCP chip at the right of the status bar (record 099): a fact, not a warning, so it is
//! drawn as the bar's other facts are, with one dot carrying the state. It never opens anything on
//! its own; a click shows the agents, or the settings when the server failed.

use dioxus::prelude::*;

use crate::agent_window::AgentsStore;
use crate::layout::LayoutStore;
use crate::model::agents::ChipTone;
use crate::session::{Overlay, SessionStore};

const CHIP: &str = "flex h-control shrink-0 items-center gap-1.5 rounded-sm px-1.5 text-2xs hover:bg-hover";
pub const AGENTS_SECTION_ID: &str = "sidebar-agents";

fn tone_class(tone: ChipTone) -> (&'static str, &'static str) {
    match tone {
        ChipTone::Idle => ("text-ink-dim", "border border-glyph"),
        ChipTone::Recent => ("text-ink", "bg-ok/50"),
        ChipTone::Running => ("text-ink", "bg-ok"),
        ChipTone::Failed => ("text-danger", "bg-danger"),
    }
}

#[component]
pub fn McpChip() -> Element {
    let agents = use_context::<AgentsStore>();
    let layout = use_context::<LayoutStore>();
    let session = use_context::<SessionStore>();
    let Some(chip) = agents.chip() else {
        return rsx! {};
    };
    let (text, dot) = tone_class(chip.tone);
    let failed = chip.tone == ChipTone::Failed;
    rsx! {
        button {
            r#type: "button",
            id: "mcp-chip",
            class: "{CHIP} {text}",
            "data-tone": chip.tone.name(),
            // The label is the visible text, so speech input can say what it reads.
            title: "{chip.title}",
            onclick: move |_| {
                if failed {
                    let mut on_mcp = session.settings_on_mcp;
                    on_mcp.set(true);
                    let mut overlay = session.overlay;
                    overlay.set(Some(Overlay::Settings));
                    return;
                }
                let mut open = layout.sidebar_open;
                open.set(true);
                let mut sections = layout.sections;
                sections.write().agents = true;
                spawn(async move {
                    crate::dom::next_frame_within().await;
                    scroll_to_agents();
                });
            },
            span { class: "inline-block size-1.5 shrink-0 rounded-full {dot}" }
            span { class: "whitespace-nowrap", "{chip.label}" }
        }
    }
}

fn scroll_to_agents() {
    let Some(element) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id(AGENTS_SECTION_ID))
    else {
        return;
    };
    element.scroll_into_view();
}

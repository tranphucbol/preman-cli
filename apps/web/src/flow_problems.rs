//! What keeps a flow from running, said where the user is building it rather than in a bar
//! above the canvas: each card marks its own, the header's chip lists them all, and Run with a
//! problem left opens that list instead of starting a run the engine would refuse.

use dioxus::prelude::*;

use crate::flow_canvas::{SceneMemo, reveal};
use crate::flow_editor::{FlowState, Popup, run_flow};
use crate::icons::{self, MARK_SIZE, glyph};
use crate::model::flow::problem::{Concern, Problem, plural, problems};
use crate::model::flow::view::Scene;
use crate::session::SessionStore;

const POPOVER: &str =
    "absolute z-menu flex w-80 flex-col rounded-popover border border-line-strong bg-panel py-1 shadow-popover";
const POPOVER_TITLE: &str = "flex h-control items-center gap-1.5 px-3 text-xs font-semibold text-ink";
const PROBLEM_ROW: &str =
    "flex w-full flex-col items-start gap-0.5 px-3 py-1.5 text-left hover:bg-hover focus-visible:bg-hover outline-none";
/// The most rows the list shows before it scrolls.
const LIST: &str = "flex max-h-72 flex-col overflow-y-auto overscroll-contain";

/// The flow's problems as the page says them, none while the file does not parse.
pub fn flow_problems(state: FlowState, session: SessionStore) -> Vec<Problem> {
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    state
        .draft
        .read()
        .as_ref()
        .and_then(|draft| draft.view.as_ref())
        .map(|view| problems(view, &kinds))
        .unwrap_or_default()
}

/// Takes the user to `problem`: its block selected and in view, its side panel on Config with
/// focus in the field it is about.
pub fn show_problem(state: FlowState, scene: &Scene, problem: &Problem) {
    let Some(node) = problem.node.as_deref() else {
        return;
    };
    let field = match &problem.concern {
        Concern::Field(key) => Some(key.clone()),
        _ => None,
    };
    state.inspect(node, field);
    reveal(state, scene, node);
}

/// Run, from the button or Cmd+Enter: a flow with a problem left is not sent to the engine,
/// which would only refuse it; the problems open over Run and the first one's block is shown.
pub fn try_run(mut state: FlowState, session: SessionStore, scene: &Scene) {
    let found = flow_problems(state, session);
    if found.is_empty() {
        state.popup.set(None);
        run_flow(session, &state.node_id.peek());
        return;
    }
    state.popup.set(Some(Popup::RunProblems));
    if let Some(first) = found.iter().find(|problem| problem.node.is_some()) {
        show_problem(state, scene, first);
    }
}

/// The list of the flow's problems: under the header's chip, or over Run when a run was asked.
#[component]
pub fn ProblemsPopover(over_run: bool) -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let found = flow_problems(state, session);
    if found.is_empty() {
        return rsx! {};
    }
    let (place, heading) = if over_run {
        let count = plural(found.len(), "problem");
        ("bottom-full left-0 mb-2", format!("Fix {count} to run"))
    } else {
        ("top-full left-0 mt-1", plural(found.len(), "problem"))
    };
    rsx! {
        div {
            id: "flow-problems-list",
            class: "{POPOVER} {place}",
            role: "dialog",
            "aria-label": "{heading}",
            onpointerdown: move |event| event.stop_propagation(),
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Escape {
                    event.stop_propagation();
                    state.popup.set(None);
                }
            },
            p { class: POPOVER_TITLE,
                {glyph(icons::WARNING_FILL, MARK_SIZE, "shrink-0 text-warn")}
                "{heading}"
            }
            div { class: LIST,
                for (index, problem) in found.into_iter().enumerate() {
                    button {
                        key: "{index}",
                        r#type: "button",
                        class: PROBLEM_ROW,
                        disabled: problem.node.is_none(),
                        "data-problem-row": problem.node.clone().unwrap_or_default(),
                        onclick: {
                            let problem = problem.clone();
                            move |_| {
                                state.popup.set(None);
                                show_problem(state, &scene.peek(), &problem);
                            }
                        },
                        if let Some(title) = &problem.title {
                            span { class: "max-w-full truncate text-xs text-ink", "{title}" }
                        }
                        span { class: "text-2xs text-ink-dim", "{problem.said()}" }
                    }
                }
            }
        }
    }
}

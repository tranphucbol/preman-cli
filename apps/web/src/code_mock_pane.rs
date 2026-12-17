//! A code mock's overlay (record 126): the script Postman reads from `postman/mocks/<mock>/`, the
//! scenario calls without `x-mock-scenario` get, and below it what the running mock did: its
//! calls, the lines it wrote outside a call, its `pm.state` and the `// @endpoint`s it names. The
//! engine host runs the mock; the page holds the viewed mock's calls and lines only.

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use futures_util::FutureExt;

use protocol::mock::{
    CodeMock, CodeMockList, CodeMockSettings, CodeMockSource, CodeMockState, CodeMockStatus, MockStateValue,
    ScriptAnswer,
};
use protocol::{EngineCall, EngineError, EnginePush};

use crate::bridge;
use crate::controls::{
    Banner, BannerTone, Button, CopyButton, CopyRead, IconButton, IconTone, Variant, notice, tone_tag,
};
use crate::editor::{CodeEditor, EditorEvent};
use crate::history_pane::clock;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::method::method_class;
use crate::mock_pane::{CallsView, MockStore};
use crate::model::body::CodeLanguage;
use crate::model::body::format_bytes;
use crate::model::code_mock::{
    LogLines, SHARED_SESSION, code_failure_text, code_moved_note, code_state_tag, default_scenario, end_sentence,
    endpoint_rows, scenario_header, scenario_name_problem, state_sessions, value_preview, value_text,
};
use crate::model::mock::{CallFilter, CallRing, PORT_HINT, address_url, journal_url, parse_port, with_millis};
use crate::select::{Choice, Select};
use crate::session::{Ask, SessionStore};
use crate::shell::AppearanceStore;
use crate::variables_pane::use_escape;
use crate::workspace::WorkspaceStore;

const SEGMENTS: &str = "flex h-control-lg shrink-0 items-stretch rounded-sm border border-line-strong bg-control p-px";
const SEGMENT: &str = "flex items-center gap-1 rounded-sm px-2 text-xs text-ink-dim hover:text-ink aria-pressed:bg-selected aria-pressed:text-ink";
const FIELD: &str = "h-control-lg min-w-0 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink placeholder:text-ink-faint outline-none focus:border-accent aria-invalid:border-danger disabled:text-ink-faint";
const FILTER_PLACEHOLDER: &str = "Filter";
const BAR: &str = "flex h-bar shrink-0 items-center gap-2 border-b border-line px-gutter";
const FAINT_LINE: &str = "px-gutter py-1.5 text-2xs text-ink-faint";
const CELL: &str = "h-row px-2 text-left align-middle";
const HEAD_CELL: &str = "h-row px-2 text-left align-middle text-2xs font-normal text-ink-faint";
const METHOD_WIDTH: &str = "width: 7ch";
const METHOD_COLUMN: &str = "shrink-0 text-right font-mono text-2xs uppercase";
const START_LABEL: &str = "Start mock";
const STOP_LABEL: &str = "Stop mock";
const CLEAR_SESSION_LABEL: &str = "Clear session";
const DELETE_KEY_LABEL: &str = "Delete key";
const NOTE_KIND: &str = "w-14 shrink-0 font-mono text-2xs text-ink-faint";
const PREVIEW_CHARS: usize = 80;
const ADD_SCENARIO_TITLE: &str = "Add scenario";
const NEW_MOCK_TITLE: &str = "New mock";
const DEFAULT_LABEL: &str = "Calls without the header use";
const NO_LINES: &str = "No lines yet. What the script logs outside a call shows here.";
const NO_LINE_MATCHES: &str = "No line matches the filter.";
const NO_ENDPOINTS: &str = "Add `// @endpoint METHOD /path` comments to list endpoints here.";
const NO_STATE: &str = "pm.state holds nothing in this session.";
const NOT_KEPT: &str = "History is off in Settings, so pm.state is kept only while the mock runs.";
const NEEDS_NODE: &str = "This mock needs Node, so preman cannot run it.";
const READ_ONLY: &str = "A dependency mock: preman runs it but does not edit postman/.dependencies.";
const SAVED_RELOADS: &str = "Saving reloads the running mock; pm.state stays.";
const SPLIT_EDITOR: &str = "flex min-h-0 flex-[3] flex-col border-b border-line";
const SPLIT_PANEL: &str = "flex min-h-0 flex-[2] flex-col";

/// The code mocks the workspace holds and the one the overlay shows.
#[derive(Clone, Copy)]
pub struct CodeMockStore {
    pub list: Signal<Option<CodeMockList>>,
    pub viewed: Signal<Option<String>>,
    /// The start the viewed mock's calls belong to; a new start begins a new list.
    pub session: Signal<Option<String>>,
    pub calls: Signal<CallRing>,
    pub lines: Signal<LogLines>,
    /// Bumped when the viewed mock's `pm.state` changed.
    pub state_changed: Signal<u64>,
    pub busy: Signal<bool>,
    /// Bumped by the save shortcut while the overlay shows.
    pub save_requests: Signal<u32>,
}

impl CodeMockStore {
    pub fn new() -> Self {
        Self {
            list: Signal::new(None),
            viewed: Signal::new(None),
            session: Signal::new(None),
            calls: Signal::new(CallRing::default()),
            lines: Signal::new(LogLines::default()),
            state_changed: Signal::new(0),
            busy: Signal::new(false),
            save_requests: Signal::new(0),
        }
    }

    pub fn mock(self, key: &str) -> Option<CodeMock> {
        self.list
            .read()
            .as_ref()?
            .mocks
            .iter()
            .find(|mock| mock.key == key)
            .cloned()
    }

    fn viewing(self, key: &str) -> bool {
        self.viewed.peek().as_deref() == Some(key)
    }

    pub fn receive(self, push: EnginePush) {
        match push {
            EnginePush::CodeMocks { list } => {
                let mut held = self.list;
                held.set(Some(list));
            }
            EnginePush::CodeMockState { mock, state } => self.take_state(&mock, state),
            EnginePush::CodeMockCalls { mock, session, calls } if self.viewing(&mock) => {
                self.follow_session(&session);
                let mut ring = self.calls;
                ring.write().merge(calls);
            }
            EnginePush::CodeMockLogs { mock, records } if self.viewing(&mock) => {
                let mut lines = self.lines;
                lines.write().merge(records);
            }
            EnginePush::CodeMockStateChanged { mock, .. } if self.viewing(&mock) => {
                let mut changed = self.state_changed;
                changed += 1;
            }
            _ => {}
        }
    }

    fn follow_session(self, session: &str) {
        if self.session.peek().as_deref() != Some(session) {
            let (mut held, mut ring) = (self.session, self.calls);
            held.set(Some(session.to_owned()));
            ring.write().clear();
        }
    }

    fn take_state(self, key: &str, state: CodeMockState) {
        if let CodeMockState::Listening { session, .. } = &state
            && self.viewing(key)
        {
            self.follow_session(session);
        }
        let mut list = self.list;
        if let Some(mock) = list
            .write()
            .as_mut()
            .and_then(|list| list.mocks.iter_mut().find(|mock| mock.key == key))
        {
            mock.state = state;
        }
    }

    /// Shows `key`: its calls and lines as the host holds them now.
    pub fn view(self, key: String) {
        let (mut viewed, mut session, mut calls, mut lines) = (self.viewed, self.session, self.calls, self.lines);
        viewed.set(Some(key.clone()));
        session.set(None);
        calls.write().clear();
        lines.write().clear();
        spawn(async move {
            let Ok(status) = bridge::engine::<CodeMockStatus>(EngineCall::CodeMockStatus { mock: key.clone() }).await
            else {
                return;
            };
            if !self.viewing(&key) {
                return;
            }
            if let CodeMockState::Listening { session: started, .. } = &status.state {
                session.set(Some(started.clone()));
            }
            calls.write().replace(status.calls);
            lines.write().replace(status.logs);
            self.take_state(&key, status.state);
        });
    }

    fn act(self, call: EngineCall, key: String, session: SessionStore) {
        let mut busy = self.busy;
        if *busy.peek() {
            return;
        }
        busy.set(true);
        spawn(async move {
            let answer = bridge::engine::<CodeMockState>(call).await;
            busy.set(false);
            match answer {
                Ok(state) => self.take_state(&key, state),
                Err(error) => session.fail(error),
            }
        });
    }

    pub fn start(self, key: String, settings: CodeMockSettings, session: SessionStore) {
        let call = EngineCall::CodeMockStart {
            mock: key.clone(),
            settings,
            remembered: false,
            kept: Vec::new(),
        };
        self.act(call, key, session);
    }

    pub fn stop(self, key: String, session: SessionStore) {
        self.act(EngineCall::CodeMockStop { mock: key.clone() }, key, session);
    }

    pub fn clear(self, key: String, session: SessionStore) {
        spawn(async move {
            match bridge::engine::<Option<()>>(EngineCall::CodeMockClear { mock: key.clone() }).await {
                Ok(_) if self.viewing(&key) => {
                    let (mut calls, mut lines) = (self.calls, self.lines);
                    calls.write().clear();
                    lines.write().clear();
                }
                Ok(_) => {}
                Err(error) => session.fail(error),
            }
        });
    }
}

/// Reads the workspace's code mocks whenever another workspace shows.
pub fn use_code_mocks(store: CodeMockStore, workspace: WorkspaceStore) {
    use_effect(move || {
        let root = (workspace.root)();
        let (mut list, mut viewed) = (store.list, store.viewed);
        list.set(None);
        viewed.set(None);
        if root.is_none() {
            return;
        }
        spawn(async move {
            match bridge::engine::<CodeMockList>(EngineCall::CodeMocks).await {
                Ok(listed) => list.set(Some(listed)),
                Err(error) => web_sys::console::info_1(&format!("no code mocks: {}", error.message).into()),
            }
        });
    });
}

/// Asks for a new mock's name, writes it under `postman/mocks/` and opens it.
pub fn ask_new_mock(session: SessionStore, on_made: impl Fn(String) + 'static) {
    let on_made = std::rc::Rc::new(on_made);
    session.ask_checked_name(
        NEW_MOCK_TITLE.to_owned(),
        "Create",
        String::new(),
        std::rc::Rc::new(move |name: String| {
            let on_made = on_made.clone();
            async move {
                match bridge::engine::<CodeMock>(EngineCall::CodeMockCreate { name }).await {
                    Ok(mock) => {
                        on_made(mock.key);
                        None
                    }
                    Err(error) => Some(refusal(error)),
                }
            }
            .boxed_local()
        }),
    );
}

fn refusal(error: EngineError) -> String {
    std::iter::once(error.message)
        .chain(error.details)
        .collect::<Vec<_>>()
        .join("; ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Calls,
    Lines,
    State,
    Endpoints,
}

impl View {
    const ALL: [(View, &'static str); 4] = [
        (View::Calls, "Calls"),
        (View::Lines, "Log"),
        (View::State, "State"),
        (View::Endpoints, "Endpoints"),
    ];
}

#[component]
pub fn CodeMockPane(mock: String, on_dismiss: EventHandler<()>) -> Element {
    use_escape(on_dismiss);
    let store = use_context::<CodeMockStore>();
    let examples = use_context::<MockStore>();
    let session = use_context::<SessionStore>();
    let appearance = use_context::<AppearanceStore>();
    let variant = use_memo(move || (appearance.preferences)().theme().variant);
    let key = mock;
    let mut view = use_signal(|| View::Calls);
    let mut text = use_signal(String::new);
    let selected = use_signal(|| None::<u64>);
    let count = use_signal(String::new);
    let mut port_text = use_signal(String::new);
    let mut port_error = use_signal(|| None::<String>);
    let mut chosen = use_signal(|| None::<String>);
    let mut edited = use_signal(|| None::<String>);
    let mut source = use_signal(|| None::<Result<CodeMockSource, String>>);
    let mut saved_text = use_signal(String::new);
    let mut draft = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let mut save_failure = use_signal(|| None::<String>);

    {
        let key = key.clone();
        use_hook(move || store.view(key));
    }
    // The file the editor holds: the edited scenario's, read again when another is picked.
    {
        let key = key.clone();
        use_effect(move || {
            let scenario = edited();
            let key = key.clone();
            spawn(async move {
                let answer = bridge::engine::<CodeMockSource>(EngineCall::CodeMockSource { mock: key, scenario })
                    .await
                    .map_err(|error| error.message);
                if let Ok(read) = &answer {
                    saved_text.set(read.text.clone());
                    draft.set(read.text.clone());
                }
                save_failure.set(None);
                source.set(Some(answer));
            });
        });
    }
    let save = {
        let key = key.clone();
        move || {
            if *saving.peek() || *draft.peek() == *saved_text.peek() {
                return;
            }
            saving.set(true);
            let (key, scenario, text) = (key.clone(), edited.peek().clone(), draft.peek().clone());
            spawn(async move {
                let answer = bridge::engine::<CodeMockSource>(EngineCall::CodeMockSave {
                    mock: key,
                    scenario,
                    text,
                })
                .await;
                saving.set(false);
                match answer {
                    Ok(written) => {
                        saved_text.set(written.text);
                        save_failure.set(None);
                    }
                    Err(error) => save_failure.set(Some(refusal(error))),
                }
            });
        }
    };
    {
        let mut save = save.clone();
        let mut seen = use_signal(|| *store.save_requests.peek());
        use_effect(move || {
            let asked = (store.save_requests)();
            if asked != *seen.peek() {
                seen.set(asked);
                save();
            }
        });
    }

    let Some(mock) = store.mock(&key) else {
        return rsx! {
            div { id: "code-mock-pane", class: "flex min-h-0 flex-1 flex-col",
                div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                    span { class: "text-xs font-medium text-ink", "Mock" }
                    div { class: "flex-1" }
                    IconButton { label: "Close mock", onclick: move |_| on_dismiss.call(()), {glyph(icons::CLOSE, ICON_SIZE, "")} }
                }
                {notice("This mock is no longer in the workspace.")}
            }
        };
    };
    let state = mock.state.clone();
    let listening = matches!(state, CodeMockState::Listening { .. });
    let address = state.address().map(str::to_owned);
    let (tag, tone) = code_state_tag(&state);
    let busy = (store.busy)();
    let running_scenario = match &state {
        CodeMockState::Listening { scenario, .. } => Some(scenario.clone()),
        _ => None,
    };
    let fallback = running_scenario
        .clone()
        .unwrap_or_else(|| default_scenario(&mock, chosen().as_deref()).to_owned());
    let shown_scenario = edited().unwrap_or_else(|| default_scenario(&mock, None).to_owned());
    let file = source
        .read()
        .as_ref()
        .and_then(|read| read.as_ref().ok())
        .map(|read| read.file.clone())
        .unwrap_or_default();
    let dirty = draft() != saved_text();
    let read_only = mock.dependency;
    let header_line = scenario_header(&fallback);
    let header_read: CopyRead = {
        let line = header_line.clone();
        Callback::new(move |()| {
            let line = line.clone();
            async move { Some(line) }.boxed_local()
        })
    };
    let address_read: CopyRead = {
        let address = address.clone();
        Callback::new(move |()| {
            let url = address.as_deref().map(address_url);
            async move { url }.boxed_local()
        })
    };
    let start = {
        let key = key.clone();
        move |port: Option<u16>| {
            let settings = CodeMockSettings {
                port,
                environment: session.environment.peek().clone().flatten(),
                scenario: chosen.peek().clone(),
                ..CodeMockSettings::default()
            };
            store.start(key.clone(), settings, session);
        }
    };
    let start_typed = {
        let start = start.clone();
        move |_: ()| match parse_port(&port_text.peek()) {
            Ok(port) => {
                port_error.set(None);
                start(port);
            }
            Err(message) => port_error.set(Some(message)),
        }
    };
    let add_scenario = {
        let (key, mock) = (key.clone(), mock.clone());
        move |_| {
            let (key, mock) = (key.clone(), mock.clone());
            session.ask_checked_name(
                ADD_SCENARIO_TITLE.to_owned(),
                "Add",
                String::new(),
                std::rc::Rc::new(move |name: String| {
                    let (key, problem) = (key.clone(), scenario_name_problem(&name, &mock));
                    async move {
                        if let Some(problem) = problem {
                            return Some(problem);
                        }
                        let name = name.trim().to_owned();
                        let call = EngineCall::CodeMockAddScenario {
                            mock: key,
                            name: name.clone(),
                        };
                        match bridge::engine::<CodeMock>(call).await {
                            Ok(_) => {
                                edited.set(Some(name));
                                None
                            }
                            Err(error) => Some(refusal(error)),
                        }
                    }
                    .boxed_local()
                }),
            );
        }
    };
    let stop_key = key.clone();
    let clear_key = key.clone();
    let has_activity = !store.calls.read().is_empty() || !store.lines.read().is_empty();

    rsx! {
        div { id: "code-mock-pane", class: "flex min-h-0 flex-1 flex-col", "data-state": "{tag}", "data-mock": "{mock.name}",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { id: "code-mock-title", class: "truncate text-xs font-medium text-ink", "{mock.title}" }
                span { id: "code-mock-state", {tone_tag(tag, tone)} }
                if let Some(address) = address.as_deref() {
                    span { id: "code-mock-address", class: "truncate font-mono text-2xs text-ink-dim select-text", "{address_url(address)}" }
                    CopyButton { label: "Copy address", read: address_read }
                }
                div { class: "flex-1" }
                if dirty && !read_only {
                    Button { id: "code-mock-save", variant: Variant::Neutral, disabled: saving(), onclick: {
                        let mut save = save.clone();
                        move |_| save()
                    }, "Save" }
                }
                if !listening {
                    input {
                        id: "code-mock-port",
                        class: "{FIELD} w-20 font-mono",
                        r#type: "text",
                        inputmode: "numeric",
                        placeholder: mock.port.map(|port| port.to_string()).unwrap_or_else(|| "auto".to_owned()),
                        "aria-label": "Port",
                        "aria-invalid": port_error().is_some().then_some("true"),
                        title: PORT_HINT,
                        spellcheck: false,
                        value: "{port_text}",
                        oninput: move |event| {
                            port_error.set(None);
                            port_text.set(event.value());
                        },
                        onkeydown: {
                            let mut start_typed = start_typed.clone();
                            move |event: KeyboardEvent| {
                                if event.key() == Key::Enter {
                                    start_typed(());
                                }
                            }
                        },
                    }
                }
                if listening {
                    IconButton {
                        id: "code-mock-stop",
                        tone: IconTone::Danger,
                        label: STOP_LABEL,
                        disabled: busy,
                        onclick: move |_| store.stop(stop_key.clone(), session),
                        {glyph(icons::STOP, ICON_SIZE, "")}
                    }
                } else {
                    IconButton {
                        id: "code-mock-start",
                        tone: IconTone::Ok,
                        label: START_LABEL,
                        disabled: busy || mock.needs_node.is_some(),
                        onclick: {
                            let mut start_typed = start_typed.clone();
                            move |_| start_typed(())
                        },
                        {glyph(icons::PLAY, ICON_SIZE, "")}
                    }
                }
                IconButton {
                    id: "code-mock-clear",
                    label: "Clear calls and log",
                    disabled: !has_activity,
                    onclick: move |_| store.clear(clear_key.clone(), session),
                    {glyph(icons::CLEAR, ICON_SIZE, "")}
                }
                IconButton {
                    id: "code-mock-close",
                    label: "Close mock",
                    onclick: move |_| on_dismiss.call(()),
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            if let Some(message) = port_error() {
                p { id: "code-mock-port-error", class: "{FAINT_LINE} shrink-0 border-b border-line text-danger", "{message}" }
            }
            if let Some(message) = code_failure_text(&state) {
                div { id: "code-mock-failure", class: "flex shrink-0 flex-col",
                    Banner {
                        tone: BannerTone::Danger,
                        message,
                        details: match &state {
                            CodeMockState::Failed { details, busy_port: None, .. } => details.clone(),
                            _ => Vec::new(),
                        },
                        if matches!(state, CodeMockState::Failed { busy_port: Some(_), .. }) {
                            Button {
                                variant: Variant::Neutral,
                                disabled: busy,
                                onclick: {
                                    let start = start.clone();
                                    move |_| {
                                        port_text.set(String::new());
                                        start(Some(0));
                                    }
                                },
                                "Pick a free port"
                            }
                        }
                    }
                }
            }
            if let Some(needs) = mock.needs_node.as_deref() {
                div { id: "code-mock-needs-node", class: "flex shrink-0 flex-col",
                    Banner { tone: BannerTone::Warn, message: NEEDS_NODE.to_owned(), detail: Some(needs.to_owned()) }
                }
            }
            if let Some(note) = code_moved_note(&state) {
                p { class: "{FAINT_LINE} shrink-0 border-b border-line", "{note}" }
            }
            for warning in mock.warnings.iter() {
                p { class: "{FAINT_LINE} shrink-0 border-b border-line", "data-warning": "", "{warning}" }
            }
            div { id: "code-mock-scenarios", class: BAR,
                div { class: SEGMENTS, role: "group", "aria-label": "Scenario file",
                    for scenario in mock.scenarios.iter() {
                        {
                            let name = scenario.name.clone();
                            let pressed = name == shown_scenario;
                            let missing = scenario.missing;
                            let conditions = scenario.conditions.join(", ");
                            rsx! {
                                button {
                                    key: "{name}",
                                    r#type: "button",
                                    id: "code-mock-scenario-{name}",
                                    class: SEGMENT,
                                    title: "{conditions}",
                                    "aria-pressed": "{pressed}",
                                    onclick: {
                                        let name = name.clone();
                                        move |_| edited.set(Some(name.clone()))
                                    },
                                    "{name}"
                                    if missing {
                                        span { class: "text-danger", " missing" }
                                    }
                                }
                            }
                        }
                    }
                }
                if !read_only {
                    IconButton { id: "code-mock-add-scenario", label: ADD_SCENARIO_TITLE, onclick: add_scenario, {glyph(icons::ADD, ICON_SIZE, "")} }
                }
                span { id: "code-mock-file", class: "min-w-0 truncate font-mono text-2xs text-ink-faint", title: "{file}", "{file}" }
                div { class: "flex-1" }
                span { class: "shrink-0 text-xs text-ink-dim", "{DEFAULT_LABEL}" }
                if listening {
                    span { id: "code-mock-default", class: "shrink-0 text-xs text-ink", "{fallback}" }
                } else {
                    Select {
                        id: "code-mock-default".to_owned(),
                        value: fallback.clone(),
                        label: DEFAULT_LABEL.to_owned(),
                        choices: mock.scenarios.iter().map(|scenario| Choice::new(scenario.name.clone(), scenario.name.clone())).collect::<Vec<_>>(),
                        on_change: move |name: String| chosen.set(Some(name)),
                    }
                }
                span { id: "code-mock-header", class: "shrink-0 font-mono text-2xs text-ink-dim select-text", "{header_line}" }
                CopyButton { label: "Copy header", read: header_read }
            }
            div { class: SPLIT_EDITOR,
                match source() {
                    None => rsx! {},
                    Some(Err(message)) => rsx! {
                        div { class: "flex shrink-0 flex-col", Banner { tone: BannerTone::Danger, message } }
                    },
                    Some(Ok(read)) => rsx! {
                        if let Some(message) = save_failure() {
                            div { id: "code-mock-save-failure", class: "flex shrink-0 flex-col", Banner { tone: BannerTone::Danger, message } }
                        }
                        p { class: "{FAINT_LINE} shrink-0", if read_only { "{READ_ONLY}" } else { "{SAVED_RELOADS}" } }
                        for file in std::iter::once(read.file.clone()) {
                            CodeEditor {
                                key: "{file}",
                                doc: saved_text,
                                variant,
                                language: CodeLanguage::Javascript,
                                read_only: read_only,
                                on_event: move |event| {
                                    if let EditorEvent::Commit { doc } = event {
                                        draft.set(doc);
                                    }
                                },
                                class: "flex min-h-0 flex-1 flex-col",
                            }
                        }
                    },
                }
            }
            div { class: SPLIT_PANEL,
                div { class: BAR,
                    div { class: SEGMENTS, role: "group", "aria-label": "View",
                        for (each , label) in View::ALL {
                            button {
                                key: "{label}",
                                r#type: "button",
                                id: "code-mock-view-{label.to_lowercase()}",
                                class: SEGMENT,
                                "aria-pressed": "{view() == each}",
                                onclick: move |_| view.set(each),
                                "{label}"
                            }
                        }
                    }
                    if view() != View::Endpoints {
                        input {
                            id: "code-mock-filter",
                            class: "{FIELD} w-full max-w-60 flex-1",
                            r#type: "text",
                            placeholder: FILTER_PLACEHOLDER,
                            "aria-label": FILTER_PLACEHOLDER,
                            spellcheck: false,
                            value: "{text}",
                            oninput: move |event| text.set(event.value()),
                        }
                    }
                    div { class: "flex-1" }
                    span { id: "code-mock-count", class: "shrink-0 text-2xs text-ink-faint tabular-nums", "{count}" }
                }
                match view() {
                    View::Calls => rsx! {
                        CallsView {
                            text: text(),
                            filter: CallFilter::All,
                            selected,
                            address: address.clone(),
                            count,
                            on_dismiss,
                            calls: store.calls,
                            mock: Some(key.clone()),
                        }
                    },
                    View::Lines => rsx! {
                        LinesView { text: text(), count }
                    },
                    View::State => rsx! {
                        StateView { mock: key.clone(), text: text(), count, kept: (examples.history_on)() }
                    },
                    View::Endpoints => rsx! {
                        EndpointsView { mock: mock.clone(), address: address.clone(), count }
                    },
                }
            }
        }
    }
}

fn set_count(mut count: Signal<String>, counted: String) {
    if *count.peek() != counted {
        count.set(counted);
    }
}

#[component]
fn LinesView(text: String, count: Signal<String>) -> Element {
    let store = use_context::<CodeMockStore>();
    let lines = store.lines.read().shown(&text);
    let counted = match lines.len() {
        1 => "1 line".to_owned(),
        n => format!("{n} lines"),
    };
    use_effect(use_reactive!(|counted| set_count(count, counted)));
    let filtered = !text.trim().is_empty();
    rsx! {
        div { id: "code-mock-lines", class: "flex min-h-0 flex-1 flex-col overflow-auto py-1",
            if lines.is_empty() {
                {notice(if filtered { NO_LINE_MATCHES } else { NO_LINES })}
            }
            for line in lines {
                div { key: "{line.seq}", class: "flex shrink-0 items-baseline gap-2 px-gutter py-0.5", "data-kind": "{line.note.kind}",
                    span { class: "shrink-0 font-mono text-2xs text-ink-faint", "{with_millis(&clock(line.at), line.at)}" }
                    span { class: NOTE_KIND, "{line.note.kind}" }
                    span { class: note_class(&line.note.kind), "{line.note.text}" }
                }
            }
        }
    }
}

fn note_class(kind: &str) -> &'static str {
    match kind {
        "error" | "warn" | "fail" => "min-w-0 font-mono text-2xs whitespace-pre-wrap text-danger select-text",
        _ => "min-w-0 font-mono text-2xs whitespace-pre-wrap text-ink select-text",
    }
}

/// What a code mock's handler wrote during one call: console lines, `pm.state` changes, tests.
#[component]
pub fn CallNotes(told: ScriptAnswer) -> Element {
    rsx! {
        div { id: "mock-call-notes", class: "flex min-h-0 flex-1 flex-col overflow-auto py-1",
            if let Some(end) = told.end.as_ref() {
                p { id: "mock-call-end", class: "shrink-0 px-gutter py-0.5 text-xs text-ink-dim", "{end_sentence(end)}" }
            }
            if told.notes.is_empty() && told.end.is_none() {
                {notice("The handler wrote nothing during this call.")}
            }
            for (index , note) in told.notes.iter().enumerate() {
                div { key: "{index}", class: "flex shrink-0 items-baseline gap-2 px-gutter py-0.5", "data-kind": "{note.kind}",
                    span { class: NOTE_KIND, "{note.kind}" }
                    span { class: note_class(&note.kind), "{note.text}" }
                    if let Some(detail) = note.detail.as_deref() {
                        span { class: "min-w-0 truncate font-mono text-2xs text-ink-faint", title: "{detail}", "{detail}" }
                    }
                }
            }
            if told.notes_dropped > 0 {
                p { class: FAINT_LINE, "{told.notes_dropped} more lines were not kept." }
            }
        }
    }
}

#[component]
fn StateView(mock: String, text: String, count: Signal<String>, kept: bool) -> Element {
    let store = use_context::<CodeMockStore>();
    let session_store = use_context::<SessionStore>();
    let appearance = use_context::<AppearanceStore>();
    let variant = use_memo(move || (appearance.preferences)().theme().variant);
    let mut values = use_signal(|| None::<Result<Vec<MockStateValue>, String>>);
    let mut session = use_signal(|| SHARED_SESSION.to_owned());
    let mut picked = use_signal(|| None::<String>);
    let mut asked = use_signal(|| 0_u32);
    let mut reread = use_signal(|| 0_u32);

    {
        let mock = mock.clone();
        use_effect(move || {
            let _changed = (store.state_changed)();
            let _again = reread();
            let mine = *asked.peek() + 1;
            asked.set(mine);
            let mock = mock.clone();
            spawn(async move {
                let answer =
                    bridge::engine::<Vec<MockStateValue>>(EngineCall::CodeMockStateRead { mock, session: None })
                        .await
                        .map_err(|error| error.message);
                if *asked.peek() == mine {
                    values.set(Some(answer));
                }
            });
        });
    }

    let all = values
        .read()
        .as_ref()
        .and_then(|read| read.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let sessions = state_sessions(&all);
    let current = session();
    let wanted = text.trim().to_lowercase();
    let rows: Vec<MockStateValue> = all
        .iter()
        .filter(|value| value.session == current && (wanted.is_empty() || value.key.to_lowercase().contains(&wanted)))
        .cloned()
        .collect();
    let counted = match rows.len() {
        1 => "1 key".to_owned(),
        n => format!("{n} keys"),
    };
    use_effect(use_reactive!(|counted| set_count(count, counted)));
    let chosen = picked()
        .and_then(|key| rows.iter().find(|value| value.key == key).cloned())
        .or_else(|| rows.first().cloned());
    let shown_text = chosen
        .as_ref()
        .map(|value| value_text(&value.value))
        .unwrap_or_default();

    let delete = {
        let mock = mock.clone();
        move |key: String| {
            let (mock, session) = (mock.clone(), session.peek().clone());
            spawn(async move {
                match bridge::engine::<bool>(EngineCall::CodeMockStateDelete { mock, session, key }).await {
                    Ok(_) => reread += 1,
                    Err(error) => session_store.fail(error),
                }
            });
        }
    };
    let clear = {
        let mock = mock.clone();
        move |_| {
            let (mock, name) = (mock.clone(), session.peek().clone());
            session_store.ask(Ask::Confirm {
                title: format!("Clear session {name}?"),
                body: format!("Every pm.state value kept in session {name} is deleted. This cannot be undone."),
                submit: "Clear".to_owned(),
                on_confirm: std::rc::Rc::new(move || {
                    let (mock, session) = (mock.clone(), Some(name.clone()));
                    // The dialog that confirms goes away at once, and a task spawned in its scope with it.
                    spawn_forever(async move {
                        match bridge::engine::<usize>(EngineCall::CodeMockStateClear { mock, session }).await {
                            Ok(_) => {
                                let mut changed = store.state_changed;
                                changed += 1;
                            }
                            Err(error) => session_store.fail(error),
                        }
                    });
                }),
            });
        }
    };

    rsx! {
        div { id: "code-mock-state-view", class: "flex min-h-0 flex-1",
            div { class: "flex w-72 shrink-0 flex-col border-r border-line",
                div { class: BAR,
                    Select {
                        id: "code-mock-session".to_owned(),
                        value: current.clone(),
                        label: "Session".to_owned(),
                        mono: true,
                        choices: session_choices(&sessions, &current),
                        on_change: move |name: String| {
                            picked.set(None);
                            session.set(name);
                        },
                    }
                    div { class: "flex-1" }
                    IconButton {
                        id: "code-mock-state-clear",
                        label: CLEAR_SESSION_LABEL,
                        disabled: rows.is_empty(),
                        onclick: clear,
                        {glyph(icons::CLEAR, ICON_SIZE, "")}
                    }
                }
                if !kept {
                    p { class: FAINT_LINE, "{NOT_KEPT}" }
                }
                if let Some(Err(message)) = values() {
                    div { class: "flex shrink-0 flex-col", Banner { tone: BannerTone::Danger, message } }
                }
                if rows.is_empty() {
                    {notice(NO_STATE)}
                }
                div { class: "min-h-0 flex-1 overflow-auto", role: "listbox", "aria-label": "Keys",
                    for value in rows.iter() {
                        {
                            let key = value.key.clone();
                            let on = chosen.as_ref().is_some_and(|chosen| chosen.key == key);
                            rsx! {
                                button {
                                    key: "{key}",
                                    r#type: "button",
                                    role: "option",
                                    class: "flex h-row w-full items-center gap-2 px-gutter text-left hover:bg-hover aria-selected:bg-selected",
                                    "aria-selected": "{on}",
                                    "data-key": "{key}",
                                    onclick: {
                                        let key = key.clone();
                                        move |_| picked.set(Some(key.clone()))
                                    },
                                    span { class: "min-w-0 flex-1 truncate font-mono text-xs text-ink", "{key}" }
                                    span { class: "shrink-0 text-2xs text-ink-faint tabular-nums", "{format_bytes(value.size)}" }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "flex min-w-0 flex-1 flex-col",
                if let Some(value) = chosen.clone() {
                    div { class: BAR,
                        span { id: "code-mock-state-key", class: "min-w-0 truncate font-mono text-xs text-ink", "{value.key}" }
                        span {
                            id: "code-mock-state-set-by",
                            class: "min-w-0 truncate text-2xs text-ink-faint",
                            "{value_preview(&set_by(&value), PREVIEW_CHARS)}"
                        }
                        div { class: "flex-1" }
                        IconButton {
                            id: "code-mock-state-delete",
                            label: DELETE_KEY_LABEL,
                            onclick: {
                                let delete = delete.clone();
                                let key = value.key.clone();
                                move |_| delete(key.clone())
                            },
                            {glyph(icons::DELETE, ICON_SIZE, "")}
                        }
                    }
                    for key in std::iter::once(value.key.clone()) {
                        CodeEditor {
                            key: "{key}",
                            doc: shown_text.clone(),
                            variant,
                            language: CodeLanguage::Json,
                            read_only: true,
                            on_event: |_| {},
                            class: "flex min-h-0 flex-1 flex-col",
                        }
                    }
                }
            }
        }
    }
}

fn session_choices(sessions: &[String], current: &str) -> Vec<Choice> {
    let mut names = sessions.to_vec();
    if !names.iter().any(|name| name == current) {
        names.insert(0, current.to_owned());
    }
    names.into_iter().map(|name| Choice::new(name.clone(), name)).collect()
}

fn set_by(value: &MockStateValue) -> String {
    let at = with_millis(&clock(value.changed_at), value.changed_at);
    match value.caused_by.as_deref() {
        Some(cause) => format!("set by {cause} at {at}"),
        None => format!("set at {at}"),
    }
}

#[component]
fn EndpointsView(mock: CodeMock, address: Option<String>, count: Signal<String>) -> Element {
    let store = use_context::<CodeMockStore>();
    let rows = endpoint_rows(&mock.endpoints, &store.calls.read());
    let counted = match rows.len() {
        1 => "1 endpoint".to_owned(),
        n => format!("{n} endpoints"),
    };
    use_effect(use_reactive!(|counted| set_count(count, counted)));
    rsx! {
        div { id: "code-mock-endpoints", class: "flex min-h-0 flex-1 flex-col overflow-auto",
            if rows.is_empty() {
                {notice(NO_ENDPOINTS)}
            } else {
                table { class: "w-full shrink-0 border-collapse text-xs",
                    thead {
                        tr { class: "border-b border-line",
                            th { class: HEAD_CELL, style: METHOD_WIDTH, "Method" }
                            th { class: HEAD_CELL, "Path" }
                            th { class: HEAD_CELL, "Line" }
                            th { class: HEAD_CELL, "Calls" }
                            th { class: HEAD_CELL, "Last called" }
                        }
                    }
                    tbody {
                        for row in rows {
                            tr {
                                key: "{row.endpoint.method} {row.endpoint.path}",
                                class: "border-b border-line hover:bg-hover",
                                "data-endpoint": "{row.endpoint.method} {row.endpoint.path}",
                                "data-calls": "{row.calls}",
                                td { class: "{CELL} {METHOD_COLUMN} {method_class(Some(&row.endpoint.method))}", "{row.endpoint.method}" }
                                td { class: "{CELL} font-mono text-2xs text-ink", "{row.endpoint.path}" }
                                td { class: "{CELL} text-ink-faint tabular-nums", "{row.endpoint.line}" }
                                td { class: "{CELL} text-ink-dim tabular-nums", "{row.calls}" }
                                td { class: "{CELL} text-ink-faint",
                                    {row.last.map(|at| with_millis(&clock(at), at)).unwrap_or_default()}
                                }
                            }
                        }
                    }
                }
            }
            if let Some(address) = address.as_deref() {
                p { class: "{FAINT_LINE} pt-2",
                    "Tests read calls from "
                    span { class: "font-mono text-ink-dim select-text", "{journal_url(address)}" }
                    "."
                }
            }
        }
    }
}

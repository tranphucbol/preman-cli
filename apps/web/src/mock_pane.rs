//! The Mock server overlay: the listener the workspace's engine host runs (record 068), the calls
//! it received and the routes it answers from. The host owns the listener; the page holds the
//! last calls (decision 17) and reads one call whole only when it is selected.

use appearance::density::search_row_height;
use dioxus::prelude::*;
use futures_util::FutureExt;
use std::rc::Rc;

use protocol::mock::{CapturedCall, ExampleSource, MockRouteTable, MockSettings, MockState, MockStatus, SavedExample};
use protocol::{EngineCall, EngineError, EnginePush};

use crate::bridge;
use crate::code_mock_pane::CallNotes;
use crate::controls::{
    Banner, BannerTone, Button, CopyButton, CopyRead, IconButton, IconTone, TabTrigger, Variant, notice, tone_tag,
};
use crate::dom;
use crate::editor::CodeEditor;
use crate::history_pane::clock;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::method::method_class;
use crate::model::body::{format_bytes, language_for};
use crate::model::code_mock::{scenario_fact, script_answer};
use crate::model::mock::{
    BodyShown, CallFilter, CallRing, DOT_FAILED, DOT_LISTENING, DOT_STOPPED, PORT_HINT, Picked, RouteRow, address_url,
    answered, body_shown, call_curl, call_target, call_url, calls_summary, conflict_sentence, content_type,
    example_name, example_request, example_requests, example_status, failure_text, header_pairs, journal_url,
    moved_note, parse_port, received_stamp, route_fact, route_rows, routes_summary, shown_calls, state_tag,
    with_millis, without_examples_line,
};
use crate::model::response::{format_duration, status_tone};
use crate::model::stream::row_window;
use crate::response_pane::pairs;
use crate::session::{Ask, SessionStore, open_node};
use crate::shell::AppearanceStore;
use crate::variables_pane::use_escape;
use crate::workspace::WorkspaceStore;

const OVERSCAN: usize = 12;
const FALLBACK_VIEWPORT_PX: f64 = 1200.0;
const SCROLL_SETTLE_MS: u32 = 150;
const CALLS_LIST: &str = "#mock-calls";
const COPY_FEEDBACK_MS: u32 = 1500;
const SAVE_EXAMPLE_TITLE: &str = "Save as example";
const NO_HTTP_REQUESTS: &str = "The workspace has no HTTP request to keep an example. Create one first.";
const FILTER_PLACEHOLDER: &str = "Filter by path";
const FILTER_FIELD: &str = "h-control-lg w-full min-w-0 max-w-72 flex-1 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink placeholder:text-ink-faint outline-none focus:border-accent";
const SETTING_FIELD: &str = "h-control-lg min-w-0 rounded-sm border border-line-strong bg-control px-2 font-mono text-2xs text-ink placeholder:text-ink-faint outline-none focus:border-accent aria-invalid:border-danger";
const SETTING_LABEL: &str = "flex items-center gap-2 text-xs text-ink-dim";
const SEGMENTS: &str = "flex h-control-lg shrink-0 items-stretch rounded-sm border border-line-strong bg-control p-px";
const SEGMENT: &str = "flex items-center gap-1 rounded-sm px-2 text-xs text-ink-dim hover:text-ink aria-pressed:bg-selected aria-pressed:text-ink";
const ROW: &str = "absolute inset-x-0 flex snap-start flex-col justify-center gap-0.5 px-gutter text-left hover:bg-hover aria-selected:bg-selected";
const METHOD_WIDTH: &str = "width: 7ch";
const METHOD_COLUMN: &str = "shrink-0 text-right font-mono text-2xs uppercase";
const FAINT_LINE: &str = "px-gutter py-1.5 text-2xs text-ink-faint";
const CAPTION: &str = "flex shrink-0 items-center gap-1.5 px-gutter pt-2 pb-1 text-2xs text-ink-faint";
const CELL: &str = "h-row px-2 text-left align-middle";
const HEAD_CELL: &str = "h-row px-2 text-left align-middle text-2xs font-normal text-ink-faint";
const START_LABEL: &str = "Start mock server";
const STOP_LABEL: &str = "Stop mock server";
const NO_CALLS_YET: &str = "No calls yet. Send one to";
const NO_CALLS_STOPPED: &str = "Start the mock server to receive calls.";
const NO_CALL_MATCHES: &str = "No call matches the filter.";
const NOT_SELECTED_HINT: &str = "Select a call to see what it sent and what it got back.";
const LOADING_HINT: &str = "Reading the call…";
const NO_EXAMPLES: &str = "No saved examples in this workspace. Every call is captured and gets the unmatched answer.";
const NO_ROUTE_MATCHES: &str = "No route matches the filter.";
const HISTORY_OFF: &str = "Calls are not kept after the mock stops. History is off in Settings.";
const HOST_STOPPED: &str = "The workspace's engine stopped, and the mock server with it.";
const NO_HEADERS: &str = "No headers.";
const NO_BODY: &str = "No body.";
const NOT_ANSWERED: &str = "The listener kept no answer for this call.";

/// The mock server as the page knows it: the host's state and the calls it pushed.
#[derive(Clone, Copy)]
pub struct MockStore {
    pub state: Signal<MockState>,
    /// The listener start the held calls belong to; a new start begins a new list.
    pub session: Signal<Option<String>>,
    pub calls: Signal<CallRing>,
    pub settings: Signal<MockSettings>,
    /// Whether `settings` were stored: a stored port moves when it is busy, a typed one fails.
    pub remembered: Signal<bool>,
    /// The engine host stopped under a listening mock (decision 16): its message, until a start.
    pub host_failure: Signal<Option<String>>,
    pub busy: Signal<bool>,
    /// Bumped when the routes may have changed: a start, a reload, a stop.
    pub routes_changed: Signal<u64>,
    pub history_on: Signal<bool>,
}

impl MockStore {
    pub fn new() -> Self {
        Self {
            state: Signal::new(MockState::Stopped),
            session: Signal::new(None),
            calls: Signal::new(CallRing::default()),
            settings: Signal::new(MockSettings::default()),
            remembered: Signal::new(false),
            host_failure: Signal::new(None),
            busy: Signal::new(false),
            routes_changed: Signal::new(0),
            history_on: Signal::new(true),
        }
    }

    pub fn receive(self, push: EnginePush) {
        match push {
            EnginePush::MockState { state } => self.take_state(state),
            EnginePush::MockCalls { session, calls } => {
                self.follow_session(&session);
                let mut ring = self.calls;
                ring.write().merge(calls);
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

    fn take_state(self, state: MockState) {
        if let MockState::Listening { session, address, .. } = &state {
            self.follow_session(session);
            let mut failure = self.host_failure;
            failure.set(None);
            // The port it took is the one asked for next time.
            if let Some(port) = address.rsplit(':').next().and_then(|port| port.parse().ok()) {
                let mut settings = self.settings;
                settings.write().port = Some(port);
            }
        }
        let (mut current, mut changed) = (self.state, self.routes_changed);
        if *current.peek() != state {
            current.set(state);
        }
        changed += 1;
    }

    fn reset(self) {
        let (mut state, mut session, mut calls, mut failure) =
            (self.state, self.session, self.calls, self.host_failure);
        state.set(MockState::Stopped);
        session.set(None);
        calls.write().clear();
        failure.set(None);
    }

    pub fn start(self, settings: MockSettings, remembered: bool) {
        let mut busy = self.busy;
        if *busy.peek() {
            return;
        }
        busy.set(true);
        spawn(async move {
            let answer = bridge::engine::<MockState>(EngineCall::MockStart { settings, remembered }).await;
            busy.set(false);
            self.take_state(answer.unwrap_or_else(failed));
        });
    }

    pub fn stop(self) {
        let mut busy = self.busy;
        if *busy.peek() {
            return;
        }
        busy.set(true);
        spawn(async move {
            let answer = bridge::engine::<MockState>(EngineCall::MockStop).await;
            busy.set(false);
            self.take_state(answer.unwrap_or_else(failed));
        });
    }

    pub fn clear(self, session: SessionStore) {
        spawn(async move {
            match bridge::engine::<Option<()>>(EngineCall::MockClear).await {
                Ok(_) => {
                    let mut calls = self.calls;
                    calls.write().clear();
                }
                Err(error) => session.fail(error),
            }
        });
    }
}

fn failed(error: EngineError) -> MockState {
    MockState::Failed {
        message: error.message,
        details: error.details,
        busy_port: None,
    }
}

/// Reads the attached workspace's mock state and settings whenever another workspace shows, and
/// marks a listening mock stopped when its engine host goes.
pub fn use_mock(mock: MockStore, workspace: WorkspaceStore, session: SessionStore) {
    use_effect(move || {
        let root = (workspace.root)();
        mock.reset();
        if root.is_none() {
            return;
        }
        spawn(async move {
            match bridge::engine::<MockStatus>(EngineCall::MockStatus).await {
                Ok(status) => {
                    if let MockState::Listening { session, .. } = &status.state {
                        let mut held = mock.session;
                        held.set(Some(session.clone()));
                    }
                    let mut calls = mock.calls;
                    calls.write().replace(status.calls);
                    mock.take_state(status.state);
                }
                Err(error) => web_sys::console::info_1(&format!("no mock state: {}", error.message).into()),
            }
            if let Ok((settings, remembered)) = bridge::mock_settings().await {
                let (mut stored, mut known) = (mock.settings, mock.remembered);
                stored.set(settings);
                known.set(remembered);
            }
            if let Ok(status) = bridge::history_status().await {
                let mut on = mock.history_on;
                on.set(status.settings.enabled);
            }
        });
    });
    use_effect(move || {
        let Some(failure) = session.host_failure.read().clone() else {
            return;
        };
        if matches!(*mock.state.peek(), MockState::Listening { .. }) {
            let (mut state, mut message) = (mock.state, mock.host_failure);
            state.set(MockState::Stopped);
            message.set(Some(failure.message));
        }
    });
}

/// The settings a start sends: the fields as typed, the environment the window sends with.
fn start_settings(mock: MockStore, session: SessionStore, port: Option<u16>, host: &str) -> (MockSettings, bool) {
    let stored = mock.settings.peek().clone();
    let remembered = *mock.remembered.peek() && port.is_some() && port == stored.port;
    let settings = MockSettings {
        port,
        host: host.trim().to_owned(),
        environment: session.environment.peek().clone().flatten(),
        ..stored
    };
    (settings, remembered)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Calls,
    Routes,
}

#[component]
pub fn MockPane(focus: Option<u64>, on_dismiss: EventHandler<()>) -> Element {
    use_escape(on_dismiss);
    let mock = use_context::<MockStore>();
    let session = use_context::<SessionStore>();
    let mut view = use_signal(|| View::Calls);
    let mut text = use_signal(String::new);
    let mut filter = use_signal(CallFilter::default);
    let mut selected = use_signal(|| focus);
    let mut port_text = use_signal(String::new);
    let mut host_text = use_signal(String::new);
    let mut port_error = use_signal(|| None::<String>);
    // The count at the filter row's end, written by the view that knows it.
    let count = use_signal(String::new);

    // The fields show what was used last, and follow the store until the user types.
    use_effect(move || {
        let settings = mock.settings.read().clone();
        port_text.set(settings.port.map(|port| port.to_string()).unwrap_or_default());
        host_text.set(settings.host);
    });
    use_effect(use_reactive!(|focus| {
        if let Some(id) = focus {
            text.set(String::new());
            filter.set(CallFilter::All);
            view.set(View::Calls);
            selected.set(Some(id));
        }
    }));

    let state = mock.state.read().clone();
    let listening = matches!(state, MockState::Listening { .. });
    let address = state.address().map(str::to_owned);
    let (tag, tone) = state_tag(&state);
    let busy = (mock.busy)();
    let has_calls = !mock.calls.read().is_empty();

    let start = move |port: Option<u16>| {
        let host = host_text.peek().clone();
        let (settings, remembered) = start_settings(mock, session, port, &host);
        mock.start(settings, remembered);
    };
    let mut start_typed = move |_: ()| match parse_port(&port_text.peek()) {
        Ok(port) => {
            port_error.set(None);
            start(port);
        }
        Err(message) => port_error.set(Some(message)),
    };
    let address_read: CopyRead = {
        let address = address.clone();
        Callback::new(move |()| {
            let url = address.as_deref().map(address_url);
            async move { url }.boxed_local()
        })
    };

    rsx! {
        div { id: "mock-pane", class: "flex min-h-0 flex-1 flex-col", "data-state": "{tag}",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "Mock server" }
                span { id: "mock-state", {tone_tag(tag, tone)} }
                if let Some(address) = address.as_deref() {
                    span { id: "mock-address", class: "truncate font-mono text-2xs text-ink-dim select-text", "{address_url(address)}" }
                    CopyButton { label: "Copy address", read: address_read }
                }
                div { class: "flex-1" }
                if listening {
                    IconButton {
                        id: "mock-stop",
                        tone: IconTone::Danger,
                        label: STOP_LABEL,
                        disabled: busy,
                        onclick: move |_| mock.stop(),
                        {glyph(icons::STOP, ICON_SIZE, "")}
                    }
                } else {
                    IconButton {
                        id: "mock-start",
                        tone: IconTone::Ok,
                        label: START_LABEL,
                        disabled: busy,
                        onclick: move |_| start_typed(()),
                        {glyph(icons::PLAY, ICON_SIZE, "")}
                    }
                }
                IconButton {
                    id: "mock-clear",
                    label: "Clear calls",
                    disabled: !has_calls,
                    onclick: move |_| mock.clear(session),
                    {glyph(icons::CLEAR, ICON_SIZE, "")}
                }
                IconButton {
                    id: "mock-close",
                    label: "Close mock server",
                    onclick: move |_| on_dismiss.call(()),
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            if let Some(message) = (mock.host_failure)() {
                div { id: "mock-host-failure", class: "flex shrink-0 flex-col",
                    Banner { tone: BannerTone::Danger, message: HOST_STOPPED.to_owned(), detail: Some(message),
                        Button { variant: Variant::Neutral, disabled: busy, onclick: move |_| start_typed(()), "Start again" }
                    }
                }
            } else if let Some(message) = failure_text(&state) {
                div { id: "mock-failure", class: "flex shrink-0 flex-col",
                    Banner {
                        tone: BannerTone::Danger,
                        message,
                        details: match &state {
                            MockState::Failed { details, busy_port: None, .. } => details.clone(),
                            _ => Vec::new(),
                        },
                        if matches!(state, MockState::Failed { busy_port: Some(_), .. }) {
                            Button {
                                id: "mock-pick-port",
                                variant: Variant::Neutral,
                                disabled: busy,
                                onclick: move |_| {
                                    port_text.set(String::new());
                                    start(None);
                                },
                                "Pick a free port"
                            }
                        }
                    }
                }
            }
            if let Some(note) = moved_note(&state) {
                p { id: "mock-moved", class: "{FAINT_LINE} shrink-0 border-b border-line", "{note}" }
            }
            if listening && !(mock.history_on)() {
                p { id: "mock-history-off", class: "{FAINT_LINE} shrink-0 border-b border-line", "{HISTORY_OFF}" }
            }
            if !listening {
                div { class: "flex h-bar shrink-0 items-center gap-4 border-b border-line px-gutter",
                    label { class: SETTING_LABEL,
                        "Port"
                        input {
                            id: "mock-port",
                            class: "{SETTING_FIELD} w-24",
                            r#type: "text",
                            inputmode: "numeric",
                            placeholder: "auto",
                            spellcheck: false,
                            "aria-invalid": port_error().is_some().then_some("true"),
                            title: PORT_HINT,
                            value: "{port_text}",
                            oninput: move |event| {
                                port_error.set(None);
                                port_text.set(event.value());
                            },
                            onkeydown: move |event| {
                                if event.key() == Key::Enter {
                                    start_typed(());
                                }
                            },
                        }
                    }
                    label { class: SETTING_LABEL,
                        "Address"
                        input {
                            id: "mock-host",
                            class: "{SETTING_FIELD} w-36",
                            r#type: "text",
                            spellcheck: false,
                            value: "{host_text}",
                            oninput: move |event| host_text.set(event.value()),
                        }
                    }
                    if let Some(message) = port_error() {
                        span { id: "mock-port-error", class: "truncate text-2xs text-danger", "{message}" }
                    }
                }
            }
            div { class: "flex h-bar shrink-0 items-center gap-2 border-b border-line px-gutter",
                div { class: SEGMENTS, role: "group", "aria-label": "View",
                    for (each , label) in [(View::Calls, "Calls"), (View::Routes, "Routes")] {
                        button {
                            key: "{label}",
                            r#type: "button",
                            id: "mock-view-{label.to_lowercase()}",
                            class: SEGMENT,
                            "aria-pressed": "{view() == each}",
                            onclick: move |_| view.set(each),
                            "{label}"
                        }
                    }
                }
                input {
                    id: "mock-filter",
                    class: FILTER_FIELD,
                    r#type: "text",
                    placeholder: FILTER_PLACEHOLDER,
                    "aria-label": FILTER_PLACEHOLDER,
                    spellcheck: false,
                    value: "{text}",
                    oninput: move |event| text.set(event.value()),
                }
                if view() == View::Calls {
                    div { class: SEGMENTS, role: "group", "aria-label": "Answer",
                        for (each , label) in [(CallFilter::All, "All"), (CallFilter::Matched, "Matched"), (CallFilter::NoRoute, "No route")] {
                            button {
                                key: "{label}",
                                r#type: "button",
                                class: SEGMENT,
                                "aria-pressed": "{filter() == each}",
                                onclick: move |_| filter.set(each),
                                "{label}"
                            }
                        }
                    }
                }
                div { class: "flex-1" }
                span { id: "mock-count", class: "shrink-0 text-2xs text-ink-faint tabular-nums", "{count}" }
            }
            match view() {
                View::Calls => rsx! {
                    CallsView { text: text(), filter: filter(), selected, address: address.clone(), count, on_dismiss, calls: mock.calls }
                },
                View::Routes => rsx! {
                    RoutesView { text: text(), address: address.clone(), count }
                },
            }
        }
    }
}

/// The calls a listener received, newest first, and the selected one read whole. `mock` names the
/// code mock they came from; without it they are the example mock's.
#[component]
pub fn CallsView(
    text: String,
    filter: CallFilter,
    selected: Signal<Option<u64>>,
    address: Option<String>,
    count: Signal<String>,
    on_dismiss: EventHandler<()>,
    calls: Signal<CallRing>,
    #[props(default)] mock: Option<String>,
) -> Element {
    let appearance = use_context::<AppearanceStore>();
    let mut scroll_top = use_signal(|| 0.0_f64);
    let mut viewport = use_signal(|| FALLBACK_VIEWPORT_PX);
    let mut scrolls = use_signal(|| 0_u32);
    let filtered = !text.trim().is_empty() || filter != CallFilter::All;
    let shown = use_memo(use_reactive!(|text, filter| shown_calls(&calls.read(), &text, filter)));

    // The selection stays on its call; when it went, the newest shown takes its place.
    use_effect(move || {
        let shown = shown.read();
        let current = *selected.peek();
        if current.is_none_or(|id| !shown.iter().any(|call| call.id == id)) {
            selected.set(shown.first().map(|call| call.id));
        }
    });
    let mut count = count;
    let counted = calls_summary(shown.read().len());
    use_effect(use_reactive!(|counted| {
        if *count.peek() != counted {
            count.set(counted);
        }
    }));

    let tokens = appearance.preferences.read().density.tokens();
    let row_height = search_row_height(&tokens);
    let heights = vec![row_height; shown.read().len()];
    let window = row_window(&heights, scroll_top(), viewport(), OVERSCAN);
    let chosen = selected().and_then(|id| shown.read().iter().find(|call| call.id == id).cloned());
    let empty = shown.read().is_empty();

    rsx! {
        div { class: "flex min-h-0 flex-1",
            div { class: "flex w-72 shrink-0 flex-col border-r border-line",
                if empty {
                    if filtered {
                        {notice(NO_CALL_MATCHES)}
                    } else if let Some(address) = address.as_deref() {
                        div { id: "mock-no-calls", class: "flex flex-1 items-center justify-center p-gutter text-center text-xs text-ink-faint",
                            p {
                                "{NO_CALLS_YET} "
                                span { class: "font-mono text-ink-dim select-text", "{address_url(address)}" }
                                "."
                            }
                        }
                    } else {
                        {notice(NO_CALLS_STOPPED)}
                    }
                } else {
                    div {
                        id: "mock-calls",
                        // Rows snap to the top edge, so the first one shown is never cut in half.
                        class: "min-h-0 flex-1 snap-y snap-mandatory overflow-auto",
                        role: "listbox",
                        "aria-label": "Calls",
                        onscroll: move |event| {
                            scroll_top.set(event.data().scroll_top());
                            let mine = *scrolls.peek() + 1;
                            scrolls.set(mine);
                            spawn(async move {
                                crate::dom::sleep(SCROLL_SETTLE_MS).await;
                                if *scrolls.peek() == mine {
                                    crate::dom::align_to_rows(CALLS_LIST, row_height);
                                }
                            });
                        },
                        onresize: move |event| {
                            if let Ok(size) = event.data().get_content_box_size() {
                                viewport.set(size.height);
                            }
                        },
                        div { class: "relative w-full", style: "height: {window.total}px",
                            for index in window.first..window.last {
                                {
                                    let call = shown.read()[index].clone();
                                    let id = call.id;
                                    rsx! {
                                        CallRow {
                                            key: "{id}",
                                            call,
                                            top: window.tops[index],
                                            height: row_height,
                                            selected: selected() == Some(id),
                                            onclick: move |_| selected.set(Some(id)),
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "flex min-w-0 flex-1 flex-col",
                match chosen {
                    None => notice(if empty { "" } else { NOT_SELECTED_HINT }),
                    Some(call) => rsx! {
                        for id in std::iter::once(call.id) {
                            CallDetail { key: "{id}", summary: call.clone(), on_dismiss, mock: mock.clone() }
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn CallRow(call: CapturedCall, top: f64, height: f64, selected: bool, onclick: EventHandler<MouseEvent>) -> Element {
    let method = call.method.to_uppercase();
    let time = with_millis(&clock(call.at), call.at);
    let (answer, danger) = answered(&call);
    let target = call_target(&call);
    rsx! {
        button {
            r#type: "button",
            role: "option",
            class: ROW,
            style: "top: {top}px; height: {height}px",
            "aria-selected": "{selected}",
            "data-call": "{call.id}",
            onclick: move |event| onclick.call(event),
            span { class: "flex min-w-0 items-center gap-1.5",
                span { class: "{METHOD_COLUMN} {method_class(Some(&method))}", style: METHOD_WIDTH, "{method}" }
                span { class: "min-w-0 flex-1 truncate font-mono text-xs text-ink", "data-path": "", "{target}" }
                {status(call.status)}
            }
            span { class: "flex min-w-0 items-center gap-1.5 text-2xs text-ink-faint",
                span { class: "shrink-0 text-right", style: METHOD_WIDTH }
                span { class: "shrink-0 font-mono", "{time}" }
                span { class: if danger { "truncate text-danger" } else { "truncate" }, "data-answer": "", "{answer}" }
            }
        }
    }
}

fn status(code: u16) -> Element {
    let status = protocol::Status::Code(code);
    tone_tag(&code.to_string(), status_tone(&status))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Request,
    Response,
    Log,
}

/// What `Save as example` sends for the status the form holds.
pub type ExampleFrom = Rc<dyn Fn(Option<u16>) -> ExampleSource>;

/// Asks which request keeps the example and under what name, then saves it from `from`. The saved
/// example lands in `saved`; the engine's refusal, a taken name say, stays in the dialog.
pub fn ask_example(
    session: SessionStore,
    requests: Vec<(String, String)>,
    request: String,
    name: String,
    status: Option<u16>,
    from: ExampleFrom,
    mut saved: Signal<Option<SavedExample>>,
) {
    let on_save: crate::session::ExampleSave = Rc::new(move |node_id, name, status| {
        let from = from(status);
        async move {
            let call = EngineCall::SaveExample { node_id, name, from };
            match bridge::engine::<SavedExample>(call).await {
                Ok(example) => {
                    saved.set(Some(example));
                    None
                }
                Err(error) => Some(
                    std::iter::once(error.message)
                        .chain(error.details)
                        .collect::<Vec<_>>()
                        .join("; "),
                ),
            }
        }
        .boxed_local()
    });
    session.ask(Ask::Example {
        title: SAVE_EXAMPLE_TITLE.to_owned(),
        requests,
        request,
        name,
        status,
        on_save,
    });
}

/// The line under a header after `Save as example`: which request keeps it now.
pub fn saved_line(saved: &SavedExample) -> String {
    format!("Saved \u{201c}{}\u{201d} to {}.", saved.name, saved.request)
}

/// One call, read whole from the host when selected; remounted per call.
#[component]
fn CallDetail(summary: CapturedCall, on_dismiss: EventHandler<()>, #[props(default)] mock: Option<String>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut call = use_signal(|| None::<Result<CapturedCall, String>>);
    let mut side = use_signal(|| Side::Request);
    let mut opening = use_signal(|| false);
    let mut copied = use_signal(|| 0_u32);
    let saved = use_signal(|| None::<SavedExample>);
    let id = summary.id;
    let code = mock.is_some();
    let read_mock = mock.clone();
    use_hook(move || {
        let mock = read_mock.clone();
        spawn(async move {
            let read = match mock {
                Some(mock) => EngineCall::CodeMockCall { mock, call_id: id },
                None => EngineCall::MockCall { call_id: id },
            };
            let answer = bridge::engine::<CapturedCall>(read)
                .await
                .map_err(|error| error.message);
            call.set(Some(answer));
        });
    });
    let whole = match call() {
        Some(Ok(whole)) => Some(whole),
        _ => None,
    };
    let shown = whole.clone().unwrap_or_else(|| summary.clone());
    let method = shown.method.to_uppercase();
    let target = call_target(&shown);
    let url = call_url(&shown);
    let url_read: CopyRead = Callback::new(move |()| {
        let url = url.clone();
        async move { Some(url) }.boxed_local()
    });
    let curl = whole.as_ref().map(call_curl);
    let received = received_stamp(dom::local_day(shown.at as f64), &clock(shown.at), shown.at);
    let took = format_duration(shown.duration_ms as f64);
    let (route_label, route) = match script_answer(&shown) {
        Some(told) => ("Scenario", scenario_fact(told)),
        None => ("Route", route_fact(&shown)),
    };

    let copy_curl = move |_| {
        let Some(text) = curl.clone() else { return };
        spawn(async move {
            if dom::copy_text(&text).await {
                copied += 1;
                let mine = copied();
                dom::sleep(COPY_FEEDBACK_MS).await;
                if copied() == mine {
                    copied.set(0);
                }
            }
        });
    };
    let open = move |_| {
        let opened_from = mock.clone();
        if *opening.peek() {
            return;
        }
        opening.set(true);
        spawn(async move {
            let opened = bridge::mock_open_call(id, opened_from.clone()).await;
            opening.set(false);
            match opened {
                Ok(node_id) => {
                    if let Ok(list) = bridge::scratch_list().await {
                        crate::agent_window::take_drafts(workspace, list);
                    }
                    open_node(workspace, &node_id);
                    workspace.reveal_node(&node_id);
                    on_dismiss.call(());
                }
                Err(error) => session.fail(error),
            }
        });
    };
    let save_from = shown.clone();
    let save = move |_| {
        let nodes = workspace.base.peek().clone();
        let requests = example_requests(&nodes);
        let Some(request) = example_request(&save_from, &requests, &nodes) else {
            session.fail(crate::session::Failure {
                message: NO_HTTP_REQUESTS.to_owned(),
                details: Vec::new(),
                source: None,
                request: None,
            });
            return;
        };
        let from: ExampleFrom = Rc::new(move |status| ExampleSource::MockCall { call_id: id, status });
        ask_example(
            session,
            requests,
            request,
            example_name(&save_from),
            Some(example_status(&save_from)),
            from,
            saved,
        );
    };

    rsx! {
        div { id: "mock-call", class: "flex min-h-0 flex-1 flex-col", "data-call": "{id}",
            div { class: "flex h-bar shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "shrink-0 font-mono text-2xs {method_class(Some(&method))}", "{method}" }
                span { id: "mock-call-target", class: "min-w-0 truncate font-mono text-xs text-ink select-text", title: "{target}", "{target}" }
                CopyButton { label: "Copy URL", read: url_read }
                div { class: "flex-1" }
                Button {
                    id: "mock-copy-curl",
                    variant: Variant::Quiet,
                    disabled: whole.is_none(),
                    onclick: copy_curl,
                    if copied() > 0 { "Copied" } else { "Copy as curl" }
                }
                if !code {
                    Button {
                        id: "mock-save-example",
                        variant: Variant::Quiet,
                        disabled: whole.is_none(),
                        onclick: save,
                        "Save as example"
                    }
                }
                Button {
                    id: "mock-open-request",
                    variant: Variant::Primary,
                    disabled: whole.is_none() || opening(),
                    onclick: open,
                    "Open as request"
                }
            }
            div {
                id: "mock-facts",
                class: "flex shrink-0 flex-wrap items-center gap-x-4 gap-y-1 px-gutter py-1.5 text-2xs text-ink-faint",
                span { "Received " span { class: "text-ink-dim", "{received}" } }
                span { "From " span { class: "font-mono text-ink-dim", "{shown.remote}" } }
                span { "Answered " span { class: "text-ink-dim", "{shown.status} in {took}" } }
                span { "{route_label} " span { id: "mock-call-route", class: "text-ink-dim", "{route}" } }
                if let Some(saved) = saved() {
                    span { id: "mock-saved", class: "text-ink-dim", "data-file": "{saved.file}", "{saved_line(&saved)}" }
                }
            }
            match call() {
                Some(Err(message)) => rsx! {
                    div { class: "flex shrink-0 flex-col",
                        Banner { tone: BannerTone::Danger, message }
                    }
                },
                None => notice(LOADING_HINT),
                Some(Ok(whole)) => rsx! {
                    div { class: "flex shrink-0 items-center border-y border-line px-gutter", role: "tablist",
                        for (each , label) in sides(&whole) {
                            TabTrigger {
                                key: "{label}",
                                label,
                                id: format!("mock-side-{}", label.to_lowercase()),
                                active: side() == each,
                                group: "mock-side",
                                onclick: move |_| side.set(each),
                            }
                        }
                    }
                    div { id: "mock-exchange", class: "flex min-h-0 flex-1 flex-col", role: "tabpanel",
                        match side() {
                            Side::Request => rsx! {
                                Exchange {
                                    headers: header_pairs(&whole.headers),
                                    content_type: content_type(&whole.headers).map(str::to_owned),
                                    body: body_shown(&whole.body, whole.body_encoding, whole.body_size),
                                    size: whole.body_size,
                                    clipped: whole.clipped,
                                }
                            },
                            Side::Response => match whole.response.as_ref() {
                                Some(response) => rsx! {
                                    Exchange {
                                        headers: header_pairs(&response.headers),
                                        content_type: content_type(&response.headers).map(str::to_owned),
                                        body: body_shown(&response.body, response.body_encoding, response.body_size),
                                        size: response.body_size,
                                        clipped: response.clipped,
                                    }
                                },
                                None => notice(NOT_ANSWERED),
                            },
                            Side::Log => match script_answer(&whole) {
                                Some(told) => rsx! {
                                    CallNotes { told: told.clone() }
                                },
                                None => notice(NOT_ANSWERED),
                            },
                        }
                    }
                },
            }
        }
    }
}

/// The sides a call shows: a code mock's call also has what its handler wrote.
fn sides(call: &CapturedCall) -> Vec<(Side, &'static str)> {
    let mut sides = vec![(Side::Request, "Request"), (Side::Response, "Response")];
    if script_answer(call).is_some() {
        sides.push((Side::Log, "Log"));
    }
    sides
}

/// One side of a call: its headers, then its body.
#[component]
fn Exchange(
    headers: protocol::HeaderPairs,
    content_type: Option<String>,
    body: BodyShown,
    size: u64,
    clipped: bool,
) -> Element {
    let appearance = use_context::<AppearanceStore>();
    let variant = use_memo(move || (appearance.preferences)().theme().variant);
    let count = headers.len();
    rsx! {
        div { class: "flex max-h-[45%] min-h-0 shrink-0 flex-col border-b border-line",
            div { class: CAPTION, "Headers" span { class: "tabular-nums", "{count}" } }
            {pairs(&headers, NO_HEADERS)}
        }
        div { class: "flex min-h-0 flex-1 flex-col",
            div { class: CAPTION,
                "Body"
                if size > 0 {
                    span { class: "tabular-nums", "{format_bytes(size)}" }
                }
                if clipped {
                    span { "data-clipped": "", ", the start is shown" }
                }
            }
            match body {
                BodyShown::Empty => rsx! {
                    p { class: FAINT_LINE, "{NO_BODY}" }
                },
                BodyShown::Binary(size) => rsx! {
                    p { class: FAINT_LINE, "Not text, {format_bytes(size)}." }
                },
                BodyShown::Text(text) => {
                    let language = language_for(content_type.as_deref(), &text);
                    rsx! {
                        CodeEditor {
                            doc: text,
                            variant,
                            language,
                            read_only: true,
                            on_event: |_| {},
                            class: "flex flex-col",
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RoutesView(text: String, address: Option<String>, count: Signal<String>) -> Element {
    let mock = use_context::<MockStore>();
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut table = use_signal(|| None::<Result<MockRouteTable, String>>);
    let mut asked = use_signal(|| 0_u32);

    use_effect(move || {
        let _changed = (mock.routes_changed)();
        let _root = (workspace.root)();
        let environment = session.environment.read().clone().flatten();
        let mine = *asked.peek() + 1;
        asked.set(mine);
        spawn(async move {
            let answer = bridge::engine::<MockRouteTable>(EngineCall::MockRoutes { environment })
                .await
                .map_err(|error| error.message);
            if *asked.peek() == mine {
                table.set(Some(answer));
            }
        });
    });

    let rows = table
        .read()
        .as_ref()
        .and_then(|table| table.as_ref().ok())
        .map(|table| route_rows(table, &text))
        .unwrap_or_default();
    let mut count = count;
    let counted = table
        .read()
        .as_ref()
        .and_then(|table| table.as_ref().ok())
        .map(routes_summary)
        .unwrap_or_default();
    use_effect(use_reactive!(|counted| {
        if *count.peek() != counted {
            count.set(counted);
        }
    }));

    rsx! {
        div { id: "mock-routes", class: "flex min-h-0 flex-1 flex-col overflow-auto",
            match table() {
                None => rsx! {},
                Some(Err(message)) => rsx! {
                    div { class: "flex shrink-0 flex-col",
                        Banner { tone: BannerTone::Danger, message }
                    }
                },
                Some(Ok(table)) if table.routes.is_empty() => rsx! {
                    div { id: "mock-no-examples", class: "flex flex-1 items-center justify-center p-gutter text-center text-xs text-ink-faint",
                        "{NO_EXAMPLES}"
                    }
                },
                Some(Ok(table)) => rsx! {
                    for conflict in table.conflicts.iter() {
                        div { class: "flex shrink-0 flex-col", "data-conflict": "{conflict.method} {conflict.path}",
                            Banner { tone: BannerTone::Warn, message: conflict_sentence(conflict) }
                        }
                    }
                    for warning in table.warnings.iter() {
                        p { class: "{FAINT_LINE} shrink-0 border-b border-line", "data-skipped": "",
                            span { class: "font-mono", "{warning.file}" }
                            ": {warning.message}"
                        }
                    }
                    if rows.is_empty() {
                        {notice(NO_ROUTE_MATCHES)}
                    } else {
                        table { class: "w-full shrink-0 border-collapse text-xs",
                            thead {
                                tr { class: "border-b border-line",
                                    th { class: HEAD_CELL, style: METHOD_WIDTH, "Method" }
                                    th { class: HEAD_CELL, "Path" }
                                    th { class: HEAD_CELL, "Request" }
                                    th { class: HEAD_CELL, "Example" }
                                    th { class: HEAD_CELL, "Status" }
                                    th { class: HEAD_CELL, "Picked" }
                                }
                            }
                            tbody {
                                for row in rows {
                                    RouteLine { key: "{row.key}", row }
                                }
                            }
                        }
                    }
                    if let Some(line) = without_examples_line(table.without_examples) {
                        p { id: "mock-without-examples", class: "{FAINT_LINE} pt-2", "{line}" }
                    }
                    if let Some(address) = address.as_deref() {
                        p { id: "mock-journal", class: FAINT_LINE,
                            "Tests read calls from "
                            span { class: "font-mono text-ink-dim select-text", "{journal_url(address)}" }
                            "."
                        }
                    }
                },
            }
        }
    }
}

#[component]
fn RouteLine(row: RouteRow) -> Element {
    let picked = match row.picked {
        Picked::Conflict => "text-warn",
        Picked::Default | Picked::ByName => "text-ink-dim",
    };
    let first = row.method.is_some();
    rsx! {
        tr { class: "border-b border-line hover:bg-hover", "data-route": "{row.key}",
            td { class: "{CELL} {METHOD_COLUMN} {method_class(row.method.as_deref())}",
                {row.method.clone().unwrap_or_default()}
            }
            td { class: if first { "{CELL} font-mono text-2xs text-ink" } else { "{CELL} font-mono text-2xs text-ink-faint" },
                "{row.path}"
            }
            td { class: "{CELL} text-ink", {row.request.clone().unwrap_or_default()} }
            td { class: if first { "{CELL} text-ink" } else { "{CELL} text-ink-dim" }, "{row.example}" }
            td { class: CELL, {status(row.status)} }
            td { class: "{CELL} {picked}", "data-picked": "{row.picked.label()}", "{row.picked.label()}" }
        }
    }
}

/// The sidebar row's status dot for the mock's state, and the words its tooltip says.
pub fn sidebar_state(state: &MockState, host_failed: bool) -> (&'static str, String) {
    match state {
        MockState::Listening { address, .. } => (DOT_LISTENING, format!("Listening on {}", address_url(address))),
        MockState::Failed { .. } => (DOT_FAILED, "Failed to start".to_owned()),
        MockState::Stopped if host_failed => (DOT_FAILED, "Stopped with the engine".to_owned()),
        MockState::Stopped => (DOT_STOPPED, "Stopped".to_owned()),
    }
}

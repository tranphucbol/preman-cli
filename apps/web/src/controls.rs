//! `ui/Controls.tsx`, `ui/Tabs.tsx` and `ui/Skeleton.tsx`: the buttons, fields and selects every
//! pane is built from, class string for class string. `docs/design-system.md` says which to use.
//!
//! One deliberate deviation: a tooltip is the native `title`. The select is `select.rs`.

use dioxus::prelude::*;
use protocol::Status;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::dom;
use crate::icons::{self, glyph};
use crate::model::response::{status_text, status_tone, tone_tag_class};
use crate::model::suggest::Offer;
use crate::motion;
pub use crate::select::{Choice, Select};
use crate::suggest::use_input_suggest;
use crate::token_box::{ClickedToken, TokenOverlay, clicked_token, follow, pills_changed};

const BASE_CONTROL: &str = "inline-flex select-none items-center justify-center gap-1.5 rounded-sm text-xs whitespace-nowrap transition-[color,background-color,border-color,transform] duration-(--duration-press) ease-out active:scale-[0.97] disabled:text-ink-faint disabled:active:scale-100";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Primary,
    Neutral,
    Quiet,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Content,
    Chrome,
}

impl Variant {
    fn class(self) -> &'static str {
        match self {
            Self::Primary => "bg-accent px-3 font-medium text-canvas hover:bg-accent/85 disabled:bg-control",
            Self::Neutral => "border border-line-strong bg-control px-3 text-ink hover:bg-hover",
            Self::Quiet => "px-2 text-ink-dim hover:bg-hover hover:text-ink",
            Self::Danger => "border border-danger/40 px-3 text-danger hover:bg-danger/15",
        }
    }

    /// A quiet button sits in chrome; the others are content.
    fn tier(self) -> Tier {
        if self == Self::Quiet {
            Tier::Chrome
        } else {
            Tier::Content
        }
    }
}

impl Tier {
    pub(crate) fn class(self) -> &'static str {
        match self {
            Self::Content => "h-control-lg",
            Self::Chrome => "h-control",
        }
    }
}

pub fn button_class(variant: Variant, tier: Option<Tier>) -> String {
    let tier = tier.unwrap_or_else(|| variant.tier());
    format!("{BASE_CONTROL} {} {}", tier.class(), variant.class())
}

#[component]
pub fn Button(
    variant: Variant,
    #[props(default)] tier: Option<Tier>,
    #[props(default)] disabled: bool,
    #[props(default)] id: Option<String>,
    #[props(default)] class: String,
    onclick: EventHandler<MouseEvent>,
    children: Element,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            id,
            class: "{button_class(variant, tier)} {class}",
            disabled,
            onclick: move |event| onclick.call(event),
            {children}
        }
    }
}

const ICON_BUTTON: &str = "inline-flex size-control shrink-0 items-center justify-center rounded-sm transition-[color,background-color,transform] duration-(--duration-press) ease-out active:scale-[0.97] disabled:text-ink-faint disabled:hover:bg-transparent disabled:active:scale-100 aria-disabled:text-ink-faint aria-disabled:hover:bg-transparent aria-disabled:active:scale-100";
const ICON_BUTTON_ACTIVE: &str = "bg-selected text-accent hover:bg-hover";
const ICON_BUTTON_IDLE: &str = "text-ink-dim hover:bg-hover hover:text-ink";
// A tone's hover is a wash of the tone itself, as a banner's ground is, so the button keeps its
// colour under the pointer instead of greying back to `hover`.
const ICON_BUTTON_OK: &str = "text-ok hover:bg-ok/15";
const ICON_BUTTON_DANGER: &str = "text-danger hover:bg-danger/15";

/// The colour an [`IconButton`] wears at rest: ink for most, a status hue for a button that starts
/// or stops something, so the action reads before its label does.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum IconTone {
    #[default]
    Neutral,
    Ok,
    Danger,
}

pub fn icon_button_class(active: bool) -> String {
    toned_icon_button_class(active, IconTone::Neutral)
}

fn toned_icon_button_class(active: bool, tone: IconTone) -> String {
    let look = match (active, tone) {
        (true, _) => ICON_BUTTON_ACTIVE,
        (false, IconTone::Neutral) => ICON_BUTTON_IDLE,
        (false, IconTone::Ok) => ICON_BUTTON_OK,
        (false, IconTone::Danger) => ICON_BUTTON_DANGER,
    };
    format!("{ICON_BUTTON} {look}")
}

#[component]
pub fn IconButton(
    label: String,
    #[props(default)] active: Option<bool>,
    #[props(default)] disabled: bool,
    #[props(default)] id: Option<String>,
    #[props(default)] tone: IconTone,
    onclick: EventHandler<MouseEvent>,
    children: Element,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            id,
            class: toned_icon_button_class(active == Some(true), tone),
            "aria-label": "{label}",
            "aria-pressed": active.map(|active| active.to_string()),
            title: "{label}",
            disabled,
            onclick: move |event| onclick.call(event),
            {children}
        }
    }
}

const COPY_FEEDBACK_MS: u32 = 1500;
const COPIED_LABEL: &str = "Copied";

/// What a [`CopyButton`] copies, read only when clicked: a body may have to be fetched first.
pub type CopyRead = Callback<(), futures_util::future::LocalBoxFuture<'static, Option<String>>>;

/// `ui/CopyButton.tsx`: copies what `read` gives, then says so for a moment.
#[component]
pub fn CopyButton(label: String, read: CopyRead, #[props(default)] refusal: Option<String>) -> Element {
    let mut copied = use_signal(|| 0_u32);
    let shown = refusal.clone().unwrap_or_else(|| {
        if copied() > 0 {
            COPIED_LABEL.to_owned()
        } else {
            label.clone()
        }
    });
    let refused = refusal.is_some();
    rsx! {
        button {
            r#type: "button",
            class: icon_button_class(false),
            "aria-label": "{shown}",
            title: "{shown}",
            "aria-disabled": refused.then_some("true"),
            onclick: move |_| async move {
                if refused {
                    return;
                }
                let Some(text) = read.call(()).await else {
                    return;
                };
                if !crate::dom::copy_text(&text).await {
                    return;
                }
                copied += 1;
                let mine = copied();
                crate::dom::sleep(COPY_FEEDBACK_MS).await;
                if copied() == mine {
                    copied.set(0);
                }
            },
            if copied() > 0 {
                {glyph(icons::CHECK, icons::ICON_SIZE, "")}
            } else {
                {glyph(icons::COPY, icons::ICON_SIZE, "")}
            }
        }
    }
}

const FIELD_METRICS: &str = "h-control-lg w-full min-w-0 border text-xs";
const FIELD_PAD: &str = "px-2";
const FIELD_LEAD_PAD: &str = "pl-8 pr-2";
const FIELD_INK: &str = "rounded-sm border-line-strong transition-[color,background-color,border-color] duration-(--duration-press) ease-out placeholder:text-ink-faint disabled:text-ink-faint";
const FIELD_FILL: &str = "rounded-sm bg-control";
const FIELD_LEAD: &str = "absolute inset-y-0 left-0 flex items-center pl-0.5";
pub const FIELD_LEAD_BUTTON: &str = "inline-flex size-6 shrink-0 items-center justify-center rounded-sm transition-[color,background-color] duration-(--duration-press) ease-out hover:bg-hover";
const MONO: &str = "font-mono";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Normal,
    Struck,
    Muted,
}

impl Tone {
    pub fn class(self) -> &'static str {
        match self {
            Self::Normal => "text-ink",
            Self::Struck => "text-ink-faint line-through",
            Self::Muted => "text-ink-faint",
        }
    }
}

/// `Field`, uncontrolled: it opens on `value` and reports on blur only when the text changed.
/// A new `value` from outside remounts it, so what the reader typed and did not commit is
/// replaced the way React's `key` replaces it.
///
/// `on_token` is present only where core interpolates the value: it paints `{{token}}`s as pills
/// behind the text and reports the one clicked. `on_edit` reports every keystroke's text, for a
/// caller that says whether there is something left to commit. `secret` masks what is typed, for
/// a password written as it is.
#[component]
pub fn Field(
    value: String,
    #[props(default)] placeholder: String,
    label: String,
    #[props(default)] id: Option<String>,
    #[props(default)] mono: bool,
    #[props(default)] secret: bool,
    #[props(default)] tone: Tone,
    #[props(default)] lead: Option<Element>,
    #[props(default)] on_token: Option<EventHandler<ClickedToken>>,
    #[props(default)] on_edit: Option<EventHandler<String>>,
    on_commit: EventHandler<String>,
) -> Element {
    let pad = if lead.is_some() { FIELD_LEAD_PAD } else { FIELD_PAD };
    let mono = if mono { MONO } else { "" };
    let boxed = lead.is_some() || on_token.is_some();
    let fill = if boxed { "bg-transparent" } else { FIELD_FILL };
    // One string for the input and the backdrop, so the lead's inset moves the pills with the text.
    let metrics = format!("{FIELD_METRICS} {pad} {mono}");
    let input_class = format!("{metrics} {FIELD_INK} {} {fill}", tone.class());
    let input = rsx! {
        for key in std::iter::once(value) {
            FieldInput {
                key: "{key}",
                initial: key.clone(),
                id: id.clone(),
                class: input_class.clone(),
                overlay_class: format!("{metrics} border-transparent"),
                placeholder: placeholder.clone(),
                label: label.clone(),
                secret,
                on_token,
                on_edit,
                on_commit,
            }
        }
    };
    if !boxed {
        return input;
    }
    rsx! {
        span { class: "relative block w-full min-w-0 {FIELD_FILL}",
            {input}
            if let Some(lead) = lead {
                span { class: FIELD_LEAD, {lead} }
            }
        }
    }
}

/// The input of a [`Field`] or a [`CellField`], and with `on_token` the backdrop before it: the
/// backdrop keeps its own copy of the text and re-renders only for a keystroke that can change a
/// pill.
#[component]
fn FieldInput(
    initial: String,
    id: Option<String>,
    class: String,
    overlay_class: String,
    placeholder: String,
    label: String,
    #[props(default)] secret: bool,
    on_token: Option<EventHandler<ClickedToken>>,
    #[props(default)] on_edit: Option<EventHandler<String>>,
    on_commit: EventHandler<String>,
) -> Element {
    let mut pills = use_signal(|| initial.clone());
    let mut element = use_signal(|| None::<web_sys::HtmlInputElement>);
    let input_element = move || element.peek().clone();
    // The list goes wherever the pills do: both mark a value core interpolates.
    let list = use_input_suggest(
        Offer::Variables,
        use_callback(move |text: String| {
            if let Some(input) = input_element() {
                follow(&input);
            }
            if pills_changed(&pills.peek(), &text) {
                pills.set(text);
            }
        }),
    );
    let listing = on_token.is_some();
    let rows = if listing { list.rows() } else { Vec::new() };
    let aria = list.aria(listing, &rows);
    rsx! {
        if on_token.is_some() {
            TokenOverlay { value: pills(), class: overlay_class }
        }
        input {
            id,
            class: "{class}",
            r#type: if secret { "password" } else { "text" },
            spellcheck: "false",
            autocomplete: "off",
            placeholder: "{placeholder}",
            "aria-label": "{label}",
            role: aria.role,
            "aria-autocomplete": aria.autocomplete,
            "aria-expanded": aria.expanded,
            "aria-controls": aria.controls,
            "aria-activedescendant": aria.active,
            initial_value: "{initial}",
            onmounted: move |event| {
                element.set(
                    crate::dom::element_of(&event.data())
                        .and_then(|element| wasm_bindgen::JsCast::dyn_into(element).ok()),
                );
            },
            oninput: move |event: FormEvent| {
                let next = event.value();
                if let Some(on_edit) = on_edit {
                    on_edit.call(next.clone());
                }
                if on_token.is_none() {
                    return;
                }
                if let Some(input) = input_element() {
                    follow(&input);
                    list.on_input(&input);
                }
                if pills_changed(&pills.peek(), &next) {
                    pills.set(next);
                }
            },
            onscroll: move |_| {
                if on_token.is_some()
                    && let Some(input) = input_element()
                {
                    follow(&input);
                }
            },
            onmouseup: move |_| {
                if let Some(report) = on_token
                    && let Some(input) = input_element()
                    && let Some(token) = clicked_token(&input)
                {
                    report.call(token);
                }
            },
            onkeydown: move |event: KeyboardEvent| {
                if listing
                    && let Some(input) = input_element()
                    && list.on_keydown(&event, &input)
                {
                    return;
                }
                if event.key() == Key::Enter {
                    crate::dom::blur_active();
                }
            },
            onkeyup: move |_| {
                if listing && let Some(input) = input_element() {
                    list.on_keyup(&input);
                }
            },
            onblur: {
                let initial = initial.clone();
                move |event: FocusEvent| {
                    list.close();
                    let typed = crate::dom::event_value(&event);
                    if typed.as_deref().is_some_and(|typed| typed != initial) {
                        on_commit.call(typed.unwrap_or_default());
                    }
                }
            },
        }
        {list.render(rows, element())}
    }
}

const CELL_METRICS: &str = "h-row w-full min-w-0 truncate px-2 text-xs";
const CELL_INK: &str = "bg-transparent transition-[color,background-color] duration-(--duration-press) ease-out placeholder:text-ink-faint focus:outline-none";

/// What a cell's token backdrop shares with its input: everything that places a character.
pub fn cell_metrics(mono: bool) -> String {
    format!("{CELL_METRICS} {}", if mono { MONO } else { "" })
}

/// A cell's input in front of a token backdrop: the focus fill moves to the wrapper, behind it.
pub fn cell_token_class(mono: bool, tone: Tone) -> String {
    format!("{} {CELL_INK} {}", cell_metrics(mono), tone.class())
}

pub fn cell_class(mono: bool, tone: Tone) -> String {
    format!(
        "{CELL_METRICS} {} {CELL_INK} {} focus:bg-control",
        if mono { MONO } else { "" },
        tone.class()
    )
}

/// `CellField`, uncontrolled like [`Field`]: a borderless input in a list row that reports on blur.
/// With `on_token` the focus fill moves to the wrapper, behind the pills.
#[component]
pub fn CellField(
    value: String,
    label: String,
    #[props(default)] placeholder: String,
    #[props(default = true)] mono: bool,
    #[props(default)] tone: Tone,
    #[props(default)] on_token: Option<EventHandler<ClickedToken>>,
    on_commit: EventHandler<String>,
) -> Element {
    let metrics = cell_metrics(mono);
    let class = match on_token {
        Some(_) => cell_token_class(mono, tone),
        None => cell_class(mono, tone),
    };
    let input = rsx! {
        for key in std::iter::once(value) {
            FieldInput {
                key: "{key}",
                initial: key.clone(),
                id: None,
                class: class.clone(),
                overlay_class: metrics.clone(),
                placeholder: placeholder.clone(),
                label: label.clone(),
                on_token,
                on_commit,
            }
        }
    };
    if on_token.is_none() {
        return input;
    }
    rsx! {
        span { class: "relative block w-full min-w-0 focus-within:bg-control", {input} }
    }
}

const TAB_TRIGGER: &str = "relative h-tab shrink-0 border-b-2 border-transparent px-2.5 text-xs text-ink-dim transition-[color] duration-(--duration-press) ease-out hover:text-ink data-[state=active]:text-ink";

/// `TabTrigger`: the underline sits under the active one, and slides there from the tab it left.
/// `group` names the `useTabUnderline()` the list belongs to when the list is remounted per
/// document while Electron's stays: its underline then slides across the swap too.
#[component]
pub fn TabTrigger(
    label: String,
    active: bool,
    #[props(default)] count: Option<usize>,
    #[props(default)] id: Option<String>,
    #[props(default)] group: Option<&'static str>,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    let holding = use_hook(|| Rc::new(Cell::new(active)));
    holding.set(active);
    use_drop({
        let holding = holding.clone();
        move || {
            if let (Some(group), true) = (group, holding.get()) {
                motion::underline_left(group);
            }
        }
    });
    rsx! {
        button {
            r#type: "button",
            role: "tab",
            id,
            class: TAB_TRIGGER,
            "aria-selected": "{active}",
            "data-state": if active { "active" } else { "inactive" },
            tabindex: if active { "0" } else { "-1" },
            onclick: move |event| onclick.call(event),
            "{label}"
            if let Some(count) = count {
                span { class: "ml-1 text-ink-faint", "{count}" }
            }
            if active {
                span {
                    class: "absolute inset-x-0 -bottom-0.5 h-0.5 bg-accent",
                    "data-underline": "",
                    onmounted: move |event| {
                        if let Some(element) = dom::element_of(&event.data()) {
                            motion::slide_underline(&element, group);
                        }
                    },
                }
            }
        }
    }
}

const STATUS_TAG: &str = "shrink-0 rounded-sm px-1.5 py-px font-mono text-2xs";

pub fn status_tag(status: &Status) -> Element {
    rsx! {
        span { class: "{STATUS_TAG} {tone_tag_class(status_tone(status))}", "{status_text(status)}" }
    }
}

/// The status tag's shape for a status that is not a response's: a proto's health.
pub fn tone_tag(text: &str, tone: crate::model::response::Tone) -> Element {
    rsx! {
        span { class: "{STATUS_TAG} {tone_tag_class(tone)}", "{text}" }
    }
}

const LABEL: &str = "text-2xs text-ink-dim";

#[component]
pub fn Labelled(label: String, id: String, #[props(default)] hint: Option<String>, children: Element) -> Element {
    rsx! {
        div { class: "flex flex-col gap-1.5",
            label { r#for: "{id}", class: LABEL, "{label}" }
            {children}
            if let Some(hint) = hint {
                p { class: "text-2xs text-ink-faint", "{hint}" }
            }
        }
    }
}

/// A quiet line in the middle of a pane: `Notice` in `RequestEditor.tsx`.
pub fn notice(text: &str) -> Element {
    rsx! {
        div { class: "flex min-h-0 flex-1 items-center justify-center p-gutter",
            p { class: "text-xs text-ink-faint", "{text}" }
        }
    }
}

/// A quiet line at the top of a pane: `Hint` in `ResponsePane.tsx`.
pub fn hint(text: &str) -> Element {
    rsx! {
        p { class: "p-gutter text-xs text-ink-faint", "{text}" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerTone {
    Danger,
    Warn,
}

/// `max-h-32` is eight `text-2xs` lines; past that the list scrolls and the count says so.
const BANNER_DETAILS: &str = "flex flex-col overflow-y-auto overscroll-contain max-h-32";
const BANNER_VISIBLE_DETAILS: usize = 8;

const COPY_ERROR_LABEL: &str = "Copy error";

/// What a danger banner's copy button puts on the clipboard: the headline, then every detail line,
/// not only the eight on screen.
pub fn banner_text(message: &str, detail: Option<&str>, details: &[String]) -> String {
    let headline = match detail {
        Some(detail) => format!("{message} {detail}"),
        None => message.to_owned(),
    };
    std::iter::once(headline)
        .chain(details.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `ui/Banner.tsx`: the one notice bar, above what it is about. A danger banner carries the one
/// string worth pasting into a bug report, so it has a copy button; a warning never does.
#[component]
pub fn Banner(
    tone: BannerTone,
    message: String,
    #[props(default)] detail: Option<String>,
    #[props(default)] details: Vec<String>,
    #[props(default)] children: Element,
) -> Element {
    let (surface, ink) = match tone {
        BannerTone::Danger => ("border-danger/40 bg-danger/10", "text-danger"),
        BannerTone::Warn => ("border-warn/40 bg-warn/10", "text-warn"),
    };
    let copied = (tone == BannerTone::Danger).then(|| banner_text(&message, detail.as_deref(), &details));
    let copy = use_callback(move |()| {
        let text = copied.clone();
        Box::pin(async move { text }) as futures_util::future::LocalBoxFuture<'static, Option<String>>
    });
    // Every banner arrives as `BANNER_MOTION`'s `initial` says; inside a presence, the presence
    // runs both ways instead.
    let presented = try_use_context::<InPresence>().is_some();
    rsx! {
        div {
            role: "alert",
            class: "flex shrink-0 items-start gap-2 border-b px-gutter py-1.5 {surface}",
            onmounted: move |event| {
                if !presented && let Some(element) = dom::element_of(&event.data()) {
                    motion::banner_in(&element, None);
                }
            },
            {glyph(icons::WARNING_FILL, icons::ICON_SIZE, &format!("mt-px shrink-0 {ink}"))}
            div { class: "flex min-w-0 flex-1 flex-col",
                div { class: "flex min-w-0 items-center gap-2",
                    span { class: "text-xs text-ink", "{message}" }
                    if details.len() > BANNER_VISIBLE_DETAILS {
                        span { class: "shrink-0 text-2xs text-ink-faint", "{details.len()} issues" }
                    }
                    if let Some(detail) = detail {
                        span { class: "truncate font-mono text-2xs text-ink-faint", "{detail}" }
                    }
                }
                if !details.is_empty() {
                    div { class: BANNER_DETAILS,
                        for line in details {
                            span { class: "text-2xs text-ink-dim", "{line}" }
                        }
                    }
                }
            }
            div { class: "flex shrink-0 items-center gap-1",
                if tone == BannerTone::Danger {
                    CopyButton { label: COPY_ERROR_LABEL, read: copy }
                }
                {children}
            }
        }
    }
}

const ALERT_SURFACE: &str = "pointer-events-auto flex w-full items-start gap-2 rounded-popover border border-line-strong py-1.5 pr-1.5 pl-3 shadow-popover outline-none";
// One scroll for the whole text, message and details together: a long path or a long list never
// grows the alert past this, and never nests a second scroll inside it.
const ALERT_BODY: &str = "flex max-h-48 min-w-0 flex-1 flex-col gap-1 overflow-y-auto overscroll-contain py-1";
const ALERT_DETAILS: &str = "flex flex-col";
const DISMISS_LABEL: &str = "Dismiss";
const PATH_SEPARATOR: char = '/';

/// The pieces of `text` that end at a `/`: a path in a narrow alert then wraps between its
/// segments, and `wrap-anywhere` only breaks a segment longer than the line. The text is unchanged.
fn path_segments(text: &str) -> Vec<&str> {
    text.split_inclusive(PATH_SEPARATOR).collect()
}

/// `text` with a `<wbr>` after each `/`, as [`path_segments`] cuts it.
fn path_breaks(text: &str) -> Element {
    let segments = path_segments(text);
    rsx! {
        for segment in segments {
            "{segment}"
            wbr {}
        }
    }
}

/// A notice about the window or the whole workspace, floating in the window's corner instead of a
/// bar that pushes the workspace down by its own height. What belongs to one pane stays a
/// [`Banner`] above it. A danger alert interrupts (`alert`); a warning waits its turn (`status`).
/// With `on_dismiss` it has a close button and Escape inside it closes it; without, it holds until
/// what it reports is over. The copy button, its action (`children`) and the close button sit at
/// its top-right, in that order: copy before the action, as a banner's. Its text scrolls past
/// `ALERT_BODY`'s height, so the alert never grows over the pane it floats on. Its edge is a popover's;
/// the tinted ground and the glyph say the tone, so red stays a signal and not a frame.
#[component]
pub fn Alert(
    tone: BannerTone,
    message: String,
    #[props(default)] details: Vec<String>,
    #[props(default)] on_dismiss: Option<EventHandler<()>>,
    #[props(default)] children: Element,
) -> Element {
    let (surface, ink, role) = match tone {
        BannerTone::Danger => ("bg-alert-danger", "text-danger", "alert"),
        BannerTone::Warn => ("bg-alert-warn", "text-warn", "status"),
    };
    let copied = (tone == BannerTone::Danger).then(|| banner_text(&message, None, &details));
    let copy = use_callback(move |()| {
        let text = copied.clone();
        Box::pin(async move { text }) as futures_util::future::LocalBoxFuture<'static, Option<String>>
    });
    rsx! {
        div {
            role,
            class: "{ALERT_SURFACE} {surface}",
            onkeydown: move |event| {
                if event.key() == Key::Escape && let Some(dismiss) = on_dismiss {
                    event.stop_propagation();
                    dismiss.call(());
                }
            },
            {glyph(icons::WARNING_FILL, icons::ICON_SIZE, &format!("mt-1.5 shrink-0 {ink}"))}
            div { class: ALERT_BODY,
                div { class: "flex min-w-0 items-baseline gap-2",
                    span { class: "min-w-0 text-xs wrap-anywhere text-ink", {path_breaks(&message)} }
                    if details.len() > BANNER_VISIBLE_DETAILS {
                        span { class: "shrink-0 text-2xs text-ink-faint", "{details.len()} issues" }
                    }
                }
                if !details.is_empty() {
                    div { class: ALERT_DETAILS,
                        for line in details {
                            span { class: "text-2xs wrap-anywhere text-ink-dim", {path_breaks(&line)} }
                        }
                    }
                }
            }
            div { class: "flex shrink-0 items-center gap-1",
                if tone == BannerTone::Danger {
                    CopyButton { label: COPY_ERROR_LABEL, read: copy }
                }
                {children}
                if let Some(dismiss) = on_dismiss {
                    IconButton { label: DISMISS_LABEL, onclick: move |_| dismiss.call(()),
                        {glyph(icons::CLOSE, icons::ICON_SIZE, "")}
                    }
                }
            }
        }
    }
}

/// `motion`'s arrival or leave for a banner or a floating alert.
type Travel = fn(&web_sys::Element, Option<&motion::Running>) -> Option<motion::Running>;

/// Which way a [`BannerPresence`] moves what it shows: toward the edge it is anchored to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoticeEdge {
    /// A banner, on the bar above what it is about.
    #[default]
    Bar,
    /// An alert in one of the workspace's bottom corners.
    Bottom,
    /// An alert in one of the workspace's top corners.
    Top,
}

impl NoticeEdge {
    fn travel(self) -> (Travel, Travel) {
        match self {
            NoticeEdge::Bar => (motion::banner_in, motion::banner_out),
            NoticeEdge::Bottom => (motion::alert_rise_in, motion::alert_sink_out),
            NoticeEdge::Top => (motion::alert_drop_in, motion::alert_lift_out),
        }
    }
}

/// Marks the banners a [`BannerPresence`] runs, so they leave their arrival to it.
#[derive(Clone, Copy)]
struct InPresence;

/// `<AnimatePresence>` around a banner: `render` draws it while `shown` holds a value, and it
/// stays drawn from the last value for one `BANNER_MS` after `shown` empties, so it leaves as
/// `BANNER_MOTION`'s `exit` says rather than at once. Shown again mid-leave, it comes back from
/// where the leave got to. `initial: false` is `initial={false}`: a banner already shown when the
/// presence first renders appears without arriving. `edge` names the side an [`Alert`] stands
/// against, which it travels toward instead of a banner's bar.
#[component]
pub fn BannerPresence<T: Clone + PartialEq + 'static>(
    shown: Option<T>,
    render: Callback<T, Element>,
    #[props(default = true)] initial: bool,
    #[props(default)] edge: NoticeEdge,
) -> Element {
    use_context_provider(|| InPresence);
    let (arrive, leave) = edge.travel();
    let showing = shown.is_some();
    // What a leaving banner is drawn from. Not a signal: it follows `shown` on every render, and
    // a write during render would schedule another.
    let kept = use_hook(|| Rc::new(RefCell::new(None::<T>)));
    if let Some(value) = shown.as_ref() {
        *kept.borrow_mut() = Some(value.clone());
    }
    let skip_arrival = use_hook(|| Rc::new(Cell::new(!initial && showing)));
    let mut present = use_signal(|| showing);
    let mut wrapper = use_signal(|| None::<web_sys::Element>);
    let mut running = use_signal(|| None::<motion::Running>);
    let mut leaving = use_signal(|| false);
    let mut turn = use_signal(|| 0_u32);
    use_effect(use_reactive!(|showing| {
        let this_turn = *turn.peek() + 1;
        turn.set(this_turn);
        if showing {
            if *leaving.peek() {
                leaving.set(false);
                let interrupted = running.write().take();
                let element = wrapper.peek().as_ref().and_then(moving_part);
                running.set(element.and_then(|element| arrive(&element, interrupted.as_ref())));
            } else if !*present.peek() {
                present.set(true);
            }
        } else if *present.peek() {
            leaving.set(true);
            let interrupted = running.write().take();
            let element = wrapper.peek().as_ref().and_then(moving_part);
            running.set(element.and_then(|element| leave(&element, interrupted.as_ref())));
            spawn(async move {
                dom::sleep(motion::BANNER_MS).await;
                if *turn.peek() == this_turn {
                    running.set(None);
                    wrapper.set(None);
                    leaving.set(false);
                    present.set(false);
                }
            });
        }
    }));
    let drawn = if present() {
        shown.or_else(|| kept.borrow().clone())
    } else {
        None
    };
    let Some(value) = drawn else {
        return rsx! {};
    };
    rsx! {
        div {
            class: "contents",
            "data-banner-presence": if leaving() { "leaving" } else { "shown" },
            onmounted: move |event| {
                let element = dom::element_of(&event.data());
                if skip_arrival.replace(false) {
                    wrapper.set(element);
                    return;
                }
                running.set(element.as_ref().and_then(moving_part).and_then(|part| arrive(&part, None)));
                wrapper.set(element);
            },
            {render.call(value)}
        }
    }
}

/// The first element under `wrapper` that has a box: the presence's wrapper and a call site's own
/// id wrapper are `display: contents`, and an element without a box shows no animation.
fn moving_part(wrapper: &web_sys::Element) -> Option<web_sys::Element> {
    let mut element = wrapper.first_element_child()?;
    while motion::displays_contents(&element) {
        element = element.first_element_child()?;
    }
    Some(element)
}

const PROGRESS_TRACK: &str = "relative h-1 w-full overflow-hidden rounded-full bg-control";
const PROGRESS_FILL: &str =
    "h-full w-full origin-left bg-accent transition-transform duration-(--duration-panel) ease-out";

/// `ui/Progress.tsx`: a determinate bar when the total is known, the in-flight sweep when not
/// (no `aria-valuenow`, which is how ARIA spells indeterminate).
#[component]
pub fn Progress(done: u64, total: Option<u64>, label: String, #[props(default)] class: String) -> Element {
    match total {
        None => rsx! {
            div {
                role: "progressbar",
                aria_label: "{label}",
                class: "{PROGRESS_TRACK} inflight-bar {class}",
                style: "--inflight-thickness: 4px",
            }
        },
        Some(total) => {
            let scale = crate::model::migration::bar_scale(done, Some(total));
            rsx! {
                div {
                    role: "progressbar",
                    aria_label: "{label}",
                    aria_valuemin: "0",
                    aria_valuemax: "{total}",
                    aria_valuenow: "{done}",
                    class: "{PROGRESS_TRACK} {class}",
                    div { class: PROGRESS_FILL, style: "transform: scaleX({scale})" }
                }
            }
        }
    }
}

/// `SkeletonBlock`: a grey bar standing in for text that has not arrived.
pub fn skeleton_block(width: Option<u32>, class: &str) -> Element {
    rsx! {
        div {
            class: "skeleton-block {class}",
            style: width.map(|width| format!("width: {width}%")),
        }
    }
}

const SEGMENTED: &str =
    "inline-flex h-control-lg shrink-0 items-center gap-0.5 rounded-sm border border-line-strong bg-control p-0.5";
/// The chrome tier sits in an `h-tab` row: a 26px frame with a 1px inset, so a segment's
/// `rounded-xs` is the frame's `rounded-sm` less the inset and the two corners stay concentric.
const SEGMENTED_CHROME: &str =
    "inline-flex h-control shrink-0 items-center gap-px rounded-sm border border-line bg-control p-px";
const SEGMENT: &str = "relative flex h-full cursor-default items-center rounded-xs px-2.5 text-xs select-none transition-[color,background-color] duration-(--duration-press) ease-out has-[:focus-visible]:ring-1 has-[:focus-visible]:ring-accent";
const SEGMENT_ON: &str = "bg-selected text-ink";
const SEGMENT_OFF: &str = "text-ink-dim hover:bg-hover hover:text-ink";

/// One option of a `Segmented`: `id` goes on the segment the pointer presses.
#[derive(Clone, PartialEq, Debug)]
pub struct Segment {
    pub id: String,
    pub value: String,
    pub label: String,
}

/// A mode picked from two to four words: a radio group drawn as one control, for a choice that
/// changes how the content below it is shown rather than which document is open (that is a
/// `TabTrigger`). The radios are real and `sr-only`, as in `Choice`, for the arrow keys.
#[component]
pub fn Segmented(
    name: &'static str,
    label: &'static str,
    segments: Vec<Segment>,
    selected: String,
    #[props(default)] tier: Option<Tier>,
    on_pick: EventHandler<String>,
) -> Element {
    let frame = match tier {
        Some(Tier::Chrome) => SEGMENTED_CHROME,
        _ => SEGMENTED,
    };
    rsx! {
        div { role: "radiogroup", aria_label: label, class: frame,
            for segment in segments {
                label {
                    key: "{segment.value}",
                    id: segment.id.clone(),
                    class: format!("{SEGMENT} {}", if segment.value == selected { SEGMENT_ON } else { SEGMENT_OFF }),
                    input {
                        r#type: "radio",
                        class: "sr-only",
                        name,
                        value: segment.value.clone(),
                        checked: segment.value == selected,
                        onchange: {
                            let value = segment.value.clone();
                            move |_| on_pick.call(value.clone())
                        },
                    }
                    "{segment.label}"
                }
            }
        }
    }
}

const SWITCH_ROW: &str = "flex cursor-default items-start gap-3 select-none";

/// An on/off setting that applies the moment it flips: a title, what turning it on does, and the
/// switch at the right edge on the title's line. `shell.css` draws the switch.
#[component]
pub fn Switch(
    id: &'static str,
    title: &'static str,
    #[props(default)] detail: Option<&'static str>,
    checked: bool,
    #[props(default)] disabled: bool,
    on_change: EventHandler<bool>,
) -> Element {
    rsx! {
        label { class: SWITCH_ROW,
            span { class: "flex min-w-0 flex-1 flex-col gap-0.5",
                span { class: "text-xs text-ink", {title} }
                if let Some(detail) = detail {
                    span { class: "text-2xs text-ink-faint", {detail} }
                }
            }
            input {
                id,
                r#type: "checkbox",
                role: "switch",
                class: "mt-px",
                checked,
                disabled,
                onchange: move |event| on_change.call(event.checked()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{banner_text, path_segments};

    #[test]
    fn given_a_path_in_an_alert_when_cut_then_each_segment_keeps_its_slash_and_the_text_is_whole() {
        let message = "failed to write /var/T/a b.yaml: EACCES";
        let segments = path_segments(message);
        assert_eq!(segments, ["failed to write /", "var/", "T/", "a b.yaml: EACCES"]);
        assert_eq!(segments.concat(), message);
        assert_eq!(path_segments("no path"), ["no path"]);
    }

    #[test]
    fn given_a_danger_banner_when_copied_then_the_headline_leads_every_detail_line() {
        let details = vec!["one".to_owned(), "two".to_owned()];
        assert_eq!(
            banner_text("Failed", Some("x.yaml"), &details),
            "Failed x.yaml\none\ntwo"
        );
        assert_eq!(banner_text("Failed", None, &[]), "Failed");
    }
}

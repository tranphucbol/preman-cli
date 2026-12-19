//! `ui/Dialog.tsx`'s `AskDialog`: a name, a confirmation, or what to create and where.
//!
//! Radix's focus trap is not ported; the scrim takes the click outside and Escape closes, which is
//! what Radix does with both.

use std::rc::Rc;

use dioxus::prelude::*;
use protocol::{EngineCall, MethodChoice, MethodChoices, RequestKind};

use crate::bridge;
use crate::controls::{Choice, Labelled, Select, Tier, Variant, button_class};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::method::{SQL_CLASS, SQL_LABEL, kind_glyph};
use crate::model::method_field::{self, NO_METHOD};
use crate::model::mock::parse_status;
use crate::session::{Ask, CreateTarget, SessionStore};

const OVERLAY: &str = "scrim-enter fixed inset-0 z-menu bg-black/50";
const CONTENT: &str = "modal-enter fixed left-1/2 top-1/3 z-menu w-96 -translate-x-1/2 -translate-y-1/2 rounded-dialog border border-line-strong bg-panel p-4 shadow-dialog outline-none";
const NAME_LABEL: &str = "mb-1 block text-2xs font-medium tracking-wide text-ink-dim uppercase";
const NAME_FIELD: &str = "h-control-lg w-full min-w-0 border text-xs px-2 rounded-sm border-line-strong transition-[color,background-color,border-color] duration-(--duration-press) ease-out placeholder:text-ink-faint disabled:text-ink-faint text-ink rounded-sm bg-control";
const CHOICE: &str = "flex h-row cursor-default items-center gap-2 rounded-sm px-2 text-xs text-ink select-none has-[:focus-visible]:ring-1 has-[:focus-visible]:ring-accent";
const TARGET_CHOICES: [(RequestKind, &str); 5] = [
    (RequestKind::HttpRequest, "HTTP request"),
    (RequestKind::GrpcRequest, "gRPC request"),
    (RequestKind::KafkaProducer, "Kafka producer"),
    (RequestKind::KafkaConsumer, "Kafka consumer"),
    (RequestKind::SqlRequest, "SQL request"),
];
const GROUP_SUBMIT: &str = "New folder";
const ROOT_GROUP_SUBMIT: &str = "New collection";
const ROOT_HINT: &str = "A request has to live in a collection. Make one first, or pick one above.";
const METHOD_HINT: &str = "Optional. The methods of the workspace's declared protos.";
const METHODS_LOADING: &str = "Reading the workspace's protos…";
const GRPC_REQUEST_SUBMIT: &str = "Create";
const EXAMPLE_SUBMIT: &str = "Save";
const SOLE_REQUEST: usize = 1;

#[component]
pub fn AskDialog() -> Element {
    let session = use_context::<SessionStore>();
    let mut ask_signal = session.ask;
    let Some(ask) = ask_signal() else {
        return rsx! {};
    };
    let mut close = move || ask_signal.set(None);
    rsx! {
        div { class: OVERLAY, onclick: move |_| close() }
        div {
            id: "ask-dialog",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{ask.title()}",
            class: CONTENT,
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Escape {
                    event.stop_propagation();
                    close();
                }
            },
            h2 { class: "mb-3 text-sm font-medium text-ink", "{ask.title()}" }
            match &*ask {
                Ask::Name { .. } => rsx! { NameForm { ask: Rc::clone(&ask) } },
                Ask::Confirm { .. } => rsx! { ConfirmForm { ask: Rc::clone(&ask) } },
                Ask::Create { .. } => rsx! { CreateForm { ask: Rc::clone(&ask) } },
                Ask::GrpcRequest { .. } => rsx! { GrpcRequestForm { ask: Rc::clone(&ask) } },
                Ask::Example { .. } => rsx! { ExampleForm { ask: Rc::clone(&ask) } },
                Ask::Delete { .. } => rsx! { DeleteForm { ask: Rc::clone(&ask) } },
            }
        }
    }
}

fn autofocus(event: MountedEvent) {
    spawn(async move {
        let _ = event.set_focus(true).await;
    });
}

#[component]
fn NameForm(ask: Rc<Ask>) -> Element {
    let session = use_context::<SessionStore>();
    let Ask::Name {
        label,
        initial,
        submit,
        on_confirm,
        check,
        ..
    } = &*ask
    else {
        return rsx! {};
    };
    let mut name = use_signal(|| initial.clone());
    let mut refusal = use_signal(String::new);
    let trimmed = name().trim().to_owned();
    let on_confirm = Rc::clone(on_confirm);
    let check = check.clone();
    let mut asked = session.ask;
    rsx! {
        form {
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                let trimmed = name.peek().trim().to_owned();
                if trimmed.is_empty() {
                    return;
                }
                if let Some(check) = check.clone() {
                    spawn(async move {
                        match check(trimmed).await {
                            Some(message) => refusal.set(message),
                            None => asked.set(None),
                        }
                    });
                    return;
                }
                asked.set(None);
                on_confirm(trimmed);
            },
            label { class: NAME_LABEL, r#for: "ask-name", "{label}" }
            input {
                id: "ask-name",
                class: NAME_FIELD,
                r#type: "text",
                spellcheck: "false",
                autocomplete: "off",
                value: "{name}",
                oninput: move |event| {
                    name.set(event.value());
                    refusal.set(String::new());
                },
                onmounted: autofocus,
            }
            p { id: "ask-name-refusal", class: "mt-1 text-2xs text-danger", "aria-live": "polite", "{refusal}" }
            Actions { submit: submit.clone(), disabled: trimmed.is_empty(), danger: false }
        }
    }
}

#[component]
fn ConfirmForm(ask: Rc<Ask>) -> Element {
    let session = use_context::<SessionStore>();
    let Ask::Confirm {
        body,
        submit,
        on_confirm,
        ..
    } = &*ask
    else {
        return rsx! {};
    };
    let on_confirm = Rc::clone(on_confirm);
    let mut asked = session.ask;
    rsx! {
        form {
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                asked.set(None);
                on_confirm();
            },
            p { class: "text-xs leading-relaxed text-ink-dim", "{body}" }
            Actions { submit: submit.clone(), disabled: false, danger: true }
        }
    }
}

/// A delete that costs something elsewhere: what stops working, one row each. With nothing to
/// list it is the title and the buttons only.
#[component]
fn DeleteForm(ask: Rc<Ask>) -> Element {
    let session = use_context::<SessionStore>();
    let Ask::Delete {
        body,
        items,
        on_confirm,
        ..
    } = &*ask
    else {
        return rsx! {};
    };
    let on_confirm = Rc::clone(on_confirm);
    let mut asked = session.ask;
    rsx! {
        form {
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                asked.set(None);
                on_confirm();
            },
            if let Some(body) = body {
                p { class: "text-xs leading-relaxed text-ink-dim", "{body}" }
            }
            if !items.is_empty() {
                ul { id: "ask-items", class: "mt-2 flex flex-col",
                    for item in items.iter() {
                        li { key: "{item}", class: "flex h-row min-w-0 items-center gap-1.5 text-xs",
                            span { class: "shrink-0 font-mono text-2xs font-medium {SQL_CLASS}", style: "width: 5ch", "{SQL_LABEL}" }
                            span { class: "min-w-0 truncate text-ink", "{item}" }
                        }
                    }
                }
            }
            DeleteActions {}
        }
    }
}

#[component]
fn DeleteActions() -> Element {
    let session = use_context::<SessionStore>();
    let mut asked = session.ask;
    rsx! {
        div { class: "mt-4 flex justify-end gap-2",
            button {
                id: "ask-cancel",
                r#type: "button",
                class: button_class(Variant::Neutral, None),
                onclick: move |_| asked.set(None),
                "Cancel"
            }
            button {
                id: "ask-submit",
                r#type: "submit",
                class: button_class(Variant::Danger, None),
                onmounted: autofocus,
                {glyph(icons::DELETE, ICON_SIZE, "")}
                "Delete"
            }
        }
    }
}

#[component]
fn Actions(submit: String, disabled: bool, danger: bool) -> Element {
    let session = use_context::<SessionStore>();
    let mut asked = session.ask;
    let variant = if danger { Variant::Danger } else { Variant::Primary };
    rsx! {
        div { class: "mt-4 flex justify-end gap-2",
            button {
                id: "ask-cancel",
                r#type: "button",
                class: button_class(Variant::Neutral, None),
                onclick: move |_| asked.set(None),
                "Cancel"
            }
            button {
                id: "ask-submit",
                r#type: "submit",
                class: button_class(variant, None),
                disabled,
                onmounted: move |event| {
                    if danger {
                        autofocus(event);
                    }
                },
                "{submit}"
            }
        }
    }
}

#[component]
fn CreateForm(ask: Rc<Ask>) -> Element {
    let session = use_context::<SessionStore>();
    let Ask::Create {
        initial_target,
        destinations,
        initial_destination_id,
        root_destination_id,
        on_confirm,
        ..
    } = &*ask
    else {
        return rsx! {};
    };
    let mut target = use_signal(|| *initial_target);
    let mut name = use_signal(String::new);
    let mut destination = use_signal(|| initial_destination_id.clone());
    let method = use_signal(|| NO_METHOD.to_owned());
    let grpc = target() == RequestKind::GrpcRequest;
    let methods = use_declared_methods(grpc);
    let trimmed = name().trim().to_owned();
    let unnamed = trimmed.is_empty();
    let at_root = destination() == *root_destination_id;
    let mut asked = session.ask;
    let mut commit = {
        let on_confirm = Rc::clone(on_confirm);
        move |chosen: CreateTarget| {
            let trimmed = name.peek().trim().to_owned();
            let destination = destination.peek().clone();
            let picked = (chosen == CreateTarget::Request(RequestKind::GrpcRequest))
                .then(|| method_field::picked(methods.peek().as_deref(), &method.peek()))
                .flatten();
            asked.set(None);
            on_confirm(trimmed, destination, chosen, picked);
        }
    };
    let choices: Vec<Choice> = destinations
        .iter()
        .map(|destination| Choice::new(destination.id.clone(), destination.label.clone()))
        .collect();
    let mut submit_commit = commit.clone();
    rsx! {
        form {
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                if unnamed || at_root {
                    return;
                }
                submit_commit(CreateTarget::Request(target()));
            },
            div { class: "flex flex-col gap-3",
                div {
                    p { class: "text-2xs text-ink-dim", "Type" }
                    div { role: "radiogroup", "aria-label": "Type", class: "mt-1.5 flex flex-col gap-px",
                        for (kind , text) in TARGET_CHOICES {
                            label {
                                key: "{text}",
                                class: if target() == kind { "{CHOICE} bg-selected" } else { "{CHOICE} hover:bg-hover" },
                                input {
                                    r#type: "radio",
                                    name: "ask-create-target",
                                    class: "sr-only",
                                    checked: target() == kind,
                                    onchange: move |_| target.set(kind),
                                }
                                {
                                    let (path, tint) = kind_glyph(kind);
                                    glyph(path, ICON_SIZE, tint)
                                }
                                "{text}"
                                if target() == kind {
                                    {glyph(icons::CHECK, ICON_SIZE, "ml-auto text-accent")}
                                }
                            }
                        }
                    }
                }
                Labelled { label: "Name", id: "ask-create-name",
                    input {
                        id: "ask-create-name",
                        class: NAME_FIELD,
                        r#type: "text",
                        spellcheck: "false",
                        autocomplete: "off",
                        value: "{name}",
                        oninput: move |event| name.set(event.value()),
                        onmounted: autofocus,
                    }
                }
                Labelled {
                    label: "In",
                    id: "ask-create-destination",
                    hint: at_root.then(|| ROOT_HINT.to_owned()),
                    Select {
                        id: "ask-create-destination",
                        label: "In",
                        value: destination(),
                        choices,
                        tier: Tier::Content,
                        full: true,
                        on_change: move |next| destination.set(next),
                    }
                }
                if grpc {
                    MethodField { id: "ask-create-method", method, methods }
                }
            }
            div { class: "mt-4 flex items-center gap-2",
                button {
                    id: "ask-create-folder",
                    r#type: "button",
                    class: button_class(Variant::Neutral, None),
                    disabled: unnamed,
                    onclick: move |_| commit(CreateTarget::Folder),
                    if at_root { "{ROOT_GROUP_SUBMIT}" } else { "{GROUP_SUBMIT}" }
                }
                div { class: "ml-auto flex gap-2",
                    button {
                        id: "ask-cancel",
                        r#type: "button",
                        class: button_class(Variant::Neutral, None),
                        onclick: move |_| asked.set(None),
                        "Cancel"
                    }
                    button {
                        id: "ask-submit",
                        r#type: "submit",
                        class: button_class(Variant::Primary, None),
                        disabled: unnamed || at_root,
                        "Create"
                    }
                }
            }
        }
    }
}

/// The sidebar's New request › gRPC: the `+` form's Name and Method, without the Type and the
/// destination the row it was asked from already decided.
#[component]
fn GrpcRequestForm(ask: Rc<Ask>) -> Element {
    let session = use_context::<SessionStore>();
    let Ask::GrpcRequest { on_confirm, .. } = &*ask else {
        return rsx! {};
    };
    let mut name = use_signal(String::new);
    let method = use_signal(|| NO_METHOD.to_owned());
    let methods = use_declared_methods(true);
    let unnamed = name().trim().is_empty();
    let on_confirm = Rc::clone(on_confirm);
    let mut asked = session.ask;
    rsx! {
        form {
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                let trimmed = name.peek().trim().to_owned();
                if trimmed.is_empty() {
                    return;
                }
                let picked = method_field::picked(methods.peek().as_deref(), &method.peek());
                asked.set(None);
                on_confirm(trimmed, picked);
            },
            div { class: "flex flex-col gap-3",
                Labelled { label: "Name", id: "ask-name",
                    input {
                        id: "ask-name",
                        class: NAME_FIELD,
                        r#type: "text",
                        spellcheck: "false",
                        autocomplete: "off",
                        value: "{name}",
                        oninput: move |event| name.set(event.value()),
                        onmounted: autofocus,
                    }
                }
                MethodField { id: "ask-method", method, methods }
            }
            Actions { submit: GRPC_REQUEST_SUBMIT.to_owned(), disabled: unnamed, danger: false }
        }
    }
}

/// `Save as example`: the request that keeps it, its name, and the status it answers with. The
/// engine refuses a taken name; the form stays open on its reason.
#[component]
fn ExampleForm(ask: Rc<Ask>) -> Element {
    let session = use_context::<SessionStore>();
    let Ask::Example {
        requests,
        request: initial_request,
        name: initial_name,
        status: initial_status,
        on_save,
        ..
    } = &*ask
    else {
        return rsx! {};
    };
    let mut request = use_signal(|| initial_request.clone());
    let mut name = use_signal(|| initial_name.clone());
    let mut status = use_signal(|| initial_status.map(|code| code.to_string()).unwrap_or_default());
    let mut refusal = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let asks_status = initial_status.is_some();
    let status_hint = asks_status.then(|| parse_status(&status()).err()).flatten();
    let bad_status = status_hint.is_some();
    let unnamed = name().trim().is_empty();
    let on_save = Rc::clone(on_save);
    let mut asked = session.ask;
    let choices: Vec<Choice> = requests
        .iter()
        .map(|(id, label)| Choice::new(id.clone(), label.clone()))
        .collect();
    let only = (requests.len() == SOLE_REQUEST).then(|| requests[0].1.clone());
    rsx! {
        form {
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                let trimmed = name.peek().trim().to_owned();
                let code = match asks_status.then(|| parse_status(&status.peek())) {
                    Some(Ok(code)) => Some(code),
                    Some(Err(_)) => return,
                    None => None,
                };
                if trimmed.is_empty() || *saving.peek() {
                    return;
                }
                saving.set(true);
                let on_save = Rc::clone(&on_save);
                let picked = request.peek().clone();
                spawn(async move {
                    let refused = on_save(picked, trimmed, code).await;
                    saving.set(false);
                    match refused {
                        Some(message) => refusal.set(message),
                        None => asked.set(None),
                    }
                });
            },
            div { class: "flex flex-col gap-3",
                match only {
                    Some(label) => rsx! {
                        div {
                            p { class: "text-2xs text-ink-dim", "Request" }
                            p { id: "example-request", class: "mt-1 truncate font-mono text-xs text-ink", "{label}" }
                        }
                    },
                    None => rsx! {
                        Labelled { label: "Request", id: "example-request",
                            Select {
                                id: "example-request",
                                label: "Request",
                                value: request(),
                                choices,
                                tier: Tier::Content,
                                full: true,
                                on_change: move |next| {
                                    request.set(next);
                                    refusal.set(String::new());
                                },
                            }
                        }
                    },
                }
                Labelled { label: "Name", id: "example-name",
                    input {
                        id: "example-name",
                        class: NAME_FIELD,
                        r#type: "text",
                        spellcheck: "false",
                        autocomplete: "off",
                        value: "{name}",
                        oninput: move |event| {
                            name.set(event.value());
                            refusal.set(String::new());
                        },
                        onmounted: autofocus,
                    }
                }
                if asks_status {
                    Labelled {
                        label: "Status",
                        id: "example-status",
                        hint: status_hint,
                        input {
                            id: "example-status",
                            class: "{NAME_FIELD} w-24 font-mono",
                            r#type: "text",
                            inputmode: "numeric",
                            spellcheck: "false",
                            autocomplete: "off",
                            "aria-invalid": if bad_status { "true" } else { "false" },
                            value: "{status}",
                            oninput: move |event| status.set(event.value()),
                        }
                    }
                }
            }
            p { id: "example-refusal", class: "mt-1 text-2xs text-danger", "aria-live": "polite", "{refusal}" }
            Actions { submit: EXAMPLE_SUBMIT.to_owned(), disabled: unnamed || bad_status || saving(), danger: false }
        }
    }
}

/// The workspace's declared methods, asked for once, the first time `wanted` holds: a list nobody
/// looks at costs a parse.
fn use_declared_methods(wanted: bool) -> Signal<Option<Vec<MethodChoice>>> {
    let mut methods = use_signal(|| None::<Vec<MethodChoice>>);
    use_effect(use_reactive!(|wanted| {
        if !wanted || methods.peek().is_some() {
            return;
        }
        spawn(async move {
            let call = EngineCall::ListMethods {
                node_id: None,
                draft: None,
            };
            // A workspace whose protos do not load still makes requests: the field offers None.
            let found = bridge::engine::<MethodChoices>(call)
                .await
                .map(|found| method_field::declared(found.methods))
                .unwrap_or_default();
            methods.set(Some(found));
        });
    }));
    methods
}

/// A new gRPC request's Method: optional, the declared unary methods, and a line while they load.
#[component]
fn MethodField(id: String, method: Signal<String>, methods: Signal<Option<Vec<MethodChoice>>>) -> Element {
    let mut method = method;
    let choices: Option<Vec<Choice>> = methods.read().as_deref().map(|methods| {
        method_field::offered(methods)
            .into_iter()
            .map(|(value, label)| Choice::new(value, label))
            .collect()
    });
    rsx! {
        Labelled { label: "Method", id: id.clone(), hint: METHOD_HINT.to_owned(),
            match choices {
                Some(choices) => rsx! {
                    Select {
                        id,
                        label: "Method",
                        value: method(),
                        choices,
                        tier: Tier::Content,
                        full: true,
                        mono: true,
                        on_change: move |next| method.set(next),
                    }
                },
                None => rsx! { p { class: "text-2xs text-ink-faint", "{METHODS_LOADING}" } },
            }
        }
    }
}

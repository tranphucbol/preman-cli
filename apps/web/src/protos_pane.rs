//! The proto manager: what this workspace declares, which shared links those go through, and a
//! review of what adding more would write. Port of `panes/ProtosPane.tsx`.
//!
//! Nothing is written until Apply: picking files or a folder asks the engine for a plan, the plan
//! is shown, and a link name already taken is decided here before Apply is allowed. The engine
//! does the planning and the writing; this pane only stages and shows.

use dioxus::prelude::*;
use protocol::{
    DeclaredSpec, DialogAsk, EngineCall, EngineError, LinkOverride, LinkOverrides, PlannedLink, PlannedSpec, SpecPlan,
    SpecsView,
};

use crate::controls::{Banner, BannerPresence, BannerTone, Button, IconButton, Tier, Variant};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::protos::{
    LinkState, MISSING_LABEL, UNLINKED_LABEL, free_name, link_states, plan_blocked, planned_writes, spec_flags,
    taken_names, unlinked_count, writes,
};
use crate::session::{FailureSource, SessionStore};

const LOADING_HINT: &str = "Reading protos…";
const NO_SPECS_HINT: &str = "This workspace declares no protos yet.";
const NO_PLAN_HINT: &str = "Every proto picked is already declared.";
const LEFT_ALONE: &str = "not on this machine";
const LOCATE_LABEL: &str = "Locate…";
const REPOINT_LABEL: &str = "Repoint…";
const DUPLICATE_LABEL: &str = "already declared";
const HINT_CLASS: &str = "p-gutter text-xs text-ink-faint";
const SECTION_HEADING: &str = "sticky top-0 z-chrome flex h-row shrink-0 items-center border-b border-line bg-panel px-gutter text-2xs font-medium tracking-wide text-ink-faint uppercase";
const FOOTER: &str = "flex shrink-0 items-center gap-2 border-t border-line px-gutter py-1.5";
const ROW: &str = "flex h-row items-center gap-2 border-b border-line px-gutter hover:bg-hover";

#[derive(Clone, Debug, PartialEq)]
enum PlanSource {
    Files(Vec<String>),
    Conversion,
}

#[derive(Clone, Debug, PartialEq)]
struct Staged {
    source: PlanSource,
    plan: SpecPlan,
    overrides: LinkOverrides,
}

type Failure = (String, Vec<String>);

fn failure_of(error: EngineError) -> Failure {
    (error.message, error.details)
}

/// Asks for a plan and stages it; an empty one is an answer, not a review with nothing in it.
async fn plan(source: PlanSource, overrides: LinkOverrides) -> Result<Option<Staged>, Failure> {
    let call = match &source {
        PlanSource::Files(files) => EngineCall::PlanSpecs {
            files: files.clone(),
            overrides: Some(overrides.clone()),
        },
        PlanSource::Conversion => EngineCall::PlanConversion {
            overrides: Some(overrides.clone()),
        },
    };
    let plan = crate::bridge::engine::<SpecPlan>(call).await.map_err(failure_of)?;
    if plan.entries.is_empty() {
        return Err((NO_PLAN_HINT.to_owned(), Vec::new()));
    }
    Ok(Some(Staged {
        source,
        plan,
        overrides,
    }))
}

/// `declare` is staged for review as soon as it arrives, as if those files had been picked: the
/// method picker sends the proto a request reads but the workspace does not declare.
#[component]
pub fn ProtosPane(#[props(default)] declare: Vec<String>, on_dismiss: EventHandler<()>) -> Element {
    let mut view = use_signal(|| None::<SpecsView>);
    let mut staged = use_signal(|| None::<Staged>);
    let mut failure = use_signal(|| None::<Failure>);
    let mut busy = use_signal(|| false);
    let mut nonce = use_signal(|| 0_u32);
    let session = use_context::<SessionStore>();

    use_effect(move || {
        let _ = nonce();
        spawn(async move {
            match crate::bridge::engine::<SpecsView>(EngineCall::Specs).await {
                Ok(answer) => {
                    view.set(Some(answer));
                    failure.set(None);
                    // The protos were read again: what the method list said about the old ones
                    // is stale, and the next list says it again if it still holds.
                    session.settle(FailureSource::Protos);
                }
                Err(error) => failure.set(Some(failure_of(error))),
            }
        });
    });

    // The one door every write and every plan goes through, so Apply cannot be pressed twice.
    let mut stage = move |result: Result<Option<Staged>, Failure>| match result {
        Ok(next) => {
            failure.set(None);
            staged.set(next);
        }
        Err(problem) => {
            if problem.0 == NO_PLAN_HINT {
                staged.set(None);
            }
            failure.set(Some(problem));
        }
    };
    let mut write = move |result: Result<SpecsView, EngineError>| match result {
        Ok(answer) => {
            view.set(Some(answer));
            staged.set(None);
            failure.set(None);
            session.settle(FailureSource::Protos);
        }
        Err(error) => failure.set(Some(failure_of(error))),
    };

    use_effect(use_reactive!(|declare| {
        if declare.is_empty() {
            return;
        }
        spawn(async move {
            busy.set(true);
            stage(plan(PlanSource::Files(declare), LinkOverrides::new()).await);
            busy.set(false);
        });
    }));

    let add_files = move |_| async move {
        let Ok(files) = crate::bridge::dialog(&DialogAsk::ProtoFiles).await else {
            return;
        };
        if files.is_empty() {
            return;
        }
        busy.set(true);
        stage(plan(PlanSource::Files(files), LinkOverrides::new()).await);
        busy.set(false);
    };
    let add_folder = move |_| async move {
        let Ok(picked) = crate::bridge::dialog(&DialogAsk::ProtoFolder).await else {
            return;
        };
        let Some(dir) = picked.into_iter().next() else {
            return;
        };
        busy.set(true);
        match crate::bridge::engine::<Vec<String>>(EngineCall::CollectProtos { dir: dir.clone() }).await {
            Err(error) => failure.set(Some(failure_of(error))),
            Ok(found) if found.is_empty() => failure.set(Some((format!("No .proto files under {dir}."), Vec::new()))),
            Ok(found) => stage(plan(PlanSource::Files(found), LinkOverrides::new()).await),
        }
        busy.set(false);
    };
    let convert = move |_| async move {
        busy.set(true);
        stage(plan(PlanSource::Conversion, LinkOverrides::new()).await);
        busy.set(false);
    };
    let decide = move |(name, decision): (String, LinkOverride)| async move {
        let Some(current) = staged.peek().clone() else {
            return;
        };
        let mut overrides = current.overrides.clone();
        overrides.insert(name, decision);
        busy.set(true);
        stage(plan(current.source, overrides).await);
        busy.set(false);
    };
    let apply = move |_| async move {
        let Some(current) = staged.peek().clone() else {
            return;
        };
        busy.set(true);
        write(crate::bridge::engine::<SpecsView>(EngineCall::ApplySpecs { plan: current.plan }).await);
        busy.set(false);
    };
    let locate = move |link: LinkState| async move {
        let start_in = view.peek().as_ref().and_then(|view| view.own_checkout.clone());
        let ask = DialogAsk::Checkout {
            name: link.name.clone(),
            start_in,
        };
        let Ok(picked) = crate::bridge::dialog(&ask).await else {
            return;
        };
        let Some(target) = picked.into_iter().next() else {
            return;
        };
        busy.set(true);
        let call = EngineCall::LinkCheckout {
            name: link.name,
            target,
            repoint: Some(true),
        };
        write(crate::bridge::engine::<SpecsView>(call).await);
        busy.set(false);
    };
    let drop_spec = move |spec: DeclaredSpec| async move {
        busy.set(true);
        let call = EngineCall::RemoveSpec {
            declared: spec.declared,
        };
        write(crate::bridge::engine::<SpecsView>(call).await);
        busy.set(false);
    };

    let shown = view();
    let current = staged();
    let shared_root = shown.as_ref().map(|view| view.shared_root.clone());
    let unlinked = shown.as_ref().map(unlinked_count).unwrap_or_default();

    rsx! {
        div { id: "protos-pane", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "Protos" }
                if let Some(root) = shared_root {
                    span { id: "protos-shared-root", class: "truncate font-mono text-2xs text-ink-faint", title: "{root}", "{root}" }
                }
                div { class: "flex-1" }
                IconButton {
                    id: "protos-reload",
                    label: "Reload",
                    onclick: move |_| {
                        staged.set(None);
                        nonce += 1;
                    },
                    {glyph(icons::REFRESH, ICON_SIZE, "")}
                }
                IconButton { id: "protos-close", label: "Close protos", onclick: move |_| on_dismiss.call(()), {glyph(icons::CLOSE, ICON_SIZE, "")} }
            }
            BannerPresence {
                shown: failure(),
                render: move |(message, details): (String, Vec<String>)| rsx! { Banner { tone: BannerTone::Danger, message, details } },
            }
            match (shown, current) {
                (None, _) => rsx! { p { class: HINT_CLASS, "{LOADING_HINT}" } },
                (Some(view), None) => rsx! {
                    Declared { view, busy: busy(), on_locate: locate, on_drop: drop_spec }
                    div { class: FOOTER,
                        Button { id: "protos-add-files", variant: Variant::Neutral, tier: Tier::Chrome, disabled: busy(), onclick: add_files, "Add protos…" }
                        Button { id: "protos-add-folder", variant: Variant::Neutral, tier: Tier::Chrome, disabled: busy(), onclick: add_folder, "Add a folder…" }
                        div { class: "flex-1" }
                        if unlinked > 0 {
                            Button { id: "protos-convert", variant: Variant::Neutral, tier: Tier::Chrome, disabled: busy(), onclick: convert, "Move {unlinked} onto links…" }
                        }
                    }
                },
                (Some(view), Some(staged_plan)) => rsx! {
                    Review {
                        plan: staged_plan.plan,
                        taken: view.links.iter().map(|link| link.name.clone()).collect::<Vec<_>>(),
                        busy: busy(),
                        on_decide: decide,
                        on_cancel: move |_| staged.set(None),
                        on_apply: apply,
                    }
                },
            }
        }
    }
}

fn section(title: String) -> Element {
    rsx! {
        div { class: SECTION_HEADING, "{title}" }
    }
}

#[component]
fn Declared(
    view: SpecsView,
    busy: bool,
    on_locate: EventHandler<LinkState>,
    on_drop: EventHandler<DeclaredSpec>,
) -> Element {
    let links = link_states(&view);
    rsx! {
        div { id: "protos-declared", class: "min-h-0 flex-1 overflow-auto",
            if !links.is_empty() {
                {section("Links".to_owned())}
                for state in links {
                    LinkRow { key: "{state.name}", state: state.clone(), busy, on_locate }
                }
            }
            {section(format!("Protos ({})", view.specs.len()))}
            if view.specs.is_empty() {
                p { class: HINT_CLASS, "{NO_SPECS_HINT}" }
            }
            for spec in view.specs.iter().cloned() {
                SpecRow { key: "{spec.declared}", spec, busy, on_drop }
            }
        }
    }
}

#[component]
fn LinkRow(state: LinkState, busy: bool, on_locate: EventHandler<LinkState>) -> Element {
    let icon = if state.missing { "text-danger" } else { "text-glyph" };
    let detail = if state.missing { "text-danger" } else { "text-ink-faint" };
    let label = if state.link.resolves {
        REPOINT_LABEL
    } else {
        LOCATE_LABEL
    };
    let variant = if state.missing {
        Variant::Primary
    } else {
        Variant::Quiet
    };
    let picked = state.clone();
    rsx! {
        div { class: ROW, "data-link": "{state.name}",
            {glyph(icons::LINK, ICON_SIZE, icon)}
            span { class: "w-48 shrink-0 truncate font-mono text-xs text-ink", title: "{state.name}", "{state.name}" }
            span { class: "min-w-0 flex-1 truncate font-mono text-2xs {detail}", title: "{state.detail}", "{state.detail}" }
            Button { variant, tier: Tier::Chrome, disabled: busy, onclick: move |_| on_locate.call(picked.clone()), "{label}" }
        }
    }
}

#[component]
fn SpecRow(spec: DeclaredSpec, busy: bool, on_drop: EventHandler<DeclaredSpec>) -> Element {
    let flags = spec_flags(&spec);
    let tone = if flags.missing { "text-danger" } else { "text-ink" };
    let label = format!("Remove {}", spec.declared);
    let dropped = spec.clone();
    rsx! {
        div { class: "group {ROW}", "data-spec": "{spec.declared}",
            span { class: "min-w-0 flex-1 truncate font-mono text-xs {tone}", title: "{spec.path}", "{spec.declared}" }
            if flags.missing {
                span { class: "shrink-0 text-2xs text-danger", "{MISSING_LABEL}" }
            }
            if flags.unlinked {
                span { class: "shrink-0 text-2xs text-warn", "{UNLINKED_LABEL}" }
            }
            IconButton { label, disabled: busy, onclick: move |_| on_drop.call(dropped.clone()), {glyph(icons::DELETE, ICON_SIZE, "")} }
        }
    }
}

#[component]
fn Review(
    plan: SpecPlan,
    taken: Vec<String>,
    busy: bool,
    on_decide: EventHandler<(String, LinkOverride)>,
    on_cancel: EventHandler<()>,
    on_apply: EventHandler<()>,
) -> Element {
    let held = taken_names(
        &taken
            .iter()
            .map(|name| protocol::LinkView {
                name: name.clone(),
                target: None,
                resolves: false,
            })
            .collect::<Vec<_>>(),
    );
    let count = planned_writes(&plan);
    let blocked = plan_blocked(&plan);
    let summary = if blocked {
        format!("{} link name in use — decide above", plan.conflicts.len())
    } else {
        format!("Writes {count} into resources.yaml")
    };
    rsx! {
        div { id: "protos-review", class: "min-h-0 flex-1 overflow-auto",
            if !plan.links.is_empty() {
                {section("Links".to_owned())}
                for link in plan.links.iter().cloned() {
                    PlannedLinkRow { key: "{link.name}", free: free_name(&link.name, &held), link, busy, on_decide }
                }
            }
            {section(format!("Protos ({count})"))}
            for entry in plan.entries.iter().cloned() {
                PlannedRow { key: "{entry.source}", entry }
            }
        }
        div { class: FOOTER,
            span { id: "protos-review-summary", class: "min-w-0 flex-1 truncate text-2xs text-ink-faint", "{summary}" }
            Button { id: "protos-cancel", variant: Variant::Neutral, tier: Tier::Chrome, onclick: move |_| on_cancel.call(()), "Cancel" }
            Button {
                id: "protos-apply",
                variant: Variant::Primary,
                tier: Tier::Chrome,
                disabled: busy || blocked,
                onclick: move |_| on_apply.call(()),
                "Apply"
            }
        }
    }
}

#[component]
fn PlannedLinkRow(
    link: PlannedLink,
    free: String,
    busy: bool,
    on_decide: EventHandler<(String, LinkOverride)>,
) -> Element {
    let conflict = link.action == protocol::LinkAction::Conflict;
    let icon = if conflict { "text-danger" } else { "text-glyph" };
    let renamed = link.name.clone();
    let repointed = link.name.clone();
    let taken_by = link.existing_target.clone().unwrap_or_else(|| MISSING_LABEL.to_owned());
    let rename = LinkOverride {
        name: Some(free.clone()),
        repoint: false,
    };
    rsx! {
        div { class: ROW, "data-planned-link": "{link.name}",
            {glyph(icons::LINK, ICON_SIZE, icon)}
            span { class: "w-48 shrink-0 truncate font-mono text-xs text-ink", "{link.name}" }
            span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-faint", title: "{link.target}", "{link.target}" }
            if conflict {
                span { class: "shrink-0 truncate text-2xs text-danger", "taken by {taken_by}" }
                Button {
                    variant: Variant::Quiet,
                    disabled: busy,
                    onclick: move |_| on_decide.call((renamed.clone(), rename.clone())),
                    "Use {free}"
                }
                Button {
                    variant: Variant::Quiet,
                    disabled: busy,
                    onclick: move |_| on_decide.call((repointed.clone(), LinkOverride { name: None, repoint: true })),
                    "Repoint"
                }
            } else {
                span { class: "shrink-0 text-2xs text-ink-faint", "{link.action.label()}" }
            }
        }
    }
}

#[component]
fn PlannedRow(entry: PlannedSpec) -> Element {
    let linked = entry.link.is_some();
    let icon = if !linked {
        glyph(icons::WARNING_FILL, ICON_SIZE, "shrink-0 text-warn")
    } else if entry.replaces.is_none() {
        glyph(icons::ADD, ICON_SIZE, "shrink-0 text-glyph")
    } else {
        glyph(icons::FOLDER, ICON_SIZE, "shrink-0 text-glyph")
    };
    let tone = if linked { "text-ink" } else { "text-ink-dim" };
    rsx! {
        div {
            class: "flex min-h-row flex-col justify-center gap-0.5 border-b border-line px-gutter py-1",
            "data-planned": "{entry.declared}",
            "data-writes": "{writes(&entry)}",
            div { class: "flex min-w-0 items-center gap-2",
                {icon}
                span { class: "min-w-0 flex-1 truncate font-mono text-xs {tone}", title: "{entry.source}", "{entry.declared}" }
                if entry.duplicate {
                    span { class: "shrink-0 text-2xs text-ink-faint", "{DUPLICATE_LABEL}" }
                }
                if !linked {
                    span { class: "shrink-0 text-2xs text-warn", "{LEFT_ALONE}" }
                }
            }
            if let Some(replaces) = &entry.replaces {
                span { class: "truncate pl-6 font-mono text-2xs text-ink-faint", "was {replaces}" }
            }
            if let Some(error) = &entry.load_error {
                span { class: "truncate pl-6 text-2xs text-warn", "{error}" }
            }
        }
    }
}

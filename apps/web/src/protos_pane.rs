//! The proto manager: what this workspace declares, which shared links those go through, and a
//! review of what adding more would write. Port of `panes/ProtosPane.tsx`.
//!
//! Nothing is written until Apply: picking files or a folder asks the engine for a plan, the plan
//! is shown, and a link name already taken is decided here before Apply is allowed. The engine
//! does the planning and the writing; this pane only stages and shows.

use dioxus::prelude::*;
use protocol::{
    DeclaredSpec, DialogAsk, EngineCall, EngineError, IncludeDir, LinkOverride, LinkOverrides, PlannedLink,
    PlannedSpec, SpecHealth, SpecPlan, SpecState, SpecsView,
};

use crate::controls::{Banner, BannerPresence, BannerTone, Button, IconButton, Tier, Variant, tone_tag};
use crate::icons::{self, CARET_SIZE, ICON_SIZE, glyph};
use crate::model::protos::{
    CHECKING_LABEL, IN_WORKSPACE_LABEL, LINK_REASON, LinkState, MISSING_LABEL, OpenAt, SpecFlags, UNLINK_LABEL,
    UNLINKED_LABEL, compiles_label, free_name, health_for, health_tag, import_root_label, in_workspace_count,
    link_compiles, link_states, links_note, location_text, plan_blocked, planned_writes, spec_flags, taken_names,
    unlink_title, unlinked_count, used_by_label, writes,
};
use crate::model::response::Tone;
use crate::open_file::OpenFileButton;
use crate::session::{FailureSource, SessionStore};
use crate::workspace::WorkspaceStore;

const LOADING_HINT: &str = "Reading protos…";
const NO_SPECS_HINT: &str = "This workspace declares no protos yet.";
const NO_PLAN_HINT: &str = "Every proto picked is already declared.";
/// A file the plan keeps out: not on this machine, or with no folder its imports resolve from.
const LEFT_ALONE: &str = "left alone";
const LOCATE_LABEL: &str = "Locate…";
const REPOINT_LABEL: &str = "Repoint…";
const DUPLICATE_LABEL: &str = "already declared";
const HINT_CLASS: &str = "p-gutter text-xs text-ink-faint";
const SECTION_HEADING: &str = "sticky top-0 z-chrome flex h-row shrink-0 items-center border-b border-line bg-panel px-gutter text-2xs font-medium tracking-wide text-ink-faint uppercase";
const FOOTER: &str = "flex shrink-0 items-center gap-2 border-t border-line px-gutter py-1.5";
const ROW: &str = "flex h-row items-center gap-2 border-b border-line px-gutter hover:bg-hover";
const DETAIL: &str = "flex flex-col gap-2 border-b border-line px-gutter py-2";
const DETAIL_HEADING: &str = "text-2xs font-medium tracking-wide text-ink-faint uppercase";
const NO_USERS_HINT: &str = "No request reads this proto.";
const USE_LINKS_LABEL: &str = "Use a shared link instead";
const KEEP_RELATIVE_LABEL: &str = "Keep them in this workspace";
const LINK_LOCAL_LABEL: &str = "Put on shared links…";
const ADD_INCLUDE_DIR_LABEL: &str = "Add include dir…";
/// Why the section is there: a dir no declared proto's own tree reaches (record 090).
const INCLUDE_DIRS_TITLE: &str =
    "Declared in .postman/preman.yaml; tried after every proto's own tree, before the bundled google protos";
const NOT_ON_DISK_LABEL: &str = "not on disk";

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
    /// Protos in the workspace go on a link too: the opt-in of record 087.
    links: bool,
}

type Failure = (String, Vec<String>);

fn failure_of(error: EngineError) -> Failure {
    (error.message, error.details)
}

/// Asks for a plan and stages it; an empty one is an answer, not a review with nothing in it.
async fn plan(source: PlanSource, overrides: LinkOverrides, links: bool) -> Result<Option<Staged>, Failure> {
    let call = match &source {
        PlanSource::Files(files) => EngineCall::PlanSpecs {
            files: files.clone(),
            overrides: Some(overrides.clone()),
            links,
        },
        PlanSource::Conversion => EngineCall::PlanConversion {
            overrides: Some(overrides.clone()),
            links,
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
        links,
    }))
}

/// `declare` is staged for review as soon as it arrives, as if those files had been picked: the
/// method picker sends the proto a request reads but the workspace does not declare. `focus` is
/// the file of a declared one, whose row opens unfolded and in view.
#[component]
pub fn ProtosPane(
    #[props(default)] declare: Vec<String>,
    #[props(default)] focus: Option<String>,
    on_dismiss: EventHandler<()>,
) -> Element {
    let mut view = use_signal(|| None::<SpecsView>);
    let mut staged = use_signal(|| None::<Staged>);
    let mut failure = use_signal(|| None::<Failure>);
    let mut busy = use_signal(|| false);
    let mut nonce = use_signal(|| 0_u32);
    let session = use_context::<SessionStore>();
    // Health is asked apart from the list, so the rows paint before a cold compile finishes.
    // `fresh` compiles again rather than trusting the cache, which misses an edited import.
    let mut health = use_signal(|| None::<Vec<SpecHealth>>);
    let mut checks = use_signal(|| (0_u32, false));
    let workspace = use_context::<WorkspaceStore>();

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

    use_effect(move || {
        let (asked, fresh) = checks();
        spawn(async move {
            let answer = crate::bridge::engine::<Vec<SpecHealth>>(EngineCall::ProtoHealth { fresh }).await;
            if checks.peek().0 != asked {
                return;
            }
            match answer {
                Ok(answer) => health.set(Some(answer)),
                Err(error) => {
                    health.set(Some(Vec::new()));
                    failure.set(Some(failure_of(error)));
                }
            }
        });
    });
    let mut recheck = move |fresh: bool| {
        health.set(None);
        checks.with_mut(|(asked, again)| {
            *asked += 1;
            *again = fresh;
        });
    };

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
            recheck(false);
        }
        Err(error) => failure.set(Some(failure_of(error))),
    };

    use_effect(use_reactive!(|declare| {
        if declare.is_empty() {
            return;
        }
        spawn(async move {
            busy.set(true);
            stage(plan(PlanSource::Files(declare), LinkOverrides::new(), false).await);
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
        stage(plan(PlanSource::Files(files), LinkOverrides::new(), false).await);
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
            Ok(found) => stage(plan(PlanSource::Files(found), LinkOverrides::new(), false).await),
        }
        busy.set(false);
    };
    let convert = move |links: bool| async move {
        busy.set(true);
        stage(plan(PlanSource::Conversion, LinkOverrides::new(), links).await);
        busy.set(false);
    };
    // The opt-in: the same pick planned again with the workspace's own protos on a link, or
    // back off it. Overrides are keyed by derived link names, which change, so they start over.
    let toggle_links = move |_| async move {
        let Some(current) = staged.peek().clone() else {
            return;
        };
        busy.set(true);
        stage(plan(current.source, LinkOverrides::new(), !current.links).await);
        busy.set(false);
    };
    let decide = move |(name, decision): (String, LinkOverride)| async move {
        let Some(current) = staged.peek().clone() else {
            return;
        };
        let mut overrides = current.overrides.clone();
        overrides.insert(name, decision);
        busy.set(true);
        stage(plan(current.source, overrides, current.links).await);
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
        // The link moved under the same paths: compile again rather than trust the cache, so the
        // count on its row is what the specs through it do now (record 087).
        recheck(true);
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
    // An import root no declared proto's own tree reaches, declared in `.postman/preman.yaml`
    // (record 090). The picker opens where the workspace's checkout is.
    let add_include_dir = move |_| async move {
        let start_in = view
            .peek()
            .as_ref()
            .map(|view| view.own_checkout.clone().unwrap_or_else(|| view.root.clone()));
        let Ok(picked) = crate::bridge::dialog(&DialogAsk::IncludeDir { start_in }).await else {
            return;
        };
        let Some(dir) = picked.into_iter().next() else {
            return;
        };
        busy.set(true);
        write(crate::bridge::engine::<SpecsView>(EngineCall::AddIncludeDir { dir }).await);
        busy.set(false);
    };
    let remove_include_dir = move |dir: IncludeDir| async move {
        busy.set(true);
        let call = EngineCall::RemoveIncludeDir { declared: dir.declared };
        write(crate::bridge::engine::<SpecsView>(call).await);
        busy.set(false);
    };
    // A link made before record 087 into this checkout: declared relative again, and the requests
    // naming the file through the link point at it from their own folder. The link stays.
    let unlink_spec = move |spec: DeclaredSpec| async move {
        busy.set(true);
        let call = EngineCall::UnlinkSpec {
            declared: spec.declared,
        };
        write(crate::bridge::engine::<SpecsView>(call).await);
        busy.set(false);
    };

    let shown = view();
    let current = staged();
    let note = shown.as_ref().and_then(links_note);
    let unlinked = shown.as_ref().map(unlinked_count).unwrap_or_default();
    let local = shown.as_ref().map(in_workspace_count).unwrap_or_default();

    rsx! {
        div { id: "protos-pane", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "Protos" }
                if let Some(note) = note {
                    span { id: "protos-links-note", class: "truncate text-2xs text-ink-faint", title: "{note}", "{note}" }
                }
                div { class: "flex-1" }
                IconButton {
                    id: "protos-reload",
                    label: "Reload",
                    onclick: move |_| {
                        staged.set(None);
                        nonce += 1;
                        recheck(true);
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
                    Declared {
                        view,
                        health: health(),
                        busy: busy(),
                        focus: focus.clone(),
                        on_locate: locate,
                        on_drop: drop_spec,
                        on_unlink: unlink_spec,
                        on_remove_dir: remove_include_dir,
                        on_open: move |node_id: String| {
                            crate::session::open_node(workspace, &node_id);
                            on_dismiss.call(());
                        },
                    }
                    div { class: FOOTER,
                        Button { id: "protos-add-files", variant: Variant::Neutral, tier: Tier::Chrome, disabled: busy(), onclick: add_files, "Add protos…" }
                        Button { id: "protos-add-folder", variant: Variant::Neutral, tier: Tier::Chrome, disabled: busy(), onclick: add_folder, "Add a folder…" }
                        Button { id: "protos-add-include-dir", variant: Variant::Quiet, tier: Tier::Chrome, disabled: busy(), onclick: add_include_dir, "{ADD_INCLUDE_DIR_LABEL}" }
                        div { class: "flex-1" }
                        if unlinked > 0 {
                            Button { id: "protos-convert", variant: Variant::Neutral, tier: Tier::Chrome, disabled: busy(), onclick: move |_| convert(false), "Move {unlinked} onto links…" }
                        } else if local > 0 {
                            Button { id: "protos-link-local", variant: Variant::Quiet, tier: Tier::Chrome, disabled: busy(), onclick: move |_| convert(true), "{LINK_LOCAL_LABEL}" }
                        }
                    }
                },
                (Some(view), Some(staged_plan)) => rsx! {
                    Review {
                        plan: staged_plan.plan,
                        links: staged_plan.links,
                        toggles: matches!(staged_plan.source, PlanSource::Files(_)),
                        on_toggle_links: toggle_links,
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
    health: Option<Vec<SpecHealth>>,
    busy: bool,
    focus: Option<String>,
    on_locate: EventHandler<LinkState>,
    on_drop: EventHandler<DeclaredSpec>,
    on_unlink: EventHandler<DeclaredSpec>,
    on_remove_dir: EventHandler<IncludeDir>,
    on_open: EventHandler<String>,
) -> Element {
    let checked = health.is_some();
    let answers = health.unwrap_or_default();
    let links = link_states(&view);
    rsx! {
        div { id: "protos-declared", class: "min-h-0 flex-1 overflow-auto",
            if !links.is_empty() {
                {section("Links".to_owned())}
                for state in links {
                    LinkRow {
                        key: "{state.name}",
                        compiles: checked.then(|| link_compiles(&view, &answers, &state.name)),
                        state: state.clone(),
                        busy,
                        on_locate,
                    }
                }
            }
            {section(format!("Protos ({})", view.specs.len()))}
            if view.specs.is_empty() {
                p { class: HINT_CLASS, "{NO_SPECS_HINT}" }
            }
            for spec in view.specs.iter().cloned() {
                SpecRow {
                    key: "{spec.declared}",
                    health: health_for(&answers, &spec).cloned(),
                    flags: spec_flags(&view, &spec),
                    focused: focus.as_deref() == Some(spec.path.as_str()),
                    spec,
                    checked,
                    busy,
                    on_drop,
                    on_unlink,
                    on_open,
                }
            }
            if !view.include_dirs.is_empty() {
                div { title: INCLUDE_DIRS_TITLE, {section(format!("Include dirs ({})", view.include_dirs.len()))} }
                for dir in view.include_dirs.iter().cloned() {
                    IncludeDirRow { key: "{dir.declared}", dir, busy, on_remove: on_remove_dir }
                }
            }
        }
    }
}

/// A declared include dir: as written, and said plainly when this machine does not have it. A
/// missing one on a link is repaired from the Links section above, like a spec's.
#[component]
fn IncludeDirRow(dir: IncludeDir, busy: bool, on_remove: EventHandler<IncludeDir>) -> Element {
    let (icon, tone) = if dir.exists {
        ("text-glyph", "text-ink")
    } else {
        ("text-danger", "text-danger")
    };
    let label = format!("Remove {}", dir.declared);
    let removed = dir.clone();
    rsx! {
        div { class: ROW, "data-include-dir": "{dir.declared}", "data-exists": "{dir.exists}",
            {glyph(icons::FOLDER, ICON_SIZE, icon)}
            span { class: "min-w-0 flex-1 truncate font-mono text-xs {tone}", title: "{dir.path}", "{dir.declared}" }
            if !dir.exists {
                span { class: "shrink-0 text-2xs text-danger", "{NOT_ON_DISK_LABEL}" }
            }
            IconButton { label, disabled: busy, onclick: move |_| on_remove.call(removed.clone()), {glyph(icons::DELETE, ICON_SIZE, "")} }
        }
    }
}

#[component]
fn LinkRow(
    state: LinkState,
    compiles: Option<(usize, usize)>,
    busy: bool,
    on_locate: EventHandler<LinkState>,
) -> Element {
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
            if let Some((compiled, declared)) = compiles.filter(|(_, declared)| *declared > 0) {
                span { "data-link-compiles": "{compiled}/{declared}", class: "contents",
                    {tone_tag(&compiles_label(compiled, declared), if compiled == declared { Tone::Ok } else { Tone::Danger })}
                }
            }
            Button { variant, tier: Tier::Chrome, disabled: busy, onclick: move |_| on_locate.call(picked.clone()), "{label}" }
        }
    }
}

/// A declared spec: its health as a tag, who reads it, and a disclosure with the failure, the
/// requests and the import roots behind those.
#[component]
fn SpecRow(
    spec: DeclaredSpec,
    flags: SpecFlags,
    health: Option<SpecHealth>,
    checked: bool,
    busy: bool,
    #[props(default)] focused: bool,
    on_drop: EventHandler<DeclaredSpec>,
    on_unlink: EventHandler<DeclaredSpec>,
    on_open: EventHandler<String>,
) -> Element {
    // The proto chip's "Manage protos" opens the pane on this row: unfolded, once its health is in.
    let mut open = use_signal(|| focused);
    let broken = flags.missing || health.as_ref().is_some_and(|health| health.state != SpecState::Ok);
    let tone = if broken { "text-danger" } else { "text-ink" };
    let state = health.as_ref().map_or("", |health| match health.state {
        SpecState::Ok => "ok",
        SpecState::Failed => "failed",
        SpecState::Missing => "missing",
    });
    let caret = if open() {
        "shrink-0 text-glyph rotate-90"
    } else {
        "shrink-0 text-glyph"
    };
    let label = format!("Remove {}", spec.declared);
    let dropped = spec.clone();
    let unlinked = spec.clone();
    let row = if focused { "bg-selected" } else { "" };
    rsx! {
        div {
            "data-spec": "{spec.declared}",
            "data-state": "{state}",
            "data-focused": focused.then_some("true"),
            onmounted: move |event| {
                if let Some(element) = crate::dom::element_of(&event.data()).filter(|_| focused) {
                    let options = web_sys::ScrollIntoViewOptions::new();
                    options.set_block(web_sys::ScrollLogicalPosition::Nearest);
                    element.scroll_into_view_with_scroll_into_view_options(&options);
                }
            },
            div { class: "group {ROW} {row}",
                button {
                    class: "flex h-full min-w-0 flex-1 items-center gap-1 text-left",
                    "aria-expanded": "{open}",
                    "data-spec-toggle": "{spec.declared}",
                    disabled: health.is_none(),
                    onclick: move |_| open.toggle(),
                    {glyph(icons::CARET_RIGHT, CARET_SIZE, caret)}
                    span { class: "min-w-0 flex-1 truncate font-mono text-xs {tone}", title: "{spec.path}", "{spec.declared}" }
                }
                match (&health, checked) {
                    (Some(health), _) => {
                        let (text, tag) = health_tag(health);
                        let users = health.used_by.len();
                        rsx! {
                            span { "data-spec-health": "", class: "contents", {tone_tag(&text, tag)} }
                            span { class: "shrink-0 text-2xs text-ink-faint", "data-spec-used": "{users}", "{used_by_label(users)}" }
                        }
                    }
                    (None, false) => rsx! {
                        span { class: "shrink-0 text-2xs text-ink-faint", "{CHECKING_LABEL}" }
                    },
                    (None, true) if flags.missing => rsx! {
                        span { class: "shrink-0 text-2xs text-danger", "{MISSING_LABEL}" }
                    },
                    (None, true) => rsx! {},
                }
                if flags.unlinked {
                    span { class: "shrink-0 text-2xs text-warn", "data-spec-place": "unlinked", "{UNLINKED_LABEL}" }
                }
                if flags.in_workspace {
                    span { class: "shrink-0 text-2xs text-ok", "data-spec-place": "workspace", "{IN_WORKSPACE_LABEL}" }
                }
                if let Some(relative) = spec.relative.clone() {
                    span { class: "contents", title: "{unlink_title(&relative)}", "data-spec-unlink": "{spec.declared}",
                        Button {
                            variant: Variant::Quiet,
                            tier: Tier::Chrome,
                            disabled: busy,
                            onclick: move |_| on_unlink.call(unlinked.clone()),
                            "{UNLINK_LABEL}"
                        }
                    }
                }
                IconButton { label, disabled: busy, onclick: move |_| on_drop.call(dropped.clone()), {glyph(icons::DELETE, ICON_SIZE, "")} }
            }
            if open() {
                if let Some(health) = health.clone() {
                    SpecDetail { health, on_open }
                }
            }
        }
    }
}

#[component]
fn SpecDetail(health: SpecHealth, on_open: EventHandler<String>) -> Element {
    let roots = health.import_roots.len();
    rsx! {
        div { class: DETAIL, "data-spec-detail": "{health.spec}",
            if let Some(failure) = health.failure.clone() {
                div { class: "rounded-sm border border-danger/30 bg-danger/10 px-2 py-1.5 select-text", "data-spec-failure": "",
                    p { class: "font-mono text-xs break-words whitespace-pre-wrap text-danger", "{failure.message}" }
                    if let Some(at) = failure.location.as_ref() {
                        p { class: "mt-1 font-mono text-2xs text-ink-dim", "data-spec-location": "", "{location_text(at)}" }
                    }
                    for (at , line) in failure.details.iter().enumerate() {
                        p { key: "{at}", class: "font-mono text-2xs break-all whitespace-pre-wrap text-ink-dim", "{line}" }
                    }
                }
                if let Some(at) = failure.location.as_ref() {
                    div { class: "flex",
                        OpenFileButton { open: OpenAt::at(at) }
                    }
                }
            }
            div { class: "flex flex-col gap-0.5",
                span { class: DETAIL_HEADING, "Used by ({health.used_by.len()})" }
                if health.used_by.is_empty() {
                    span { class: "text-xs text-ink-faint", "{NO_USERS_HINT}" }
                }
                for user in health.used_by.iter().cloned() {
                    button {
                        key: "{user.node_id}",
                        class: "flex w-fit items-center gap-1.5 rounded-sm px-1 text-left text-xs text-ink hover:bg-hover",
                        "data-spec-user": "{user.node_id}",
                        onclick: move |_| on_open.call(user.node_id.clone()),
                        {glyph(icons::REQUEST, ICON_SIZE, "shrink-0 text-glyph")}
                        "{user.name}"
                    }
                }
            }
            div { class: "flex flex-col gap-0.5",
                span { class: DETAIL_HEADING, "Imports resolve from ({roots})" }
                ol { class: "flex flex-col font-mono text-2xs text-ink-dim select-text", "data-spec-roots": "",
                    for (at , root) in health.import_roots.iter().enumerate() {
                        li {
                            key: "{at}",
                            class: if root.missing { "truncate text-danger" } else { "truncate" },
                            title: "{root.path}",
                            "data-root-missing": root.missing.then_some("true"),
                            "{import_root_label(root)}"
                            if root.missing {
                                " — {NOT_ON_DISK_LABEL}"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Review(
    plan: SpecPlan,
    links: bool,
    // A conversion is the request for links; Cancel is how it stays relative.
    toggles: bool,
    on_toggle_links: EventHandler<()>,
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
    let local = plan.entries.iter().any(|entry| entry.in_workspace);
    let toggle = if !toggles {
        None
    } else if links {
        Some(KEEP_RELATIVE_LABEL)
    } else if local {
        Some(USE_LINKS_LABEL)
    } else {
        None
    };
    rsx! {
        div { id: "protos-review", class: "min-h-0 flex-1 overflow-auto",
            if !plan.links.is_empty() {
                {section("Links".to_owned())}
                p { id: "protos-link-reason", class: HINT_CLASS, "{LINK_REASON}" }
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
            if let Some(label) = toggle {
                span { class: "contents", "data-links": "{links}",
                    Button {
                        id: "protos-links-toggle",
                        variant: Variant::Quiet,
                        tier: Tier::Chrome,
                        disabled: busy,
                        onclick: move |_| on_toggle_links.call(()),
                        "{label}"
                    }
                }
            }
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
    let linked = entry.link.is_some() || entry.in_workspace;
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
            "data-loads": "{entry.load_error.is_none()}",
            div { class: "flex min-w-0 items-center gap-2",
                {icon}
                span { class: "min-w-0 flex-1 truncate font-mono text-xs {tone}", title: "{entry.source}", "{entry.declared}" }
                if entry.duplicate {
                    span { class: "shrink-0 text-2xs text-ink-faint", "{DUPLICATE_LABEL}" }
                }
                if entry.in_workspace {
                    span { class: "shrink-0", {tone_tag(IN_WORKSPACE_LABEL, Tone::Ok)} }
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

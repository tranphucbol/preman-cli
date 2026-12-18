//! `model/protos.ts`: what the protos pane works out before it draws. The links a workspace needs
//! are nowhere in the engine's answer, and the shared root is machine-wide, so getting this wrong
//! shows a reader either none of their problems or somebody else's repositories.

use std::collections::{BTreeSet, HashSet};

use protocol::{
    DeclaredSpec, FailureLocation, ImportRoot, LinkView, PlannedSpec, SchemaDescription, SchemaFailure, SchemaHealth,
    SpecHealth, SpecPlan, SpecState, SpecsView,
};

use crate::model::response::Tone;

const FIRST_SUFFIX: u32 = 2;
const OWN_CHECKOUT_VIA: &str = "own-checkout";
const FAILED_LABEL: &str = "failed";
const UNUSED_LABEL: &str = "unused";

pub const MISSING_LABEL: &str = "missing";
pub const CHECKING_LABEL: &str = "checking…";
/// The CLI's name for the bundled root (`preman-grpc`'s `BUNDLED_PROTOS`).
pub const BUNDLED_ROOT_LABEL: &str = "(bundled google protos)";
pub const UNLINKED_LABEL: &str = "not linked";
/// A spec declared relative to the workspace's own checkout: a clone resolves it the same way, so
/// there is nothing to link (record 087).
pub const IN_WORKSPACE_LABEL: &str = "in this workspace";
/// Why a plan puts a file on a link, shown when it does.
pub const LINK_REASON: &str =
    "Protos outside this workspace go through a shared link, so teammates' checkouts resolve the same path.";
pub const DANGLING_HINT: &str = "points at a directory that is not there";
pub const NOT_A_LINK_HINT: &str = "a real directory, not a link";
pub const OWN_CHECKOUT_LABEL: &str = "this workspace's own checkout";
/// A spec on a link whose file is in the workspace's own checkout, made before record 087: the
/// action that declares it relative again, as `preman protos unlink` does.
pub const UNLINK_LABEL: &str = "Unlink";

/// What Unlink writes, said before it is pressed: the link itself stays for other workspaces.
pub fn unlink_title(relative: &str) -> String {
    format!("Declare it as {relative}, and point the requests naming it through the link there too")
}

/// One shared link this workspace names, with what is wrong with it if anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkState {
    pub name: String,
    pub link: LinkView,
    pub detail: String,
    pub missing: bool,
}

/// One row per link the declared specs go through, sorted by name; links in the shared root that
/// this workspace does not name are somebody else's and are left out.
pub fn link_states(view: &SpecsView) -> Vec<LinkState> {
    let unresolved: HashSet<&str> = view.unresolved_links.iter().map(String::as_str).collect();
    let needed: BTreeSet<&str> = linked_names(view).collect();
    needed
        .into_iter()
        .map(|name| {
            let link = view.links.iter().find(|candidate| candidate.name == name);
            // Every spec under this name was read out of the workspace's own checkout, so there
            // is nothing here to repair, and still a name to show (ADR 042).
            let checkout = served_by_checkout(view, name)
                .then_some(view.own_checkout.as_deref())
                .flatten();
            LinkState {
                name: name.to_owned(),
                link: link.cloned().unwrap_or_else(|| LinkView {
                    name: name.to_owned(),
                    target: None,
                    resolves: false,
                }),
                detail: match checkout {
                    Some(checkout) => format!("{checkout}, {OWN_CHECKOUT_LABEL}"),
                    None => link_detail(link),
                },
                missing: checkout.is_none() && unresolved.contains(name),
            }
        })
        .collect()
}

/// Every link a declared spec or a declared include dir is reached through.
fn linked_names(view: &SpecsView) -> impl Iterator<Item = &str> {
    let specs = view.specs.iter().filter_map(|spec| spec.link.as_deref());
    specs.chain(view.include_dirs.iter().filter_map(|dir| dir.link.as_deref()))
}

fn served_by_checkout(view: &SpecsView, name: &str) -> bool {
    let mut specs = view
        .specs
        .iter()
        .filter(|spec| spec.link.as_deref() == Some(name))
        .peekable();
    specs.peek().is_some() && specs.all(|spec| spec.via == OWN_CHECKOUT_VIA)
}

fn link_detail(link: Option<&LinkView>) -> String {
    match link {
        None => MISSING_LABEL.to_owned(),
        Some(LinkView { target: None, .. }) => NOT_A_LINK_HINT.to_owned(),
        Some(LinkView {
            target: Some(target),
            resolves: true,
            ..
        }) => target.clone(),
        Some(LinkView {
            target: Some(target), ..
        }) => format!("{target} {DANGLING_HINT}"),
    }
}

/// The specs a conversion could move onto links.
/// Specs off a link and outside the workspace's own checkout: the ones a link would fix.
pub fn unlinked_count(view: &SpecsView) -> usize {
    view.specs
        .iter()
        .filter(|spec| spec.link.is_none() && !view.in_workspace(spec))
        .count()
}

/// Specs declared relative to the workspace: a link for them is a choice, never a fix.
pub fn in_workspace_count(view: &SpecsView) -> usize {
    view.specs.iter().filter(|spec| view.in_workspace(spec)).count()
}

/// One line on what the shared links are for, shown only when this workspace has some: a
/// workspace with none has no reason to read about them.
pub fn links_note(view: &SpecsView) -> Option<String> {
    let linked = linked_names(view).next().is_some();
    linked.then(|| {
        format!(
            "Links under {} resolve the same path on every machine.",
            view.shared_root
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecFlags {
    pub missing: bool,
    pub unlinked: bool,
    pub in_workspace: bool,
}

pub fn spec_flags(view: &SpecsView, spec: &DeclaredSpec) -> SpecFlags {
    let in_workspace = view.in_workspace(spec);
    SpecFlags {
        missing: !spec.exists,
        unlinked: spec.link.is_none() && !in_workspace,
        in_workspace,
    }
}

/// The health the engine reported for `spec`, matched on the path both answers resolve it to. A
/// declaration that is not a `.proto` has none.
pub fn health_for<'a>(health: &'a [SpecHealth], spec: &DeclaredSpec) -> Option<&'a SpecHealth> {
    health.iter().find(|candidate| candidate.spec == spec.path)
}

/// The tag a spec wears: its method count when it compiles, where it fails when it does not.
pub fn health_tag(health: &SpecHealth) -> (String, Tone) {
    match health.state {
        SpecState::Ok => (methods_label(health.methods), Tone::Ok),
        SpecState::Failed => (failed_label(health), Tone::Danger),
        SpecState::Missing => (MISSING_LABEL.to_owned(), Tone::Danger),
    }
}

pub fn methods_label(count: usize) -> String {
    if count == 1 {
        "1 method".to_owned()
    } else {
        format!("{count} methods")
    }
}

/// `failed · L:C` when the failure is in the spec itself; the file's name leads when it is in an
/// import, because that is the file the reader has to open.
fn failed_label(health: &SpecHealth) -> String {
    let Some(at) = health.failure.as_ref().and_then(|failure| failure.location.as_ref()) else {
        return FAILED_LABEL.to_owned();
    };
    let Some(place) = line_column(at) else {
        return FAILED_LABEL.to_owned();
    };
    if at.file == health.spec {
        format!("{FAILED_LABEL} · {place}")
    } else {
        format!("{FAILED_LABEL} · {}:{place}", file_name(&at.file))
    }
}

/// `L:C`, or `L` without a column; `None` without a line.
pub fn line_column(at: &FailureLocation) -> Option<String> {
    let line = at.line?;
    Some(match at.column {
        Some(column) => format!("{line}:{column}"),
        None => line.to_string(),
    })
}

/// A failure's place as an editor takes it: `file:line:column`.
pub fn location_text(at: &FailureLocation) -> String {
    match line_column(at) {
        Some(place) => format!("{}:{place}", at.file),
        None => at.file.clone(),
    }
}

/// A file a failure points at, and the place in it when the loader gave one: what the page asks
/// the shell to open (record 093).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenAt {
    pub file: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl OpenAt {
    /// The file, at its top.
    pub fn file(file: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            line: None,
            column: None,
        }
    }

    /// The file a location names, at its line and column. A column without a line is no place.
    pub fn at(at: &FailureLocation) -> Self {
        Self {
            file: at.file.clone(),
            line: at.line,
            column: at.line.and(at.column),
        }
    }

    /// `Open <file name> at L:C` when an editor will take the file there, and `Open <file name>`
    /// when it opens in its default app, at its top: the label promises only what the click does.
    pub fn label(&self, line_editor: bool) -> String {
        match self.place().filter(|_| line_editor) {
            Some(place) => format!("{OPEN_VERB} {} at {place}", file_name(&self.file)),
            None => format!("{OPEN_VERB} {}", file_name(&self.file)),
        }
    }

    /// Who opens the file, and where: the button's tooltip.
    pub fn hint(&self, line_editor: Option<&str>) -> String {
        match (line_editor, self.line, self.column) {
            (Some(editor), Some(line), Some(column)) => {
                format!("Opens {} in {editor} at line {line}, column {column}", self.file)
            }
            (Some(editor), Some(line), None) => format!("Opens {} in {editor} at line {line}", self.file),
            _ => format!("Opens {} in its default app", self.file),
        }
    }

    fn place(&self) -> Option<String> {
        let line = self.line?;
        Some(match self.column {
            Some(column) => format!("{line}:{column}"),
            None => line.to_string(),
        })
    }
}

const OPEN_VERB: &str = "Open";

/// How many requests read the spec, short enough for the row.
pub fn used_by_label(count: usize) -> String {
    if count == 0 {
        UNUSED_LABEL.to_owned()
    } else {
        format!("used by {count}")
    }
}

/// An import root as the CLI prints it: the bundled google protos by name, since their path is
/// wherever this install happens to live.
pub fn import_root_label(root: &ImportRoot) -> &str {
    if root.bundled { BUNDLED_ROOT_LABEL } else { &root.path }
}

/// What applying the plan changes in `resources.yaml`.
pub fn planned_writes(plan: &SpecPlan) -> usize {
    plan.entries.iter().filter(|entry| writes(entry)).count()
}

/// How many of the specs declared through `link` compiled, of how many: what linking it bought.
pub fn link_compiles(view: &SpecsView, health: &[SpecHealth], link: &str) -> (usize, usize) {
    let through: Vec<&DeclaredSpec> = view
        .specs
        .iter()
        .filter(|spec| spec.link.as_deref() == Some(link))
        .collect();
    let compiled = through
        .iter()
        .filter(|spec| health_for(health, spec).is_some_and(|answer| answer.state == SpecState::Ok))
        .count();
    (compiled, through.len())
}

pub fn compiles_label(compiled: usize, declared: usize) -> String {
    format!("{compiled} of {declared} compile")
}

/// A duplicate changes nothing, and a spec with no link outside the workspace is not on this
/// machine, or no link could be found for it.
pub fn writes(entry: &PlannedSpec) -> bool {
    !entry.duplicate && (entry.link.is_some() || entry.in_workspace)
}

pub fn plan_blocked(plan: &SpecPlan) -> bool {
    !plan.conflicts.is_empty()
}

pub fn taken_names(links: &[LinkView]) -> HashSet<String> {
    links.iter().map(|link| link.name.clone()).collect()
}

/// `base-2`, or the first suffix after it nobody holds.
pub fn free_name(base: &str, taken: &HashSet<String>) -> String {
    (FIRST_SUFFIX..)
        .map(|suffix| format!("{base}-{suffix}"))
        .find(|name| !taken.contains(name))
        .unwrap_or_else(|| base.to_owned())
}

pub const DESCRIPTOR_ONLY_LABEL: &str = "descriptor only";
pub const NO_PROTO_LABEL: &str = "choose a proto";
const MISSING_SUFFIX: &str = "missing";
const BROKEN_SUFFIX: &str = "does not load";
const CHIP_SEPARATOR: &str = " · ";
const DESCRIPTOR_HEADING: &str = "methodDescriptor";
const NO_PROTO_HEADING: &str = "No proto file";

/// The dot a request's proto chip wears: a broken file Send can still work around with the
/// embedded descriptor warns rather than alarms, because Send still goes out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipTone {
    Ok,
    Warn,
    Danger,
    /// No schema at all: a glyph, not a dot, since there is no file whose health it could be.
    Unset,
}

impl ChipTone {
    /// What `data-health` says, so a spec reads the state rather than a colour.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Danger => "danger",
            Self::Unset => "none",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipFace {
    pub text: String,
    pub tone: ChipTone,
}

/// The last segment of a path either separator wrote.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// What the chip says in the method bar: the file's name and, when it is not usable, why in as
/// few words as fit there; the popover says the rest.
pub fn chip_face(description: &SchemaDescription) -> ChipFace {
    let named = description
        .label
        .as_deref()
        .or(description.location.as_deref())
        .map(file_name)
        .unwrap_or_default();
    let unusable = if description.fallback {
        ChipTone::Warn
    } else {
        ChipTone::Danger
    };
    match description.health {
        SchemaHealth::Ok => ChipFace {
            text: named.to_owned(),
            tone: ChipTone::Ok,
        },
        SchemaHealth::Descriptor => ChipFace {
            text: DESCRIPTOR_ONLY_LABEL.to_owned(),
            tone: ChipTone::Warn,
        },
        SchemaHealth::None => ChipFace {
            text: NO_PROTO_LABEL.to_owned(),
            tone: ChipTone::Unset,
        },
        SchemaHealth::Missing => ChipFace {
            text: format!("{named}{CHIP_SEPARATOR}{MISSING_SUFFIX}"),
            tone: unusable,
        },
        SchemaHealth::Broken => {
            let line = description
                .failure
                .as_ref()
                .and_then(|failure| failure.location.as_ref())
                .and_then(|location| location.line);
            let why = line.map_or_else(|| BROKEN_SUFFIX.to_owned(), |line| format!("line {line}"));
            ChipFace {
                text: format!("{named}{CHIP_SEPARATOR}{why}"),
                tone: unusable,
            }
        }
    }
}

/// `echo.proto · 2 methods`, the popover's heading.
pub fn chip_heading(description: &SchemaDescription) -> String {
    let named = match description.health {
        SchemaHealth::Descriptor => DESCRIPTOR_HEADING,
        SchemaHealth::None => return NO_PROTO_HEADING.to_owned(),
        _ => description
            .label
            .as_deref()
            .or(description.location.as_deref())
            .map(file_name)
            .unwrap_or_default(),
    };
    // A file that does not load has no methods of its own to count; with a fallback the count is
    // the descriptor's, which is what Send would use.
    let failed = matches!(description.health, SchemaHealth::Missing | SchemaHealth::Broken);
    if failed && !description.fallback {
        return named.to_owned();
    }
    format!("{named}{CHIP_SEPARATOR}{}", methods_label(description.methods.len()))
}

/// Where a failure points, as `line 4, column 9` of the file it names.
pub fn failure_place(failure: &SchemaFailure) -> Option<String> {
    let location = failure.location.as_ref()?;
    let mut place = file_name(&location.file).to_owned();
    if let Some(line) = location.line {
        place.push_str(&format!(", line {line}"));
        if let Some(column) = location.column {
            place.push_str(&format!(", column {column}"));
        }
    }
    Some(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARED: &str = "/Users/Shared/postman-protos";
    const CHECKOUT: &str = "/Users/bob/work/refund-core";

    fn spec(declared: &str) -> DeclaredSpec {
        DeclaredSpec {
            declared: declared.to_owned(),
            path: declared.to_owned(),
            exists: true,
            link: None,
            via: "link".to_owned(),
            relative: None,
        }
    }

    fn shared(name: &str, rest: &str) -> DeclaredSpec {
        DeclaredSpec {
            link: Some(name.to_owned()),
            ..spec(&format!("{SHARED}/{name}/{rest}"))
        }
    }

    fn from_checkout(name: &str, rest: &str) -> DeclaredSpec {
        DeclaredSpec {
            path: format!("{CHECKOUT}/{rest}"),
            via: OWN_CHECKOUT_VIA.to_owned(),
            ..shared(name, rest)
        }
    }

    fn link(name: &str, target: Option<&str>, resolves: bool) -> LinkView {
        LinkView {
            name: name.to_owned(),
            target: target.map(str::to_owned),
            resolves,
        }
    }

    fn health(spec: &str, state: SpecState, at: Option<FailureLocation>) -> SpecHealth {
        SpecHealth {
            spec: spec.to_owned(),
            state,
            methods: 2,
            failure: at.map(|location| SchemaFailure {
                message: format!("failed to load {spec}: line 4, column 22: expected a field"),
                details: Vec::new(),
                location: Some(location),
                suggestion: None,
            }),
            import_roots: Vec::new(),
            used_by: Vec::new(),
        }
    }

    fn at(file: &str, line: Option<u32>, column: Option<u32>) -> FailureLocation {
        FailureLocation {
            file: file.to_owned(),
            line,
            column,
            excerpt: None,
        }
    }

    #[test]
    fn given_a_location_and_a_line_editor_when_the_open_label_is_read_then_it_names_the_place() {
        let open = OpenAt::at(&at("/ws/src/echo.proto", Some(4), Some(9)));
        assert_eq!(open.label(true), "Open echo.proto at 4:9");
        assert_eq!(
            open.hint(Some("VS Code")),
            "Opens /ws/src/echo.proto in VS Code at line 4, column 9"
        );
    }

    #[test]
    fn given_no_line_editor_when_the_open_label_is_read_then_it_promises_no_place() {
        let open = OpenAt::at(&at("/ws/src/echo.proto", Some(4), Some(9)));
        assert_eq!(open.label(false), "Open echo.proto");
        assert_eq!(open.hint(None), "Opens /ws/src/echo.proto in its default app");
    }

    #[test]
    fn given_a_line_without_a_column_when_opened_then_the_line_alone_is_the_place() {
        let open = OpenAt::at(&at("/ws/echo.proto", Some(4), None));
        assert_eq!(open.label(true), "Open echo.proto at 4");
        assert_eq!(open.hint(Some("Zed")), "Opens /ws/echo.proto in Zed at line 4");
    }

    #[test]
    fn given_a_column_without_a_line_when_opened_then_there_is_no_place() {
        let open = OpenAt::at(&at("/ws/echo.proto", None, Some(9)));
        assert_eq!((open.line, open.column), (None, None));
        assert_eq!(open.label(true), "Open echo.proto");
        assert_eq!(open.hint(Some("Zed")), "Opens /ws/echo.proto in its default app");
    }

    #[test]
    fn given_a_compiling_spec_when_tagged_then_it_counts_its_methods() {
        assert_eq!(
            health_tag(&health("/p/a.proto", SpecState::Ok, None)),
            ("2 methods".to_owned(), Tone::Ok)
        );
        assert_eq!(methods_label(1), "1 method");
        assert_eq!(methods_label(0), "0 methods");
    }

    #[test]
    fn given_a_failure_in_the_spec_itself_when_tagged_then_it_reads_line_and_column() {
        let failed = health(
            "/p/a.proto",
            SpecState::Failed,
            Some(at("/p/a.proto", Some(4), Some(22))),
        );
        assert_eq!(health_tag(&failed), ("failed · 4:22".to_owned(), Tone::Danger));
    }

    #[test]
    fn given_a_failure_in_an_import_when_tagged_then_the_import_is_named() {
        let failed = health(
            "/p/a.proto",
            SpecState::Failed,
            Some(at("/p/sub/common.proto", Some(5), Some(3))),
        );
        assert_eq!(health_tag(&failed).0, "failed · common.proto:5:3");
    }

    #[test]
    fn given_a_failure_with_no_line_when_tagged_then_it_only_says_failed() {
        let failed = health("/p/a.proto", SpecState::Failed, Some(at("/p/a.proto", None, None)));
        assert_eq!(health_tag(&failed).0, "failed");
        assert_eq!(location_text(&at("/p/a.proto", None, None)), "/p/a.proto");
        assert_eq!(location_text(&at("/p/a.proto", Some(4), None)), "/p/a.proto:4");
        assert_eq!(location_text(&at("/p/a.proto", Some(4), Some(22))), "/p/a.proto:4:22");
    }

    #[test]
    fn given_a_missing_spec_when_tagged_then_it_reads_missing() {
        assert_eq!(
            health_tag(&health("/p/a.proto", SpecState::Missing, None)),
            (MISSING_LABEL.to_owned(), Tone::Danger)
        );
    }

    #[test]
    fn given_health_for_other_paths_when_matched_then_only_the_spec_path_answers() {
        let answers = vec![
            health("/p/b.proto", SpecState::Ok, None),
            health("/p/a.proto", SpecState::Missing, None),
        ];
        assert_eq!(
            health_for(&answers, &spec("/p/a.proto")).map(|found| found.state),
            Some(SpecState::Missing)
        );
        assert!(health_for(&answers, &spec("/p/c.proto")).is_none());
    }

    #[test]
    fn given_users_and_roots_when_labelled_then_unused_and_bundled_read_by_name() {
        assert_eq!(used_by_label(0), "unused");
        assert_eq!(used_by_label(3), "used by 3");
        let bundled = ImportRoot {
            path: "/opt/preman/protos".to_owned(),
            bundled: true,
            missing: false,
        };
        let own = ImportRoot {
            path: "/ws/src/main/proto".to_owned(),
            bundled: false,
            missing: false,
        };
        assert_eq!(import_root_label(&bundled), BUNDLED_ROOT_LABEL);
        assert_eq!(import_root_label(&own), "/ws/src/main/proto");
    }

    fn view(specs: Vec<DeclaredSpec>, links: Vec<LinkView>, unresolved: &[&str], own: Option<&str>) -> SpecsView {
        SpecsView {
            root: "/ws".to_owned(),
            resources_path: "/ws/.postman/resources.yaml".to_owned(),
            shared_root: SHARED.to_owned(),
            specs,
            links,
            unresolved_links: unresolved.iter().map(|name| (*name).to_owned()).collect(),
            own_checkout: own.map(str::to_owned),
            include_dirs: Vec::new(),
        }
    }

    fn planned(declared: &str, link: Option<&str>, duplicate: bool) -> PlannedSpec {
        PlannedSpec {
            source: declared.to_owned(),
            declared: declared.to_owned(),
            link: link.map(str::to_owned),
            replaces: None,
            duplicate,
            load_error: None,
            in_workspace: false,
        }
    }

    fn plan(entries: Vec<PlannedSpec>, conflicts: &[&str]) -> SpecPlan {
        SpecPlan {
            shared_root: SHARED.to_owned(),
            links: Vec::new(),
            entries,
            conflicts: conflicts.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    /// A workspace none of the test specs' paths are in.
    fn outside_view() -> SpecsView {
        view(vec![], vec![], &[], None)
    }

    fn first(view: &SpecsView) -> LinkState {
        link_states(view).remove(0)
    }

    #[test]
    fn given_many_specs_through_one_link_when_deriving_links_then_one_row_per_repository() {
        let states = link_states(&view(
            vec![
                shared("refund-core", "api/a.proto"),
                shared("refund-core", "api/b.proto"),
                shared("zas-spec", "api/c.proto"),
            ],
            vec![],
            &[],
            None,
        ));
        let names: Vec<_> = states.iter().map(|state| state.name.as_str()).collect();
        assert_eq!(names, ["refund-core", "zas-spec"]);
    }

    #[test]
    fn given_links_this_workspace_does_not_name_when_deriving_links_then_they_are_not_shown() {
        let states = link_states(&view(
            vec![shared("refund-core", "api/a.proto")],
            vec![
                link("refund-core", Some("/repos/refund-core"), true),
                link("someone-else", Some("/repos/other"), true),
            ],
            &[],
            None,
        ));
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].name, "refund-core");
    }

    #[test]
    fn given_an_include_dir_on_an_absent_link_when_deriving_links_then_it_has_a_row_to_locate_and_a_note() {
        let mut only_dirs = view(vec![], vec![], &["vendor-protos"], None);
        only_dirs.include_dirs = vec![protocol::IncludeDir {
            declared: format!("{SHARED}/vendor-protos/proto"),
            path: format!("{SHARED}/vendor-protos/proto"),
            exists: false,
            link: Some("vendor-protos".to_owned()),
        }];
        let state = first(&only_dirs);
        assert_eq!(state.name, "vendor-protos");
        assert!(state.missing);
        assert!(links_note(&only_dirs).is_some());
    }

    #[test]
    fn given_an_absent_link_when_deriving_links_then_it_is_missing_and_still_carries_something_to_locate() {
        let state = first(&view(
            vec![shared("zas-spec", "api/c.proto")],
            vec![],
            &["zas-spec"],
            None,
        ));
        assert!(state.missing);
        assert_eq!(state.detail, MISSING_LABEL);
        assert_eq!(state.link, link("zas-spec", None, false));
    }

    #[test]
    fn given_a_link_pointing_at_nothing_when_deriving_links_then_the_target_is_named_beside_the_complaint() {
        let state = first(&view(
            vec![shared("zas-spec", "api/c.proto")],
            vec![link("zas-spec", Some("/gone/zas-spec"), false)],
            &["zas-spec"],
            None,
        ));
        assert_eq!(state.detail, format!("/gone/zas-spec {DANGLING_HINT}"));
    }

    #[test]
    fn given_a_real_directory_where_a_link_should_be_when_deriving_links_then_it_says_so() {
        let state = first(&view(
            vec![shared("zas-spec", "api/c.proto")],
            vec![link("zas-spec", None, true)],
            &[],
            None,
        ));
        assert_eq!(state.detail, NOT_A_LINK_HINT);
    }

    #[test]
    fn given_a_healthy_link_when_deriving_links_then_the_detail_is_just_where_it_points() {
        let state = first(&view(
            vec![shared("refund-core", "api/a.proto")],
            vec![link("refund-core", Some("/repos/refund-core"), true)],
            &[],
            None,
        ));
        assert!(!state.missing);
        assert_eq!(state.detail, "/repos/refund-core");
    }

    #[test]
    fn given_every_spec_from_the_own_checkout_when_deriving_then_not_missing_and_the_checkout_is_named() {
        let state = first(&view(
            vec![
                from_checkout("refund-core", "api/a.proto"),
                from_checkout("refund-core", "api/b.proto"),
            ],
            vec![],
            &["refund-core"],
            Some(CHECKOUT),
        ));
        assert!(!state.missing);
        assert_eq!(state.name, "refund-core");
        assert_eq!(state.detail, format!("{CHECKOUT}, {OWN_CHECKOUT_LABEL}"));
    }

    #[test]
    fn given_a_link_holding_the_specs_too_when_deriving_then_the_row_reads_as_it_always_did() {
        let both = DeclaredSpec {
            via: "both".to_owned(),
            ..from_checkout("refund-core", "api/a.proto")
        };
        let state = first(&view(
            vec![both],
            vec![link("refund-core", Some(CHECKOUT), true)],
            &[],
            Some(CHECKOUT),
        ));
        assert_eq!(state.detail, CHECKOUT);
        assert!(!state.missing);
    }

    #[test]
    fn given_some_specs_from_the_checkout_and_some_not_when_deriving_then_the_link_is_still_missing() {
        let gone = DeclaredSpec {
            exists: false,
            ..shared("refund-core", "api/gone.proto")
        };
        let state = first(&view(
            vec![from_checkout("refund-core", "api/a.proto"), gone],
            vec![],
            &["refund-core"],
            Some(CHECKOUT),
        ));
        assert!(state.missing);
        assert_eq!(state.detail, MISSING_LABEL);
    }

    #[test]
    fn given_specs_on_and_off_links_when_counting_then_only_the_unlinked_ones_are_offered() {
        let specs = vec![
            shared("refund-core", "api/a.proto"),
            spec("../api/b.proto"),
            spec("/repos/c.proto"),
        ];
        assert_eq!(unlinked_count(&view(specs, vec![], &[], None)), 2);
    }

    #[test]
    fn given_a_spec_in_the_workspace_when_counting_then_it_is_in_the_workspace_and_not_offered_a_link() {
        let local = DeclaredSpec {
            path: "/ws/src/main/proto/a.proto".to_owned(),
            ..spec("../src/main/proto/a.proto")
        };
        let outside = spec("/repos/c.proto");
        let shown = view(vec![local.clone(), outside.clone()], vec![], &[], None);
        assert_eq!(unlinked_count(&shown), 1);
        assert_eq!(in_workspace_count(&shown), 1);
        assert_eq!(
            spec_flags(&shown, &local),
            SpecFlags {
                missing: false,
                unlinked: false,
                in_workspace: true
            }
        );
        assert!(spec_flags(&shown, &outside).unlinked);
    }

    #[test]
    fn given_a_workspace_inside_a_repository_when_counting_then_the_repository_is_the_workspace() {
        let sibling = DeclaredSpec {
            path: format!("{CHECKOUT}/proto/a.proto"),
            ..spec("../../proto/a.proto")
        };
        let shown = view(vec![sibling], vec![], &[], Some(CHECKOUT));
        assert_eq!(in_workspace_count(&shown), 1);
        assert_eq!(unlinked_count(&shown), 0);
    }

    #[test]
    fn given_specs_with_and_without_links_when_noting_then_the_shared_root_is_explained_only_with_links() {
        let local = DeclaredSpec {
            path: "/ws/a.proto".to_owned(),
            ..spec("../a.proto")
        };
        assert_eq!(links_note(&view(vec![local.clone()], vec![], &[], None)), None);
        let note = links_note(&view(vec![local, shared("r", "a.proto")], vec![], &[], None));
        assert!(note.is_some_and(|note| note.contains(SHARED)));
    }

    #[test]
    fn given_a_converted_spec_whose_link_nobody_made_when_flagging_then_it_is_missing_and_linked() {
        let linked = shared("zas-spec", "api/c.proto");
        assert_eq!(
            spec_flags(&outside_view(), &linked),
            SpecFlags {
                missing: false,
                unlinked: false,
                in_workspace: false
            }
        );
        let gone = DeclaredSpec {
            exists: false,
            ..linked
        };
        assert_eq!(
            spec_flags(&outside_view(), &gone),
            SpecFlags {
                missing: true,
                unlinked: false,
                in_workspace: false
            }
        );
        let loose = DeclaredSpec {
            exists: false,
            ..spec("../api/b.proto")
        };
        assert_eq!(
            spec_flags(&outside_view(), &loose),
            SpecFlags {
                missing: true,
                unlinked: true,
                in_workspace: false
            }
        );
    }

    #[test]
    fn given_duplicates_and_specs_not_on_this_machine_when_counting_writes_then_only_real_changes_count() {
        let staged = plan(
            vec![
                planned("/s/r/a.proto", Some("r"), false),
                planned("/s/r/b.proto", Some("r"), true),
                planned("/Users/nobody/b.proto", None, false),
                PlannedSpec {
                    in_workspace: true,
                    ..planned("../proto/c.proto", None, false)
                },
            ],
            &[],
        );
        assert_eq!(planned_writes(&staged), 2);
        assert!(!writes(&staged.entries[2]));
        assert!(writes(&staged.entries[3]));
    }

    #[test]
    fn given_a_conflict_when_reviewing_then_apply_is_blocked_until_it_is_decided() {
        assert!(plan_blocked(&plan(vec![], &["acquiring-core"])));
        assert!(!plan_blocked(&plan(vec![], &[])));
    }

    #[test]
    fn given_taken_names_when_offering_another_then_it_starts_at_two_and_walks_past_held_ones() {
        let one = taken_names(&[link("acquiring-core", Some("/repos/one"), true)]);
        assert_eq!(free_name("acquiring-core", &one), "acquiring-core-2");
        let held = taken_names(&[
            link("acquiring-core", Some("/a"), true),
            link("acquiring-core-2", Some("/b"), true),
            link("acquiring-core-3", Some("/c"), true),
        ]);
        assert_eq!(free_name("acquiring-core", &held), "acquiring-core-4");
        assert_eq!(free_name("acquiring-core", &HashSet::new()), "acquiring-core-2");
    }

    fn described(health: SchemaHealth) -> SchemaDescription {
        SchemaDescription {
            health,
            location: Some("../../../src/main/proto/echo/echo.proto".to_owned()),
            file: Some("/ws/src/main/proto/echo/echo.proto".to_owned()),
            label: Some("src/main/proto/echo/echo.proto".to_owned()),
            declared: true,
            fallback: false,
            methods: vec![
                "test.echo.EchoService.Echo".to_owned(),
                "test.echo.EchoService.Ping".to_owned(),
            ],
            request_streams: Vec::new(),
            failure: None,
        }
    }

    fn failing_at(line: Option<u32>) -> SchemaFailure {
        SchemaFailure {
            message: "failed to load echo.proto".to_owned(),
            details: Vec::new(),
            location: Some(protocol::FailureLocation {
                file: "/ws/src/main/proto/echo/echo.proto".to_owned(),
                line,
                column: line.map(|_| 9),
                excerpt: None,
            }),
            suggestion: None,
        }
    }

    #[test]
    fn given_a_loading_proto_when_faced_then_the_chip_names_the_file_with_an_ok_dot() {
        let face = chip_face(&described(SchemaHealth::Ok));
        assert_eq!(face.text, "echo.proto");
        assert_eq!(face.tone, ChipTone::Ok);
        assert_eq!(chip_heading(&described(SchemaHealth::Ok)), "echo.proto · 2 methods");
    }

    #[test]
    fn given_a_broken_proto_when_faced_then_the_chip_says_the_line_and_the_popover_the_column() {
        let broken = SchemaDescription {
            failure: Some(failing_at(Some(4))),
            ..described(SchemaHealth::Broken)
        };
        assert_eq!(
            chip_face(&broken),
            ChipFace {
                text: "echo.proto · line 4".to_owned(),
                tone: ChipTone::Danger,
            }
        );
        assert_eq!(
            failure_place(broken.failure.as_ref().unwrap()).as_deref(),
            Some("echo.proto, line 4, column 9")
        );
        let unplaced = SchemaDescription {
            failure: Some(failing_at(None)),
            ..described(SchemaHealth::Broken)
        };
        assert_eq!(chip_face(&unplaced).text, "echo.proto · does not load");
    }

    #[test]
    fn given_a_missing_proto_when_a_descriptor_backs_it_then_the_dot_warns_rather_than_alarms() {
        let missing = described(SchemaHealth::Missing);
        assert_eq!(chip_face(&missing).text, "echo.proto · missing");
        assert_eq!(chip_face(&missing).tone, ChipTone::Danger);
        let backed = SchemaDescription {
            fallback: true,
            ..missing
        };
        assert_eq!(chip_face(&backed).tone, ChipTone::Warn);
        assert_eq!(chip_heading(&missing_alone()), "echo.proto");
        assert_eq!(chip_heading(&backed), "echo.proto · 2 methods");
    }

    fn missing_alone() -> SchemaDescription {
        SchemaDescription {
            methods: Vec::new(),
            ..described(SchemaHealth::Missing)
        }
    }

    #[test]
    fn given_no_proto_when_faced_then_the_chip_says_what_there_is_instead() {
        let descriptor = SchemaDescription {
            location: None,
            file: None,
            label: None,
            methods: vec!["pe.aev2.ExchangeService.Exchange".to_owned()],
            ..described(SchemaHealth::Descriptor)
        };
        assert_eq!(chip_face(&descriptor).text, DESCRIPTOR_ONLY_LABEL);
        assert_eq!(chip_face(&descriptor).tone, ChipTone::Warn);
        assert_eq!(chip_heading(&descriptor), "methodDescriptor · 1 method");
        let none = SchemaDescription {
            methods: Vec::new(),
            ..descriptor
        };
        let none = SchemaDescription {
            health: SchemaHealth::None,
            ..none
        };
        assert_eq!(chip_face(&none).text, NO_PROTO_LABEL);
        assert_eq!(chip_face(&none).tone.name(), "none");
        assert_eq!(chip_heading(&none), "No proto file");
    }

    #[test]
    fn given_either_separator_when_naming_a_file_then_the_last_segment_is_its_name() {
        assert_eq!(file_name("a/b/echo.proto"), "echo.proto");
        assert_eq!(file_name("C:\\protos\\echo.proto"), "echo.proto");
        assert_eq!(file_name("echo.proto"), "echo.proto");
    }
}

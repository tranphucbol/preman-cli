//! Port of `api/specs.ts`: declaring `.proto` specs, and the shared links that make those
//! declarations portable (repo ADRs 038 and 042).
//!
//! Every function that reads the shared root has an `_in` twin taking it explicitly; the plain
//! one reads `PREMAN_SHARED_PROTO_ROOT` as the TypeScript does. The twins exist so a caller (and
//! a test) can pick the root without mutating the process environment.
//!
//! `resources.yaml` is written with `preman_yaml::edit_in::set_in`, which splices the specs
//! list into the text where the TypeScript re-prints the document (ADR-013): byte-identical
//! whenever the `yaml` package's round trip leaves the rest alone, which on a file it wrote
//! itself it does.

use indexmap::{IndexMap, IndexSet};
use preman_errors::PremanError;
use preman_workspace::atomic::{with_bundled_proto_root, write_file_atomic};
use preman_workspace::collections::list_requests;
use preman_workspace::discover::{Workspace, require_workspace};
use preman_workspace::links::{
    SharedLink, declared_shared_path, link_name_for, link_name_for_repo, list_shared_links,
    read_shared_link, repo_root_for, resolve_shared_path, shared_proto_root, write_shared_link,
};
use preman_workspace::path;
use preman_workspace::request_file::{Protocol, parse_request_file};
use preman_workspace::resources::{
    SpecVia, derive_include_dirs, load_resources_in, resolve_declared_spec,
};

use crate::include_dirs::include_dir_views;
use preman_workspace::text::{code_unit_compare, exists, read_utf8};
use preman_yaml::Value;
use preman_yaml::edit_in::{Step, set_in};
use preman_yaml::parse::{Mode, parse};
use serde::{Deserialize, Serialize, Serializer};

/// Path separator used inside resources.yaml, which is a committed file and so is posix.
const LOCATION_SEPARATOR: &str = "/";
/// Where the specs list lives in `resources.yaml`.
const SPECS_PATH: [&str; 2] = ["localResources", "specs"];
/// Directories a folder walk never descends into; none of them hold protos worth declaring.
const SKIPPED_DIRECTORIES: [&str; 6] =
    [".git", "node_modules", "vendor", "target", "dist", "build"];
pub const PROTO_EXTENSION: &str = ".proto";
/// Where a gRPC request names its proto.
const SCHEMA_LOCATION_PATH: [&str; 2] = ["schema", "location"];
/// A location a variable decides is not one unlinking can read.
const TEMPLATE_OPEN: &str = "{{";
pub const NOTHING_LINKED: &str =
    "no proto in this workspace is named through a shared link into its own checkout";

fn via_name<S: Serializer>(via: &SpecVia, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(via.name())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeclaredSpec {
    /// Exactly as written in `resources.yaml`.
    pub declared: String,
    /// Where that resolves on this machine.
    pub path: String,
    pub exists: bool,
    /// The shared link it is reached through, when it is on one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Which root answered: the link, the checkout the workspace itself is in, or both.
    #[serde(serialize_with = "via_name")]
    pub via: SpecVia,
    /// What the declaration becomes without its link: set only for a spec on a link whose file
    /// is in the workspace's own checkout, which record 087 would have declared relative.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relative: Option<String>,
}

/// An include dir `.postman/preman.yaml` declares (record 090).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IncludeDir {
    /// Exactly as written in `preman.yaml`.
    pub declared: String,
    /// Where that resolves on this machine.
    pub path: String,
    pub exists: bool,
    /// The shared link it is reached through, when it is on one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// `SharedLink` as the TypeScript serialises it: `target` absent for a real directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LinkView {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub resolves: bool,
}

impl From<SharedLink> for LinkView {
    fn from(link: SharedLink) -> Self {
        LinkView {
            name: link.name,
            target: link.target,
            resolves: link.resolves,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecsView {
    pub root: String,
    /// Where the declarations live, even when the file has yet to be created.
    pub resources_path: String,
    pub shared_root: String,
    pub specs: Vec<DeclaredSpec>,
    /// Everything currently linked here, whether this workspace uses it or not.
    pub links: Vec<LinkView>,
    /// Link names this workspace's specs need that are missing or dangling on this machine.
    pub unresolved_links: Vec<String>,
    /// The checkout the workspace itself is in, when it is in one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own_checkout: Option<String>,
    /// The include dirs `.postman/preman.yaml` declares, in the order they are tried.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub include_dirs: Vec<IncludeDir>,
}

/// What applying a plan would do to one link. `Conflict` is never resolved silently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkAction {
    Reuse,
    Create,
    Repoint,
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedLink {
    pub name: String,
    pub target: String,
    pub action: LinkAction,
    /// Where the name points today. Set only when `action` is `Conflict` or `Repoint`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_target: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedSpec {
    /// The file as it can be reached today.
    pub source: String,
    /// What would be written into `resources.yaml`, or `source` when nothing would be.
    pub declared: String,
    /// The link name `declared` goes through, or `None` when the file is not there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// An existing declaration this would replace, when converting rather than adding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// Already declared exactly this way; applying would change nothing.
    pub duplicate: bool,
    /// Why the proto would not load with the include dirs it is about to get. The text after
    /// the path is protox's, not protobufjs's (ADR-003).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_error: Option<String>,
    /// The file is in the workspace's own checkout and is declared relative to it, with no link
    /// (record 087).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_workspace: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecPlan {
    pub shared_root: String,
    /// Deduped, in the order the entries first needed them.
    pub links: Vec<PlannedLink>,
    pub entries: Vec<PlannedSpec>,
    /// Link names in conflict. Non-empty means [`apply_spec_plan`] will refuse.
    pub conflicts: Vec<String>,
}

/// Per-link answers to the questions a plan cannot decide on its own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkOverride {
    /// Link this checkout under another name instead, leaving the existing link alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Move the existing link to this checkout. Breaks anything declared through it.
    #[serde(default)]
    pub repoint: bool,
}

/// `PlanOptions`: overrides keyed by the name the plan derived.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanOptions {
    #[serde(default)]
    pub overrides: IndexMap<String, LinkOverride>,
    /// Put protos in the workspace's own checkout on a shared link too, as record 038 did for
    /// every proto. Off, they are declared relative to the workspace (record 087).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub links: bool,
}

impl SpecsView {
    /// The checkout this workspace's relative declarations live in: its repository, or the
    /// workspace itself when it is in none.
    pub fn checkout(&self) -> &str {
        self.own_checkout.as_deref().unwrap_or(&self.root)
    }

    /// A spec declared without a link whose file is in the workspace's own checkout: nothing to
    /// fix, a teammate's clone resolves it the same way (record 087).
    pub fn in_workspace(&self, spec: &DeclaredSpec) -> bool {
        spec.link.is_none() && is_within(self.checkout(), &spec.path)
    }
}

/// Whether `file` is `dir` or below it.
fn is_within(dir: &str, file: &str) -> bool {
    let rel = path::relative(dir, file);
    rel.is_empty() || path::inside(&rel)
}

/// The checkout a workspace's relative declarations live in; see [`SpecsView::checkout`].
pub(crate) fn checkout_for(ws: &Workspace) -> String {
    repo_root_for(&ws.root).unwrap_or_else(|| ws.root.clone())
}

fn resources_path_for(ws: &Workspace) -> String {
    ws.resources_path
        .clone()
        .unwrap_or_else(|| path::join(&[&ws.root, ".postman", "resources.yaml"]))
}

/// The `resources.yaml` text, or empty when the workspace has yet to declare one; refuses a file
/// that does not parse.
fn read_resources(resources_path: &str) -> Result<(String, Value), PremanError> {
    if !exists(resources_path) {
        return Ok((String::new(), Value::Null));
    }
    let source = read_utf8(resources_path)
        .map_err(|e| PremanError::new(format!("failed to read {resources_path}: {e}")))?;
    let tree = parse(&source, Mode::Strict)
        .map_err(|e| PremanError::new(format!("failed to parse {resources_path}: {e}")))?;
    Ok((source, tree))
}

/// The specs list verbatim, with nothing resolved and nothing dropped.
fn specs_in(tree: &Value) -> Vec<String> {
    match tree.get(SPECS_PATH[0]).and_then(|r| r.get(SPECS_PATH[1])) {
        Some(Value::Seq(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn declared_specs(resources_path: &str) -> Result<Vec<String>, PremanError> {
    Ok(specs_in(&read_resources(resources_path)?.1))
}

/// `describeSpecs`.
pub fn describe_specs(dir: &str) -> Result<SpecsView, PremanError> {
    describe_specs_in(dir, &shared_proto_root())
}

pub fn describe_specs_in(dir: &str, shared_root: &str) -> Result<SpecsView, PremanError> {
    let ws = require_workspace(dir)?;
    let resources_path = resources_path_for(&ws);
    let base = path::dirname(&resources_path);
    let own_checkout = repo_root_for(&ws.root);
    let checkout = own_checkout.clone().unwrap_or_else(|| ws.root.clone());

    let specs: Vec<DeclaredSpec> = declared_specs(&resources_path)?
        .into_iter()
        .map(|declared| {
            let declared_path = path::resolve(&[&base, &declared]);
            let resolved =
                resolve_declared_spec(&declared_path, shared_root, own_checkout.as_deref());
            // The link name is the one the *declaration* names, whichever root answered it.
            let link = link_name_for(
                &resolve_shared_path(&declared_path, shared_root),
                shared_root,
            );
            let relative = link
                .as_ref()
                .and_then(|_| relative_declaration(&base, &resolved.path, &checkout));
            DeclaredSpec {
                exists: exists(&resolved.path),
                declared,
                path: resolved.path,
                link,
                via: resolved.via,
                relative,
            }
        })
        .collect();

    let include_dirs = include_dir_views(&ws, shared_root)?;

    let mut unresolved: Vec<String> = Vec::new();
    let missing = specs
        .iter()
        .map(|spec| (&spec.link, spec.exists))
        .chain(include_dirs.iter().map(|dir| (&dir.link, dir.exists)));
    for (link, exists) in missing {
        let Some(name) = link.as_ref().filter(|_| !exists) else {
            continue;
        };
        let resolves = read_shared_link(shared_root, name).is_some_and(|l| l.resolves);
        if !resolves && !unresolved.contains(name) {
            unresolved.push(name.clone());
        }
    }
    unresolved.sort_by(|a, b| code_unit_compare(a, b));

    Ok(SpecsView {
        root: ws.root,
        resources_path,
        shared_root: shared_root.to_string(),
        specs,
        links: list_shared_links(shared_root)
            .into_iter()
            .map(LinkView::from)
            .collect(),
        unresolved_links: unresolved,
        own_checkout,
        include_dirs,
    })
}

/// `collectProtoFiles`: every `.proto` under `dir`, sorted, skipping the directories no one
/// declares out of. An unreadable directory is skipped rather than failing a folder pick.
pub fn collect_proto_files(dir: &str) -> Vec<String> {
    fn walk(current: &str, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(current) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let full = path::join(&[current, &name]);
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !SKIPPED_DIRECTORIES.contains(&name.as_str()) {
                    walk(&full, found);
                }
            } else if kind.is_file() && path::extname(&name) == PROTO_EXTENSION {
                found.push(full);
            }
        }
    }
    let mut found = Vec::new();
    walk(&path::resolve1(dir), &mut found);
    found.sort_by(|a, b| code_unit_compare(a, b));
    found
}

/// How deep [`find_proto_files`] descends, and how many entries it reads before it stops: the
/// bounds record 085's did-you-mean walk holds, for the same reason. It runs when a picker opens.
const FIND_DEPTH: usize = 8;
const FIND_ENTRIES: usize = 5_000;

/// The first `limit` `.proto` files under `dir`, shallower first, then by name: what a workspace
/// that declares nothing could declare. Bounded where [`collect_proto_files`] is not, because no
/// one picked `dir`; hidden directories are skipped with the ones nobody declares out of.
pub fn find_proto_files(dir: &str, limit: usize) -> Vec<String> {
    let mut found = Vec::new();
    let mut level = vec![path::resolve1(dir)];
    let mut read = 0_usize;
    for _ in 0..=FIND_DEPTH {
        let mut next = Vec::new();
        for current in &level {
            let Ok(entries) = std::fs::read_dir(current) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by(|a, b| {
                code_unit_compare(
                    &a.file_name().to_string_lossy(),
                    &b.file_name().to_string_lossy(),
                )
            });
            for entry in entries {
                read += 1;
                if read > FIND_ENTRIES {
                    return found;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if !name.starts_with('.') && !SKIPPED_DIRECTORIES.contains(&name.as_str()) {
                        next.push(path::join(&[current, &name]));
                    }
                } else if kind.is_file() && path::extname(&name) == PROTO_EXTENSION {
                    found.push(path::join(&[current, &name]));
                    if found.len() == limit {
                        return found;
                    }
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    found
}

/// Where a planned file goes: declared relative to the workspace, through a link `(name,
/// target)`, or nowhere, with the reason.
enum Placement {
    InWorkspace,
    Link(String, String),
    Refused(String),
}

/// Where `file` would be declared, before overrides. In the workspace's own checkout it is
/// declared relative unless the caller asked for links (record 087). Otherwise it goes through a
/// link at its repository; with no repository above it, at the folder its imports resolve from,
/// because a link at the file's own folder breaks every root-relative import.
fn place(file: &str, checkout: &str, links: bool) -> Placement {
    let inside = is_within(checkout, file);
    if inside && !links {
        return Placement::InWorkspace;
    }
    let target = match repo_root_for(file) {
        Some(repo) => repo,
        None if inside => checkout.to_string(),
        None => match import_root_for(file) {
            Ok(root) => root,
            Err(reason) => return Placement::Refused(reason),
        },
    };
    Placement::Link(link_name_for_repo(&target), target)
}

/// The deepest folder above `file` that every one of its imports resolves from, the bundled
/// google protos aside: the import root a link for a file outside any checkout must point at.
fn import_root_for(file: &str) -> Result<String, String> {
    let source = path::resolve1(file);
    let folder = path::dirname(&source);
    let imports = read_utf8(&source)
        .map(|text| imports_of(&text))
        .unwrap_or_default();
    let bundled = with_bundled_proto_root(&[]);
    let pending: Vec<&String> = imports
        .iter()
        .filter(|one| !bundled.iter().any(|root| exists(&path::join(&[root, one]))))
        .collect();
    let Some(first) = pending.first() else {
        return Ok(folder);
    };
    let mut candidate = folder;
    loop {
        if pending
            .iter()
            .all(|one| exists(&path::join(&[&candidate, one])))
        {
            return Ok(candidate);
        }
        let parent = path::dirname(&candidate);
        if parent == candidate {
            return Err(format!(
                "{source} imports \"{first}\", and no folder above it holds that file; \
                 link its checkout with `preman protos link <name> <path-to-checkout>`"
            ));
        }
        candidate = parent;
    }
}

/// The paths a `.proto` file imports, in order. A scan rather than a parse: a file that does
/// not parse is reported by the compile check that follows, not here.
fn imports_of(text: &str) -> Vec<String> {
    const IMPORT: &str = "import";
    const MODIFIERS: [&str; 2] = ["public", "weak"];
    let mut found = Vec::new();
    for line in text.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some(rest) = code.strip_prefix(IMPORT) else {
            continue;
        };
        let mut rest = rest.trim_start();
        for modifier in MODIFIERS {
            if let Some(after) = rest.strip_prefix(modifier) {
                rest = after.trim_start();
            }
        }
        let quote = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => q,
            _ => continue,
        };
        if let Some(end) = rest[1..].find(quote) {
            found.push(rest[1..1 + end].to_string());
        }
    }
    found
}

fn plan_link(
    shared_root: &str,
    (derived_name, target): (String, String),
    over: Option<&LinkOverride>,
) -> PlannedLink {
    let name = over.and_then(|o| o.name.clone()).unwrap_or(derived_name);
    let planned = |action, existing_target| PlannedLink {
        name: name.clone(),
        target: target.clone(),
        action,
        existing_target,
    };
    let Some(existing) = read_shared_link(shared_root, &name) else {
        return planned(LinkAction::Create, None);
    };
    if existing.target.as_deref() == Some(target.as_str()) {
        return planned(LinkAction::Reuse, None);
    }
    let existing_target = existing
        .target
        .unwrap_or_else(|| path::join(&[shared_root, &name]));
    let action = if over.is_some_and(|o| o.repoint) {
        LinkAction::Repoint
    } else {
        LinkAction::Conflict
    };
    planned(action, Some(existing_target))
}

/// Why `source` would not load with the include dirs it is about to get: its own tree first,
/// then the workspace's, as `Resources::include_dirs_for` orders them.
fn load_error_for(
    source: &str,
    repo_root: &str,
    shared_root: &str,
    extra: &[String],
) -> Option<String> {
    let own = derive_include_dirs(&[source.to_string()], repo_root, shared_root, None);
    let unique: IndexSet<String> = own.into_iter().chain(extra.iter().cloned()).collect();
    let include_dirs = with_bundled_proto_root(&unique.into_iter().collect::<Vec<_>>());
    preman_protobuf::schema::load_proto_file(source, &include_dirs)
        .err()
        .map(String::from)
}

fn plan_for(
    ws: &Workspace,
    files: &[String],
    replacing: &IndexMap<String, String>,
    options: &PlanOptions,
    shared_root: &str,
) -> Result<SpecPlan, PremanError> {
    let resources_path = resources_path_for(ws);
    let base = path::dirname(&resources_path);
    let already: IndexSet<String> = declared_specs(&resources_path)?.into_iter().collect();
    let resources = load_resources_in(ws, shared_root)?;
    let checkout = checkout_for(ws);

    let mut links: IndexMap<String, PlannedLink> = IndexMap::new();
    let mut entries = Vec::new();
    // Each entry to compile, with the folder its include dirs stop at: compiled once every
    // planned root is known, because no planned link is on disk yet.
    let mut compile: Vec<(usize, String)> = Vec::new();

    for file in files {
        let source = path::resolve1(file);

        // No file, no repository to name a link after: reported and left alone.
        if !exists(&source) {
            entries.push(PlannedSpec {
                declared: source.clone(),
                load_error: Some(format!("{source} does not exist")),
                source,
                link: None,
                replaces: None,
                duplicate: false,
                in_workspace: false,
            });
            continue;
        }

        let derived = match place(&source, &checkout, options.links) {
            Placement::InWorkspace => {
                let declared = posix(&path::relative(&base, &source));
                let replaces = replacing.get(&source).cloned();
                compile.push((entries.len(), checkout.clone()));
                entries.push(PlannedSpec {
                    duplicate: already.contains(&declared) && replaces.is_none(),
                    load_error: None,
                    source,
                    declared,
                    link: None,
                    replaces,
                    in_workspace: true,
                });
                continue;
            }
            Placement::Refused(reason) => {
                entries.push(PlannedSpec {
                    declared: source.clone(),
                    load_error: Some(reason),
                    source,
                    link: None,
                    replaces: None,
                    duplicate: false,
                    in_workspace: false,
                });
                continue;
            }
            Placement::Link(name, target) => (name, target),
        };
        let key = derived.0.clone();
        let link = match links.get(&key) {
            Some(link) => link.clone(),
            None => plan_link(shared_root, derived, options.overrides.get(&key)),
        };
        links.insert(key, link.clone());

        let rest = posix(&path::relative(&link.target, &source));
        let declared = declared_shared_path(&link.name, &rest);
        let replaces = replacing.get(&source).cloned();

        compile.push((entries.len(), link.target.clone()));
        entries.push(PlannedSpec {
            duplicate: already.contains(&declared) && replaces.is_none(),
            load_error: None,
            source,
            declared,
            link: Some(link.name),
            replaces,
            in_workspace: false,
        });
    }

    // Once applied, every declared spec's folders join the pool each spec compiles with
    // (`Resources::include_dirs_for`), so the preview pools the planned ones with the declared,
    // ahead of the include dirs the workspace declares.
    let planned_roots = compile.iter().flat_map(|(index, boundary)| {
        derive_include_dirs(
            std::slice::from_ref(&entries[*index].source),
            boundary,
            shared_root,
            None,
        )
    });
    let pool: Vec<String> = resources
        .include_dirs
        .iter()
        .cloned()
        .chain(planned_roots)
        .chain(resources.declared_include_dirs.iter().cloned())
        .collect::<IndexSet<_>>()
        .into_iter()
        .collect();
    for (index, boundary) in &compile {
        let entry = &mut entries[*index];
        entry.load_error = load_error_for(&entry.source, boundary, shared_root, &pool);
    }

    let planned: Vec<PlannedLink> = links.into_values().collect();
    Ok(SpecPlan {
        shared_root: shared_root.to_string(),
        conflicts: planned
            .iter()
            .filter(|l| l.action == LinkAction::Conflict)
            .map(|l| l.name.clone())
            .collect(),
        links: planned,
        entries,
    })
}

/// A relative path as `resources.yaml` writes it.
pub(crate) fn posix(relative: &str) -> String {
    relative
        .split(path::SEP)
        .collect::<Vec<_>>()
        .join(LOCATION_SEPARATOR)
}

/// `planSpecs`: stages declaring `files`, without writing anything.
pub fn plan_specs(
    dir: &str,
    files: &[String],
    options: &PlanOptions,
) -> Result<SpecPlan, PremanError> {
    plan_specs_in(dir, files, options, &shared_proto_root())
}

pub fn plan_specs_in(
    dir: &str,
    files: &[String],
    options: &PlanOptions,
    shared_root: &str,
) -> Result<SpecPlan, PremanError> {
    plan_for(
        &require_workspace(dir)?,
        files,
        &IndexMap::new(),
        options,
        shared_root,
    )
}

/// `planSpecConversion`: stages moving already-declared specs that are not on a link onto one:
/// those outside the workspace's own checkout, and with `options.links` those inside it too
/// (record 087).
pub fn plan_spec_conversion(dir: &str, options: &PlanOptions) -> Result<SpecPlan, PremanError> {
    plan_spec_conversion_in(dir, options, &shared_proto_root())
}

pub fn plan_spec_conversion_in(
    dir: &str,
    options: &PlanOptions,
    shared_root: &str,
) -> Result<SpecPlan, PremanError> {
    let ws = require_workspace(dir)?;
    let view = describe_specs_in(dir, shared_root)?;
    let stale: Vec<&DeclaredSpec> = view
        .specs
        .iter()
        .filter(|s| s.link.is_none() && (options.links || !view.in_workspace(s)))
        .collect();
    let replacing: IndexMap<String, String> = stale
        .iter()
        .map(|s| (s.path.clone(), s.declared.clone()))
        .collect();
    let files: Vec<String> = stale.iter().map(|s| s.path.clone()).collect();
    // A conversion is a request for links: what is left in it is moved onto one.
    let linked = PlanOptions {
        links: true,
        ..options.clone()
    };
    plan_for(&ws, &files, &replacing, &linked, shared_root)
}

/// `applySpecPlan`: creates the plan's links and writes its declarations, keeping comments and
/// every key this engine does not read.
pub fn apply_spec_plan(dir: &str, plan: &SpecPlan) -> Result<SpecsView, PremanError> {
    let ws = require_workspace(dir)?;

    if !plan.conflicts.is_empty() {
        let details = plan
            .links
            .iter()
            .filter(|l| l.action == LinkAction::Conflict)
            .map(|l| {
                format!(
                    "  {} points at {}, wanted {}",
                    l.name,
                    l.existing_target.as_deref().unwrap_or("?"),
                    l.target
                )
            })
            .chain(std::iter::once(
                "repoint each one, or give it another name".to_string(),
            ));
        return Err(
            PremanError::new("cannot apply: some links are in conflict").with_details(details)
        );
    }

    for link in &plan.links {
        write_shared_link(
            &plan.shared_root,
            &link.name,
            &link.target,
            link.action == LinkAction::Repoint,
        )?;
    }

    let resources_path = resources_path_for(&ws);
    let mut replaced: IndexMap<&str, &str> = IndexMap::new();
    let mut added: Vec<&str> = Vec::new();
    for entry in &plan.entries {
        // A linkless entry outside the workspace is a file that is not on this machine, or one no
        // link could be derived for: it keeps its declaration.
        if entry.link.is_none() && !entry.in_workspace {
            continue;
        }
        match &entry.replaces {
            Some(replaces) => {
                replaced.insert(replaces, &entry.declared);
            }
            None if !entry.duplicate => added.push(&entry.declared),
            None => {}
        }
    }

    write_specs(&resources_path, |current| {
        let mut next: Vec<String> = current
            .into_iter()
            .map(|d| replaced.get(d.as_str()).map_or(d, |r| r.to_string()))
            .collect();
        let mut seen: IndexSet<String> = next.iter().cloned().collect();
        for declared in &added {
            if seen.insert(declared.to_string()) {
                next.push(declared.to_string());
            }
        }
        next
    })?;

    describe_specs_in(&ws.root, &plan.shared_root)
}

/// `removeSpec`: undeclares a spec. Never removes the link: other workspaces may still declare
/// through it.
pub fn remove_spec(dir: &str, declared: &str) -> Result<SpecsView, PremanError> {
    remove_spec_in(dir, declared, &shared_proto_root())
}

pub fn remove_spec_in(
    dir: &str,
    declared: &str,
    shared_root: &str,
) -> Result<SpecsView, PremanError> {
    let ws = require_workspace(dir)?;
    let resources_path = resources_path_for(&ws);
    if !declared_specs(&resources_path)?
        .iter()
        .any(|d| d == declared)
    {
        return Err(PremanError::new(format!(
            "{declared} is not declared in {resources_path}"
        )));
    }
    write_specs(&resources_path, |specs| {
        specs.into_iter().filter(|d| d != declared).collect()
    })?;
    describe_specs_in(&ws.root, shared_root)
}

/// `linkCheckout`: links a checkout by hand, the repair a machine without the links needs.
pub fn link_checkout(name: &str, target: &str, repoint: bool) -> Result<LinkView, PremanError> {
    link_checkout_in(name, target, repoint, &shared_proto_root())
}

pub fn link_checkout_in(
    name: &str,
    target: &str,
    repoint: bool,
    shared_root: &str,
) -> Result<LinkView, PremanError> {
    write_shared_link(shared_root, name, target, repoint).map(LinkView::from)
}

/// `file` declared relative to the folder `from`, when its real file is in `checkout`. Both
/// sides have their links followed: the file is reached through a shared link, and the
/// workspace may be too (`/var` is `/private/var` on macOS).
pub(crate) fn relative_declaration(from: &str, file: &str, checkout: &str) -> Option<String> {
    let real = |p: &str| {
        std::fs::canonicalize(p)
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    };
    let file = real(file)?;
    if !is_within(&real(checkout)?, &file) {
        return None;
    }
    Some(posix(&path::relative(&real(from)?, &file)))
}

/// A request's `schema.location` spelled through the shared root to a file in the workspace's
/// own checkout: the link it names and the location it gets relative to the request's folder.
pub(crate) struct LinkedLocation {
    pub link: String,
    pub relative: String,
    /// The real file, links followed, to match the request to a declared spec.
    pub real: Option<std::path::PathBuf>,
}

pub(crate) fn linked_location(
    location: &str,
    request_file: &str,
    shared_root: &str,
    checkout: &str,
) -> Option<LinkedLocation> {
    if location.is_empty() || location.contains(TEMPLATE_OPEN) {
        return None;
    }
    let from = path::dirname(request_file);
    let located = path::resolve(&[&from, location]);
    let link = link_name_for(&resolve_shared_path(&located, shared_root), shared_root)?;
    let proto = resolve_declared_spec(&located, shared_root, repo_root_for(&from).as_deref()).path;
    let relative = relative_declaration(&from, &proto, checkout)?;
    Some(LinkedLocation {
        link,
        relative,
        real: std::fs::canonicalize(&proto).ok(),
    })
}

/// What `preman protos unlink` takes: everything, or one link name, or one declaration.
fn unlink_selects(only: Option<&str>, link: Option<&str>, declared: Option<&str>) -> bool {
    only.is_none_or(|one| link == Some(one) || declared == Some(one))
}

/// One value unlinking rewrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unlinked {
    /// `resources.yaml` for a declaration, the request file for a `schema.location`.
    pub file: String,
    /// The request, as `preman run` selects it; absent for a declaration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// The link `from` went through. It stays: other workspaces may declare through it.
    pub link: String,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnlinkReport {
    pub view: SpecsView,
    pub specs: Vec<Unlinked>,
    pub requests: Vec<Unlinked>,
}

/// `preman protos unlink`: declares relative again the specs record 087 would not have put on a
/// link, the ones whose file is in the workspace's own checkout, and points the gRPC requests that
/// name them through the link at the file from their own folder. `only` narrows it to one link
/// name or one declaration. Never removes the link: other workspaces may still declare through it.
pub fn unlink_specs(dir: &str, only: Option<&str>) -> Result<UnlinkReport, PremanError> {
    unlink_specs_in(dir, only, &shared_proto_root())
}

pub fn unlink_specs_in(
    dir: &str,
    only: Option<&str>,
    shared_root: &str,
) -> Result<UnlinkReport, PremanError> {
    let ws = require_workspace(dir)?;
    let view = describe_specs_in(dir, shared_root)?;
    let checkout = view.checkout().to_string();

    let candidates: Vec<(&DeclaredSpec, &str)> = view
        .specs
        .iter()
        .filter_map(|spec| spec.relative.as_deref().map(|relative| (spec, relative)))
        .collect();
    let chosen: Vec<(&DeclaredSpec, &str)> = candidates
        .iter()
        .copied()
        .filter(|(spec, _)| unlink_selects(only, spec.link.as_deref(), Some(&spec.declared)))
        .collect();
    let chosen_files: Vec<std::path::PathBuf> = chosen
        .iter()
        .filter_map(|(spec, _)| std::fs::canonicalize(&spec.path).ok())
        .collect();

    let mut requests: Vec<Unlinked> = Vec::new();
    let mut request_links: IndexSet<String> = IndexSet::new();
    for entry in list_requests(&ws)? {
        let Ok(parsed) = parse_request_file(&entry) else {
            continue;
        };
        if parsed.protocol != Protocol::Grpc {
            continue;
        }
        let location = parsed
            .request
            .get("schema")
            .and_then(|s| s.get("location"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(linked) = linked_location(location, &entry.file_path, shared_root, &checkout)
        else {
            continue;
        };
        request_links.insert(linked.link.clone());
        let named = linked
            .real
            .as_ref()
            .is_some_and(|r| chosen_files.contains(r));
        if !named && !unlink_selects(only, Some(&linked.link), None) {
            continue;
        }
        requests.push(Unlinked {
            file: entry.file_path.clone(),
            request: Some(entry.path.clone()),
            link: linked.link,
            from: location.to_string(),
            to: linked.relative,
        });
    }

    if let Some(one) = only.filter(|_| chosen.is_empty() && requests.is_empty()) {
        let mut offered: IndexSet<String> = IndexSet::new();
        for (spec, _) in &candidates {
            offered.extend(spec.link.clone());
            offered.insert(spec.declared.clone());
        }
        offered.extend(request_links);
        let details: Vec<String> = if offered.is_empty() {
            vec![NOTHING_LINKED.to_string()]
        } else {
            std::iter::once("unlink one of:".to_string())
                .chain(offered.into_iter().map(|o| format!("  {o}")))
                .collect()
        };
        return Err(
            PremanError::new(format!("\"{one}\" names no link into this workspace"))
                .with_details(details),
        );
    }

    let specs: Vec<Unlinked> = chosen
        .iter()
        .map(|(spec, relative)| Unlinked {
            file: view.resources_path.clone(),
            request: None,
            link: spec.link.clone().unwrap_or_default(),
            from: spec.declared.clone(),
            to: relative.to_string(),
        })
        .collect();
    if !specs.is_empty() {
        let replaced: IndexMap<&str, &str> = specs
            .iter()
            .map(|s| (s.from.as_str(), s.to.as_str()))
            .collect();
        write_specs(&view.resources_path, |current| {
            // A file declared both ways keeps one declaration, where the first of them was.
            let mut seen = IndexSet::new();
            current
                .into_iter()
                .map(|d| replaced.get(d.as_str()).map_or(d, |r| r.to_string()))
                .filter(|d| seen.insert(d.clone()))
                .collect()
        })?;
    }
    for unlinked in &requests {
        let text = read_utf8(&unlinked.file)
            .map_err(|e| PremanError::new(format!("failed to read {}: {e}", unlinked.file)))?;
        let steps = SCHEMA_LOCATION_PATH.map(|k| Step::Key(k.to_string()));
        let written =
            set_in(&text, &steps, &Value::Str(unlinked.to.clone())).map_err(PremanError::new)?;
        write_file_atomic(&unlinked.file, &written)?;
    }

    Ok(UnlinkReport {
        view: describe_specs_in(&ws.root, shared_root)?,
        specs,
        requests,
    })
}

fn write_specs(
    resources_path: &str,
    update: impl FnOnce(Vec<String>) -> Vec<String>,
) -> Result<(), PremanError> {
    let (text, tree) = read_resources(resources_path)?;
    let next = Value::Seq(
        update(specs_in(&tree))
            .into_iter()
            .map(Value::Str)
            .collect(),
    );
    let steps = SPECS_PATH.map(|k| Step::Key(k.to_string()));
    let written = set_in(&text, &steps, &next).map_err(PremanError::new)?;
    write_file_atomic(resources_path, &written)
}

/// `isProtoFile`: whether a path is a `.proto` file, for a front end filtering a drop or a pick.
pub fn is_proto_file(file: &str) -> bool {
    path::extname(file) == PROTO_EXTENSION && std::fs::metadata(file).is_ok_and(|m| m.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_imports_with_modifiers_and_comments_when_scanned_then_each_path_is_found_once() {
        let text = "syntax = \"proto3\";\nimport \"a/b.proto\";\nimport public 'c.proto';\n\
                    import weak \"d/e.proto\"; // trailing\n// import \"commented.proto\";\n\
                    message Imported { string import_id = 1; }\n";

        assert_eq!(imports_of(text), ["a/b.proto", "c.proto", "d/e.proto"]);
    }

    #[test]
    fn given_a_file_and_folders_when_asking_within_then_only_the_folder_and_below_count() {
        assert!(is_within("/ws", "/ws/a.proto"));
        assert!(is_within("/ws", "/ws"));
        assert!(!is_within("/ws", "/wsx/a.proto"));
        assert!(!is_within("/ws", "/other/a.proto"));
    }
}

//! Port of `resources.ts`: `.postman/resources.yaml`, declared specs, and the include dirs a
//! proto is loaded with.

use indexmap::IndexSet;
use preman_errors::PremanError;
use preman_yaml::Value;
use preman_yaml::check::safe_parse;
use preman_yaml::parse::{Mode, parse};

use super::atomic::with_bundled_proto_root;
use super::discover::{ROOT_PATH, Workspace, load_preman_config, or_empty};
use super::links::{
    link_root_for, own_checkout_path, repo_root_for, resolve_shared_path, shared_proto_root,
};
use super::path::{self, SEP};
use super::schemas::RESOURCES_FILE;
use super::text::{exists, locale_compare, read_utf8};

const PROTO_EXTENSION: &str = ".proto";
const PROTO_ROOT_NAMES: [&str; 2] = ["proto", "protos"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecVia {
    Link,
    OwnCheckout,
    Both,
}

impl SpecVia {
    pub fn name(self) -> &'static str {
        match self {
            SpecVia::Link => "link",
            SpecVia::OwnCheckout => "own-checkout",
            SpecVia::Both => "both",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSpec {
    pub path: String,
    pub via: SpecVia,
}

/// `resolveDeclaredSpec`: the workspace's own checkout first when the file is there, else the
/// link (ADR 042).
pub fn resolve_declared_spec(
    declared: &str,
    shared_root: &str,
    repo_root: Option<&str>,
) -> ResolvedSpec {
    let linked = resolve_shared_path(declared, shared_root);
    let link = |path: String| ResolvedSpec {
        path,
        via: SpecVia::Link,
    };
    let Some(repo_root) = repo_root else {
        return link(linked);
    };
    match own_checkout_path(&linked, shared_root, repo_root) {
        Some(own) if exists(&own) => ResolvedSpec {
            via: if exists(&linked) {
                SpecVia::Both
            } else {
                SpecVia::OwnCheckout
            },
            path: own,
        },
        _ => link(linked),
    }
}

/// One include dir `.postman/preman.yaml` declares under `protos.includeDirs` (record 090).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredIncludeDir {
    /// Exactly as written.
    pub declared: String,
    /// Where that resolves on this machine.
    pub path: String,
}

/// The include dirs `.postman/preman.yaml` declares, resolved as a declared spec is: against
/// `.postman/`, then through this machine's shared root, the workspace's own checkout first.
pub fn declared_include_dirs(
    ws: &Workspace,
    shared_root: &str,
) -> Result<Vec<DeclaredIncludeDir>, PremanError> {
    let Some(config) = load_preman_config(ws)? else {
        return Ok(Vec::new());
    };
    let repo_root = repo_root_for(&ws.root);
    Ok(config
        .include_dirs
        .into_iter()
        .map(|declared| DeclaredIncludeDir {
            path: resolve_declared_spec(
                &path::resolve(&[&config.base_dir, &declared]),
                shared_root,
                repo_root.as_deref(),
            )
            .path,
            declared,
        })
        .collect())
}

/// `Resources`; `include_dirs_for` is the TypeScript's closure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resources {
    pub workspace_id: Option<String>,
    pub specs: Vec<String>,
    /// Derived from the declared specs.
    pub include_dirs: Vec<String>,
    /// Declared in `.postman/preman.yaml`, resolved: they come after every derived dir, so they
    /// only fill gaps and never shadow a file the specs' own trees resolve (record 090).
    pub declared_include_dirs: Vec<String>,
    root: String,
    shared_root: String,
    repo_root: Option<String>,
    empty: bool,
}

impl Resources {
    fn empty() -> Resources {
        Resources {
            workspace_id: None,
            specs: Vec::new(),
            include_dirs: Vec::new(),
            declared_include_dirs: Vec::new(),
            root: String::new(),
            shared_root: String::new(),
            repo_root: None,
            empty: true,
        }
    }

    /// The include dirs for one proto: its own tree ahead of the pooled list, then the dirs the
    /// workspace declares, then the bundled `google/` root.
    pub fn include_dirs_for(&self, spec: &str) -> Vec<String> {
        if self.empty {
            return with_bundled_proto_root(&self.declared_include_dirs);
        }
        let own = derive_include_dirs(
            &[spec.to_string()],
            &self.root,
            &self.shared_root,
            self.repo_root.as_deref(),
        );
        let unique: IndexSet<String> = own
            .into_iter()
            .chain(self.include_dirs.clone())
            .chain(self.declared_include_dirs.clone())
            .collect();
        with_bundled_proto_root(&unique.into_iter().collect::<Vec<_>>())
    }

    /// Adds the include dirs `.postman/preman.yaml` declares to resources read from
    /// `resources.yaml` alone, for a caller whose earlier errors must come first.
    pub fn declare_include_dirs(&mut self, ws: &Workspace) -> Result<(), PremanError> {
        self.declared_include_dirs = declared_include_dirs(ws, &shared_proto_root())?
            .into_iter()
            .map(|dir| dir.path)
            .collect();
        Ok(())
    }
}

/// `loadResources`, with the include dirs `.postman/preman.yaml` declares.
pub fn load_resources(ws: &Workspace) -> Result<Resources, PremanError> {
    load_resources_in(ws, &shared_proto_root())
}

/// [`load_resources`] against an explicit shared root, for a caller that picked one.
pub fn load_resources_in(ws: &Workspace, shared_root: &str) -> Result<Resources, PremanError> {
    let mut resources = load_resources_file_in(ws, shared_root)?;
    resources.declared_include_dirs = declared_include_dirs(ws, shared_root)?
        .into_iter()
        .map(|dir| dir.path)
        .collect();
    Ok(resources)
}

/// `resources.yaml` alone, for a reader that compiles nothing: a `preman.yaml` that does not
/// parse fails a run, never the list of requests.
pub fn load_resources_file(ws: &Workspace) -> Result<Resources, PremanError> {
    load_resources_file_in(ws, &shared_proto_root())
}

fn load_resources_file_in(ws: &Workspace, shared_root: &str) -> Result<Resources, PremanError> {
    let Some(resources_path) = ws.resources_path.as_deref().filter(|p| exists(p)) else {
        return Ok(Resources::empty());
    };
    let raw = read_utf8(resources_path)
        .and_then(|text| parse(&text, Mode::Strict))
        .map_err(|message| {
            PremanError::new(format!("failed to parse {resources_path}: {message}"))
        })?;
    let data = safe_parse(&RESOURCES_FILE, &or_empty(raw)).map_err(|issues| {
        PremanError::new(format!("unexpected shape in {resources_path}"))
            .with_details(issues.iter().map(|i| i.line(ROOT_PATH)))
    })?;

    let spec_base = path::dirname(resources_path);
    let shared_root = shared_root.to_owned();
    let repo_root = repo_root_for(&ws.root);
    let declared = match data.get("localResources").and_then(|l| l.get("specs")) {
        Some(Value::Seq(specs)) => specs.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let specs: Vec<String> = declared
        .into_iter()
        .filter(|p| path::extname(p).to_lowercase() == PROTO_EXTENSION)
        .map(|p| {
            resolve_declared_spec(
                &path::resolve(&[&spec_base, p]),
                &shared_root,
                repo_root.as_deref(),
            )
            .path
        })
        .collect();
    let include_dirs = derive_include_dirs(&specs, &ws.root, &shared_root, repo_root.as_deref());
    Ok(Resources {
        workspace_id: data
            .get("workspace")
            .and_then(|w| w.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string),
        specs,
        include_dirs,
        declared_include_dirs: Vec::new(),
        root: ws.root.clone(),
        shared_root,
        repo_root,
        empty: false,
    })
}

fn walk_boundary(dir: &str, root: &str, shared_root: &str, repo_root: Option<&str>) -> String {
    if !path::relative(root, dir).starts_with("..") {
        return root.into();
    }
    if let Some(repo_root) = repo_root
        && !path::relative(repo_root, dir).starts_with("..")
    {
        return repo_root.into();
    }
    link_root_for(dir, shared_root).unwrap_or_else(|| dir.into())
}

/// `deriveIncludeDirs`: every ancestor of every spec up to its boundary, `proto` and `protos`
/// first, then shallower before deeper, then by name.
pub fn derive_include_dirs(
    spec_paths: &[String],
    root: &str,
    shared_root: &str,
    repo_root: Option<&str>,
) -> Vec<String> {
    let mut found: IndexSet<String> = IndexSet::new();
    for spec in spec_paths {
        let start = path::dirname(&path::resolve1(spec));
        let stop = walk_boundary(&start, root, shared_root, repo_root);
        let mut dir = start;
        loop {
            found.insert(dir.clone());
            if dir == stop {
                break;
            }
            let parent = path::dirname(&dir);
            if parent == dir {
                break;
            }
            dir = parent;
        }
    }
    let rank = |p: &str| usize::from(!PROTO_ROOT_NAMES.contains(&path::basename(p).as_str()));
    let depth = |p: &str| p.split(SEP).count();
    let mut out: Vec<String> = found.into_iter().collect();
    out.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| depth(a).cmp(&depth(b)))
            .then_with(|| locale_compare(a, b))
    });
    out
}

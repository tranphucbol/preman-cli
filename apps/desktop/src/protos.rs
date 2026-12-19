//! The proto half of Electron's `engine/host.ts`: the method picker, message skeletons, the
//! Manage protos overlay's specs calls and the command aside's plan, over `preman_api`.
//!
//! One `ProtoCache` per workspace, made on the first call that needs it and dropped after any call
//! that writes specs, as `writeSpecs` drops it: the next index re-reads `resources.yaml` anyway,
//! but a repointed link can change what an unchanged spec path loads.

use std::sync::Mutex;

use preman_api::PremanError;
use preman_api::command::{CopySelectionArgs, copy_selection};
use preman_api::host::{EngineHost, resolve_within_root};
use preman_api::include_dirs;
use preman_api::proto_health::SpecHealth;
use preman_api::protos::{ProtoCache, SchemaState, request_proto, request_reflects, request_shape, request_skeleton};
use preman_api::spec_check::CheckFailure;
use preman_api::specs::{self, PlanOptions};
use preman_scripts::faker::FakerSource;
use preman_workspace::links::{canonical_shared_path, repo_root_for, shared_proto_root};
use preman_workspace::path::{dirname, relative};
use preman_workspace::paths::node_id_for;
use preman_workspace::text::read_utf8;
use preman_yaml::Value as Yaml;
use preman_yaml::parse::{Mode, parse};
use protocol::{
    LinkOverrides, MessageShape, MethodChoice, MethodChoices, MethodSource, RequestDraft, SchemaDescription,
    SchemaFailure, SchemaHealth,
};

use crate::run_live::{WindowSelection, environment, selector_for};

const PROTO_WARNING_LABEL: &str = "preman: proto not loaded: ";
const SKELETON_WARNING_LABEL: &str = "preman: message template: ";
const COPY_WARNING_LABEL: &str = "preman: copy warning: ";
const BAD_DRAFT: &str = "the draft is not valid YAML";
const NO_SKELETON_TARGET: &str = "message-skeleton needs a nodeId or a methodPath";
const LOCATION_SEPARATOR: &str = "/";
const SCHEMA_FIELD: &str = "schema";
const LOCATION_FIELD: &str = "location";

#[derive(Default)]
pub struct Protos {
    cache: Mutex<Option<ProtoCache>>,
}

/// What `message-skeleton` asks for, as the window sends it.
pub struct SkeletonAsk<'a> {
    pub method_path: Option<&'a str>,
    pub environment: Option<&'a str>,
    pub at: Option<&'a str>,
    pub node_id: Option<&'a str>,
    pub draft: Option<&'a RequestDraft>,
}

impl Protos {
    fn with_cache<T>(
        &self,
        root: &str,
        call: impl FnOnce(&mut ProtoCache) -> Result<T, PremanError>,
    ) -> Result<T, PremanError> {
        let mut cache = self
            .cache
            .lock()
            .map_err(|_| PremanError::new("the proto cache was poisoned by an earlier failure"))?;
        call(cache.get_or_insert_with(|| ProtoCache::new(root)))
    }

    /// `writeSpecs`: after a call that changed what is declared or where a link points, and
    /// after an import, which may have declared a spec.
    pub fn forget(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            *cache = None;
        }
    }

    /// `listMethods`: every declared method, and with a node the `schema.location` that request
    /// would write for each, plus the methods of its own undeclared `schema.location` (record 084).
    pub fn list_methods(
        &self,
        host: &EngineHost,
        node_id: Option<&str>,
        draft: Option<&RequestDraft>,
    ) -> Result<MethodChoices, PremanError> {
        let root = host.root();
        let file = node_id.map(|node_id| resolve_within_root(root, node_id)).transpose()?;
        let from = file.as_deref().map(dirname);
        // A request that cannot be read offers the declared methods alone; Send reports it.
        let own = file.as_deref().and_then(|file| {
            let request = request_document(file, draft).ok()?;
            request_proto(file, &request)
        });
        let index = self.with_cache(root, |cache| cache.picker_index(own.as_deref()))?;
        for warning in &index.warnings {
            eprintln!("{PROTO_WARNING_LABEL}{warning}");
        }
        let shared_root = shared_proto_root();
        let repo_root = repo_root_for(root);
        let protos = index
            .sources
            .into_iter()
            .map(|source| {
                Ok(MethodSource {
                    spec_label: node_id_for(root, &source.health.spec),
                    origin: convert(&source.origin)?,
                    health: convert(&source.health)?,
                })
            })
            .collect::<Result<_, PremanError>>()?;
        let checkout = repo_root.clone().unwrap_or_else(|| root.to_owned());
        let methods = index
            .methods
            .into_iter()
            .map(|method| MethodChoice {
                spec_label: node_id_for(root, &method.spec),
                schema_location: from
                    .as_deref()
                    .map(|from| location_for(&method.spec, from, &shared_root, &checkout, repo_root.as_deref())),
                method_path: method.method_path,
                service_name: method.service_name,
                method_name: method.method_name,
                spec: method.spec,
                request_type: method.request_type,
                response_type: method.response_type,
                streaming: method.streaming,
                request_stream: method.request_stream,
                response_stream: method.response_stream,
                undeclared: method.undeclared,
            })
            .collect();
        Ok(MethodChoices {
            methods,
            warnings: index.warnings,
            protos,
            reflection: None,
        })
    }

    /// The request's `.proto` for the method bar's chip, read from `draft` when the tab has one.
    /// With `proto`, a file just chosen for the request: that file is described instead, with the
    /// `schema.location` the picker would write for it (record 084).
    pub fn describe_schema(
        &self,
        host: &EngineHost,
        node_id: &str,
        draft: Option<&RequestDraft>,
        proto: Option<&str>,
    ) -> Result<SchemaDescription, PremanError> {
        let root = host.root();
        let file = resolve_within_root(root, node_id)?;
        let request = request_document(&file, draft)?;
        let report = self.with_cache(root, |cache| cache.describe(&file, &request, proto))?;
        let location = match proto {
            Some(proto) => {
                let repo_root = repo_root_for(root);
                let checkout = repo_root.clone().unwrap_or_else(|| root.to_owned());
                Some(location_for(
                    proto,
                    &dirname(&file),
                    &shared_proto_root(),
                    &checkout,
                    repo_root.as_deref(),
                ))
            }
            None => request
                .get(SCHEMA_FIELD)
                .and_then(|schema| schema.get(LOCATION_FIELD))
                .and_then(Yaml::as_str)
                .filter(|location| !location.is_empty())
                .map(str::to_owned),
        };
        Ok(SchemaDescription {
            health: health_of(report.state),
            location,
            label: report.file.as_deref().map(|spec| node_id_for(root, spec)),
            file: report.file,
            declared: report.declared,
            fallback: report.fallback,
            methods: report.methods,
            request_streams: report.request_streams,
            failure: report.failure.map(schema_failure).transpose()?,
        })
    }

    /// `messageSkeleton`: the tokens are the variable names in play for that environment and node.
    /// With a node the message comes from the schema that request sends with, read from `draft`
    /// when the tab has one; without, from the declared specs by `method_path`, as Electron did.
    pub fn message_skeleton(&self, host: &EngineHost, ask: SkeletonAsk<'_>) -> Result<String, PremanError> {
        let root = host.root();
        let tokens = skeleton_tokens(host, ask.environment, ask.node_id.or(ask.at))?;
        let Some(node_id) = ask.node_id else {
            let method_path = ask.method_path.ok_or_else(|| PremanError::new(NO_SKELETON_TARGET))?;
            return self.with_cache(root, |cache| cache.skeleton(method_path, &tokens));
        };
        let file = resolve_within_root(root, node_id)?;
        let request = request_document(&file, ask.draft)?;
        let template = request_skeleton(root, &file, &request, &tokens)?;
        for warning in &template.warnings {
            eprintln!("{SKELETON_WARNING_LABEL}{warning}");
        }
        Ok(template.text)
    }

    /// The input message the message editor's list walks, from the schema `message_skeleton`
    /// builds from. A request that cannot be read or resolved fails; the page shows nothing then,
    /// since the method bar's chip already says why.
    pub fn message_shape(
        &self,
        host: &EngineHost,
        node_id: &str,
        draft: Option<&RequestDraft>,
    ) -> Result<MessageShape, PremanError> {
        let root = host.root();
        let file = resolve_within_root(root, node_id)?;
        let request = request_document(&file, draft)?;
        // Its warnings travel in the answer and are not printed: the page asks on every focus, so
        // the log would repeat the lines the Protos pane and the skeleton already report.
        convert(&request_shape(root, &file, &request)?)
    }

    /// `proto-health`: the Protos pane's rows. `fresh` drops the cache first, because it only
    /// notices a spec's own edits and not an import's.
    pub fn proto_health(&self, host: &EngineHost, fresh: bool) -> Result<Vec<SpecHealth>, PremanError> {
        if fresh {
            self.forget();
        }
        let catalog = host.shared_catalog()?;
        self.with_cache(host.root(), |cache| cache.health(Some(catalog.as_ref())))
    }

    pub fn apply_specs(&self, root: &str, plan: &protocol::SpecPlan) -> Result<specs::SpecsView, PremanError> {
        let plan = convert(plan)?;
        let view = specs::apply_spec_plan(root, &plan);
        self.forget();
        view
    }

    pub fn remove_spec(&self, root: &str, declared: &str) -> Result<specs::SpecsView, PremanError> {
        let view = specs::remove_spec(root, declared);
        self.forget();
        view
    }

    pub fn add_include_dir(&self, root: &str, dir: &str) -> Result<specs::SpecsView, PremanError> {
        let view = include_dirs::add_include_dir(root, dir);
        self.forget();
        view
    }

    pub fn remove_include_dir(&self, root: &str, declared: &str) -> Result<specs::SpecsView, PremanError> {
        let view = include_dirs::remove_include_dir(root, declared);
        self.forget();
        view
    }

    pub fn unlink_spec(&self, root: &str, declared: &str) -> Result<specs::SpecsView, PremanError> {
        let view = specs::unlink_specs(root, Some(declared)).map(|report| report.view);
        self.forget();
        view
    }

    /// `link-checkout` answers with the workspace's view, not the link's.
    pub fn link_checkout(
        &self,
        root: &str,
        name: &str,
        target: &str,
        repoint: bool,
    ) -> Result<specs::SpecsView, PremanError> {
        let linked = specs::link_checkout(name, target, repoint);
        self.forget();
        linked?;
        specs::describe_specs(root)
    }
}

fn health_of(state: SchemaState) -> SchemaHealth {
    match state {
        SchemaState::Loaded => SchemaHealth::Ok,
        SchemaState::Missing => SchemaHealth::Missing,
        SchemaState::Broken => SchemaHealth::Broken,
        SchemaState::Descriptor => SchemaHealth::Descriptor,
        SchemaState::Absent => SchemaHealth::None,
    }
}

/// A proto's failure as the page shows it: `preman protos --check`'s, which the Protos pane and
/// the method picker show too.
fn schema_failure(failure: PremanError) -> Result<SchemaFailure, PremanError> {
    convert(&CheckFailure::from(failure))
}

/// `locationFor`: a path relative to the request's directory when the spec is in the workspace's
/// own checkout (record 087), else the canonical shared path when it is on a link, else relative
/// anyway. Always posix: it is committed.
fn location_for(spec: &str, from: &str, shared_root: &str, checkout: &str, repo_root: Option<&str>) -> String {
    let relative_to_request = || relative(from, spec).replace(std::path::MAIN_SEPARATOR_STR, LOCATION_SEPARATOR);
    if is_within(checkout, spec) {
        return relative_to_request();
    }
    canonical_shared_path(spec, shared_root, repo_root).unwrap_or_else(relative_to_request)
}

/// Whether `file` is `dir` or below it.
fn is_within(dir: &str, file: &str) -> bool {
    let rel = relative(dir, file);
    rel.is_empty() || !(rel.starts_with("..") || std::path::Path::new(&rel).is_absolute())
}

pub fn plan_options(overrides: Option<&LinkOverrides>, links: bool) -> Result<PlanOptions, PremanError> {
    Ok(PlanOptions {
        overrides: match overrides {
            Some(overrides) => convert(overrides)?,
            None => Default::default(),
        },
        links,
    })
}

/// `planCommand`: the request as the editor has it, as `curl` or `grpcurl`.
pub fn plan_command(
    host: &EngineHost,
    node_id: &str,
    choice: Option<&Option<String>>,
    draft: Option<&RequestDraft>,
) -> Result<serde_json::Value, PremanError> {
    let root = host.root().to_owned();
    let catalog = host.shared_catalog()?;
    let args = CopySelectionArgs {
        dir: root.clone(),
        selector: Some(selector_for(&catalog, node_id)?),
        env: environment(choice),
        cert_base_dir: root.clone(),
        working_dir: Some(root),
        draft: draft.map(draft_document).transpose()?,
        ..CopySelectionArgs::default()
    };
    let copy = copy_selection(&args, Some(&WindowSelection), &mut FakerSource::from_env())?;
    for warning in &copy.warnings {
        eprintln!("{COPY_WARNING_LABEL}{warning}");
    }
    serde_json::to_value(&copy.plan).map_err(|error| PremanError::new(error.to_string()))
}

/// `draftDocument`: the field grids' projection as it is, the raw tab's text parsed, and an empty
/// text as an empty document.
pub(crate) fn draft_document(draft: &RequestDraft) -> Result<Yaml, PremanError> {
    match draft {
        RequestDraft::Data { data } => Ok(Yaml::from_json(data)),
        RequestDraft::Text { text } => match parse(text, Mode::Strict) {
            Ok(Yaml::Null) => Ok(Yaml::Map(Default::default())),
            Ok(document) => Ok(document),
            Err(cause) => Err(PremanError::new(BAD_DRAFT).with_details([cause])),
        },
    }
}

/// The variable names in play for that environment and node, sorted: what a skeleton may use.
pub(crate) fn skeleton_tokens(
    host: &EngineHost,
    environment: Option<&str>,
    at: Option<&str>,
) -> Result<Vec<String>, PremanError> {
    let view = host.variables(environment, at)?;
    let mut tokens: Vec<String> = view.bindings.into_iter().map(|binding| binding.key).collect();
    tokens.sort_unstable();
    tokens.dedup();
    Ok(tokens)
}

/// The request as the editor has it uses server reflection, so its schema is the server's and
/// only the runner, which holds the reflection cache, can answer for it. One that cannot be read
/// does not: the `.proto` path then says why.
pub(crate) fn reflects(host: &EngineHost, node_id: &str, draft: Option<&RequestDraft>) -> bool {
    resolve_within_root(host.root(), node_id)
        .and_then(|file| request_document(&file, draft))
        .is_ok_and(|request| request_reflects(&request))
}

/// The request as the editor has it: the draft when the tab has one, else the saved file.
fn request_document(file: &str, draft: Option<&RequestDraft>) -> Result<Yaml, PremanError> {
    match draft {
        Some(draft) => draft_document(draft),
        None => {
            let text = read_utf8(file).map_err(PremanError::new)?;
            match parse(&text, Mode::Strict).map_err(PremanError::new)? {
                Yaml::Null => Ok(Yaml::Map(Default::default())),
                document => Ok(document),
            }
        }
    }
}

/// The page's shape of a value read as core's, or back: both are the same JSON.
pub fn convert<T: serde::Serialize, U: serde::de::DeserializeOwned>(value: &T) -> Result<U, PremanError> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|error| PremanError::new(error.to_string()))
}

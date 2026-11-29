//! The proto half of Electron's `engine/host.ts`: the method picker, message skeletons, the
//! Manage protos overlay's specs calls and the command aside's plan, over `core_api_rs`.
//!
//! One `ProtoCache` per workspace, made on the first call that needs it and dropped after any call
//! that writes specs, as `writeSpecs` drops it: the next index re-reads `resources.yaml` anyway,
//! but a repointed link can change what an unchanged spec path loads.

use std::sync::Mutex;

use core_api_rs::PremanError;
use core_api_rs::command::{CopySelectionArgs, copy_selection};
use core_api_rs::host::{EngineHost, resolve_within_root};
use core_api_rs::protos::ProtoCache;
use core_api_rs::specs::{self, PlanOptions};
use core_scripts_rs::faker::FakerSource;
use core_workspace_rs::port::links::{canonical_shared_path, repo_root_for, shared_proto_root};
use core_workspace_rs::port::path::{dirname, relative};
use core_workspace_rs::port::paths::node_id_for;
use core_yaml_rs::Value as Yaml;
use core_yaml_rs::parse::{Mode, parse};
use protocol::{LinkOverrides, MethodChoice, MethodChoices, RequestDraft};

use crate::run_live::{WindowSelection, environment, selector_for};

const PROTO_WARNING_LABEL: &str = "preman: proto not loaded: ";
const COPY_WARNING_LABEL: &str = "preman: copy warning: ";
const BAD_DRAFT: &str = "the draft is not valid YAML";
const LOCATION_SEPARATOR: &str = "/";

#[derive(Default)]
pub struct Protos {
    cache: Mutex<Option<ProtoCache>>,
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
    /// would write for each.
    pub fn list_methods(&self, host: &EngineHost, node_id: Option<&str>) -> Result<MethodChoices, PremanError> {
        let root = host.root();
        let from = node_id
            .map(|node_id| resolve_within_root(root, node_id).map(|file| dirname(&file)))
            .transpose()?;
        let index = self.with_cache(root, ProtoCache::index)?;
        for warning in &index.warnings {
            eprintln!("{PROTO_WARNING_LABEL}{warning}");
        }
        let shared_root = shared_proto_root();
        let repo_root = repo_root_for(root);
        let methods = index
            .methods
            .into_iter()
            .map(|method| MethodChoice {
                spec_label: node_id_for(root, &method.spec),
                schema_location: from
                    .as_deref()
                    .map(|from| location_for(&method.spec, from, &shared_root, repo_root.as_deref())),
                method_path: method.method_path,
                service_name: method.service_name,
                method_name: method.method_name,
                spec: method.spec,
                request_type: method.request_type,
                response_type: method.response_type,
                streaming: method.streaming,
            })
            .collect();
        Ok(MethodChoices {
            methods,
            warnings: index.warnings,
        })
    }

    /// `messageSkeleton`: the tokens are the variable names in play for that environment and node.
    pub fn message_skeleton(
        &self,
        host: &EngineHost,
        method_path: &str,
        environment: Option<&str>,
        at: Option<&str>,
    ) -> Result<String, PremanError> {
        let view = host.variables(environment, at)?;
        let mut tokens: Vec<&str> = view.bindings.iter().map(|binding| binding.key.as_str()).collect();
        tokens.sort_unstable();
        tokens.dedup();
        self.with_cache(host.root(), |cache| cache.skeleton(method_path, &tokens))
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

/// `locationFor`: the canonical shared path when the spec is on a link or in the workspace's own
/// checkout, else a path relative to the request's directory. Always posix: it is committed.
fn location_for(spec: &str, from: &str, shared_root: &str, repo_root: Option<&str>) -> String {
    canonical_shared_path(spec, shared_root, repo_root)
        .unwrap_or_else(|| relative(from, spec).replace(std::path::MAIN_SEPARATOR_STR, LOCATION_SEPARATOR))
}

pub fn plan_options(overrides: Option<&LinkOverrides>) -> Result<PlanOptions, PremanError> {
    Ok(PlanOptions {
        overrides: match overrides {
            Some(overrides) => convert(overrides)?,
            None => Default::default(),
        },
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
fn draft_document(draft: &RequestDraft) -> Result<Yaml, PremanError> {
    match draft {
        RequestDraft::Data { data } => Ok(Yaml::from_json(data)),
        RequestDraft::Text { text } => match parse(text, Mode::Strict) {
            Ok(Yaml::Null) => Ok(Yaml::Map(Default::default())),
            Ok(document) => Ok(document),
            Err(cause) => Err(PremanError::new(BAD_DRAFT).with_details([cause])),
        },
    }
}

/// The page's shape of a value read as core's, or back: both are the same JSON.
pub fn convert<T: serde::Serialize, U: serde::de::DeserializeOwned>(value: &T) -> Result<U, PremanError> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|error| PremanError::new(error.to_string()))
}

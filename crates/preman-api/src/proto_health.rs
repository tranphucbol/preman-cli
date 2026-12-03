//! Whether each declared `.proto` compiles, how many methods it gives, which requests read it and
//! the import roots it compiles with: the Protos pane's rows, and anything else that checks a
//! spec. The compile is [`ProtoCache`]'s, so a spec the method picker already loaded is not
//! compiled again, and a failure reads exactly as `run` reports it (record 085).

use preman_errors::PremanError;
use preman_grpc::schema::proto_load_failure;
use preman_workspace::atomic::bundled_proto_root;
use preman_workspace::discover::require_workspace;
use preman_workspace::resources::load_resources;
use preman_workspace::text::read_utf8;
use preman_yaml::Value as Yaml;
use preman_yaml::parse::{Mode, parse};
use serde::Serialize;

use crate::catalog::{Catalog, NodeKind, Protocol};
use crate::protos::{CachedSpec, ProtoCache, request_proto};
use crate::spec_check::{CheckFailure, CheckLocation};

/// How a spec stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpecState {
    /// It compiles.
    Ok,
    /// It is on disk and does not compile.
    Failed,
    /// It is not on disk, or cannot be read.
    Missing,
}

/// One directory a spec's imports resolve from, in the order they are tried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportRoot {
    pub path: String,
    /// The google protos preman ships, whose path differs per install.
    pub bundled: bool,
    /// Not on disk: a declared include dir whose link this machine lacks (record 090).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

/// A request whose `schema.location` reads the spec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecUser {
    pub node_id: String,
    pub name: String,
}

/// One spec's health.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecHealth {
    /// Absolute, as `.postman/resources.yaml`'s declaration resolves on this machine.
    pub spec: String,
    pub state: SpecState,
    pub methods: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// `run`'s error for it, with where it points: what `preman protos --check` prints.
    pub failure: Option<CheckFailure>,
    pub import_roots: Vec<ImportRoot>,
    pub used_by: Vec<SpecUser>,
}

impl ProtoCache {
    /// Every declared spec's health, in declaration order. With a catalog, `used_by` lists the
    /// gRPC requests that read each spec; without one it is empty, for a caller that only asks
    /// whether the specs compile.
    pub fn health(&mut self, catalog: Option<&Catalog>) -> Result<Vec<SpecHealth>, PremanError> {
        let resources = load_resources(&require_workspace(&self.root)?)?;
        let users = catalog
            .map(|catalog| self.users(catalog))
            .unwrap_or_default();
        Ok(resources
            .specs
            .iter()
            .map(|spec| {
                let mut health = self.check(spec, resources.include_dirs_for(spec));
                health.used_by = users
                    .iter()
                    .filter(|(read, _)| read == spec)
                    .map(|(_, user)| user.clone())
                    .collect();
                health
            })
            .collect())
    }

    /// One spec's health with `include_dirs`, loaded through the cache; `used_by` is empty.
    pub fn check(&mut self, spec: &str, include_dirs: Vec<String>) -> SpecHealth {
        let cached = self.load(spec, &include_dirs);
        spec_health(spec, cached, include_dirs)
    }

    /// Each gRPC request in the catalog with the `.proto` it reads, in catalog order. A file is
    /// re-read only when its mtime moved; one that cannot be read or parsed reads no spec, and
    /// Send reports it.
    fn users(&mut self, catalog: &Catalog) -> Vec<(String, SpecUser)> {
        let requests: Vec<_> = catalog
            .nodes
            .iter()
            .filter(|node| node.kind == NodeKind::Request && node.protocol == Some(Protocol::Grpc))
            .collect();
        self.requests
            .retain(|file, _| requests.iter().any(|node| &node.file == file));
        let mut users = Vec::new();
        for node in requests {
            let Ok(mtime) = std::fs::metadata(&node.file).and_then(|m| m.modified()) else {
                self.requests.remove(&node.file);
                continue;
            };
            let spec = match self.requests.get(&node.file) {
                Some((seen, spec)) if *seen == mtime => spec.clone(),
                _ => {
                    let spec = request_spec(&node.file);
                    self.requests
                        .insert(node.file.clone(), (mtime, spec.clone()));
                    spec
                }
            };
            if let Some(spec) = spec {
                users.push((
                    spec,
                    SpecUser {
                        node_id: node.id.clone(),
                        name: node.name.clone(),
                    },
                ));
            }
        }
        users
    }
}

/// How a spec the cache has loaded stands: the one place a proto's state and failure are built,
/// for the Protos pane's rows and the method picker's alike.
pub(crate) fn spec_health(
    spec: &str,
    cached: &CachedSpec,
    include_dirs: Vec<String>,
) -> SpecHealth {
    let state = match (cached.mtime, &cached.failure) {
        (None, _) => SpecState::Missing,
        (Some(_), Some(_)) => SpecState::Failed,
        (Some(_), None) => SpecState::Ok,
    };
    let failure = cached.failure.clone().map(|cause| {
        let mut failure = CheckFailure::from(proto_load_failure(spec, &include_dirs, cause));
        failure.location = failure.location.map(CheckLocation::with_excerpt);
        failure
    });
    let bundled = bundled_proto_root();
    SpecHealth {
        spec: spec.to_owned(),
        state,
        methods: cached.methods.len(),
        failure,
        import_roots: include_dirs
            .into_iter()
            .map(|path| ImportRoot {
                bundled: bundled == Some(path.as_str()),
                missing: !std::path::Path::new(&path).is_dir(),
                path,
            })
            .collect(),
        used_by: Vec::new(),
    }
}

fn request_spec(file: &str) -> Option<String> {
    let text = read_utf8(file).ok()?;
    let request: Yaml = parse(&text, Mode::Strict).ok()?;
    request_proto(file, &request)
}

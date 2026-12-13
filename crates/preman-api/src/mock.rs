//! The mock server's routes from a workspace (record 122): the requests a selector names, their
//! saved examples, and the variables their URLs use, resolved the way a run resolves them. The
//! command line and the desktop's engine host both build their table here.

use std::collections::HashMap;
use std::path::Path;

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_mock::{Conflict, RouteTable, build_routes, conflicts};
use preman_workspace::collections::{RequestEntry, RunTarget, list_requests};
use preman_workspace::definitions::{GroupDefinition, collection_variables_of};
use preman_workspace::discover::require_workspace;
use preman_workspace::environments::load_globals;
use preman_workspace::request_file::HTTP_KIND;

use crate::select::FAIL_ON_AMBIGUITY;
use crate::selection::{EnvironmentChoice, select_environment, select_target};

/// A workspace's routes as one listener start or one reload reads them.
#[derive(Debug)]
pub struct MockRoutes {
    pub root: String,
    pub table: RouteTable,
    pub conflicts: Vec<Conflict>,
    /// The HTTP requests the selection named, with or without examples.
    pub requests: usize,
}

impl MockRoutes {
    /// The selection's HTTP requests that no route comes from: they have no saved example.
    pub fn without_examples(&self) -> usize {
        let mut routed: Vec<&str> = self
            .table
            .routes
            .iter()
            .map(|route| route.request_file.as_str())
            .collect();
        routed.sort_unstable();
        routed.dedup();
        self.requests.saturating_sub(routed.len())
    }
}

/// Reads `dir`'s workspace: every request, or the request or folder `selector` names (an ambiguous
/// one is an error that lists the candidates), with variables from `environment`, the request's
/// collection and the globals, in the runner's order.
pub fn load_mock_routes(
    dir: &str,
    selector: Option<&str>,
    environment: &EnvironmentChoice,
) -> Result<MockRoutes, PremanError> {
    let ws = require_workspace(dir)?;
    let all = list_requests(&ws)?;
    let requests = match selector {
        None => all,
        Some(given) => match select_target(&all, Some(given), &FAIL_ON_AMBIGUITY)? {
            RunTarget::Request(entry) => vec![entry],
            RunTarget::Group(group) => group.requests,
        },
    };
    let environment = select_environment(&ws, environment, &FAIL_ON_AMBIGUITY)?
        .map(|entry| entry.values)
        .unwrap_or_default();
    let globals = load_globals(&ws)?;
    let collections: HashMap<&str, IndexMap<String, String>> = requests
        .iter()
        .map(|entry| (entry.file.as_str(), collection_variables(entry)))
        .collect();
    // The runner's order: environment over collection over globals.
    let resolve = |entry: &RequestEntry, name: &str| {
        environment
            .get(name)
            .or_else(|| collections.get(entry.file.as_str())?.get(name))
            .or_else(|| globals.get(name))
            .cloned()
    };
    let table = build_routes(Path::new(&ws.root), &requests, &resolve)?;
    let conflicts = conflicts(&table);
    Ok(MockRoutes {
        root: ws.root,
        conflicts,
        requests: requests
            .iter()
            .filter(|entry| entry.kind == HTTP_KIND)
            .count(),
        table,
    })
}

fn collection_variables(entry: &RequestEntry) -> IndexMap<String, String> {
    let ancestors: Vec<GroupDefinition> = entry
        .ancestors
        .iter()
        .map(|ancestor| GroupDefinition::clone(ancestor))
        .collect();
    collection_variables_of(&ancestors)
}

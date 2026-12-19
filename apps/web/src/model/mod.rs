//! The sidebar's, the tab strip's, the request editor's, the response pane's and the run store's
//! logic, free of Dioxus and the DOM so it is tested on the host.

pub mod agents;
pub mod auth;
pub mod body;
pub mod breadcrumb;
pub mod cli;
pub mod code_mock;
pub mod command;
pub mod comments;
pub mod connection;
pub mod destination;
pub mod flow;
pub mod flow_tree;
pub mod format;
pub mod git;
pub mod headers;
pub mod history;
pub mod import;
pub mod kafka;
pub mod log;
pub mod mcp;
pub mod method_field;
pub mod migration;
pub mod mock;
pub mod opening;
pub mod order;
pub mod palette;
#[cfg(test)]
mod perf;
pub mod protos;
pub mod reflection;
pub mod request;
pub mod resources;
pub mod response;
pub mod runs;
pub mod search;
pub mod settings;
pub mod sql;
pub mod stream;
pub mod suggest;
pub mod tabs;
pub mod tokens;
pub mod tree;
pub mod update;

#[cfg(test)]
pub mod tests {
    use protocol::{CatalogNode, CatalogNodeKind, CatalogProtocol};

    fn node(id: &str, kind: CatalogNodeKind, parent: Option<&str>, order: f64, depth: u32) -> CatalogNode {
        CatalogNode {
            id: id.to_owned(),
            kind,
            name: id.to_owned(),
            file: format!("/ws/{id}"),
            parent_id: parent.map(str::to_owned),
            depth,
            order,
            protocol: (kind == CatalogNodeKind::Request).then_some(CatalogProtocol::Http),
            label: (kind == CatalogNodeKind::Request).then(|| "GET".to_owned()),
            auth: None,
        }
    }

    pub fn collection(id: &str, order: f64) -> CatalogNode {
        node(id, CatalogNodeKind::Collection, None, order, 0)
    }

    pub fn folder(id: &str, parent: &str, order: f64, depth: u32) -> CatalogNode {
        node(id, CatalogNodeKind::Folder, Some(parent), order, depth)
    }

    pub fn request(id: &str, parent: &str, order: f64, depth: u32) -> CatalogNode {
        node(id, CatalogNodeKind::Request, Some(parent), order, depth)
    }
}

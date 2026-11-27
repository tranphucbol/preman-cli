//! The sidebar's and the tab strip's logic, free of Dioxus and the DOM so it is tested on the host.

pub mod git;
pub mod order;
pub mod tabs;
pub mod tree;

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

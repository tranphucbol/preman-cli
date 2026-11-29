//! protobufjs' `Namespace.lookup` from `google.protobuf.Any`, the only lookup the `@type`
//! of a request body triggers: the reflection tree rebuilt from a descriptor pool.

use prost_reflect::{DescriptorPool, MessageDescriptor};

const ANY_PATH: [&str; 3] = ["google", "protobuf", "Any"];

/// What a lookup reached.
#[derive(Debug, Clone)]
pub enum Found {
    Message(MessageDescriptor),
    /// A package, enum, service, field, oneof or method: nothing with a `fromObject`.
    Other,
    Nothing,
}

#[derive(Debug)]
enum NodeKind {
    Namespace,
    Message(MessageDescriptor),
    Enum,
    Service,
}

#[derive(Debug)]
struct Node {
    name: String,
    kind: NodeKind,
    parent: Option<usize>,
    /// `nestedArray`: what `_lookupImpl` searches when the first segment misses.
    children: Vec<usize>,
    /// Fields, oneofs or methods: what `get` answers besides nested objects.
    members: Vec<String>,
}

enum Item {
    Node(usize),
    Member,
}

struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    fn build(pool: &DescriptorPool) -> Tree {
        let mut tree = Tree {
            nodes: vec![Node {
                name: String::new(),
                kind: NodeKind::Namespace,
                parent: None,
                children: Vec::new(),
                members: Vec::new(),
            }],
        };
        for file in pool.files() {
            let mut at = 0;
            for segment in file.package_name().split('.').filter(|s| !s.is_empty()) {
                at = match tree.child(at, segment) {
                    Some(existing) => existing,
                    None => tree.add(at, segment, NodeKind::Namespace, Vec::new()),
                };
            }
            for message in file.messages() {
                tree.add_message(at, message);
            }
            for e in file.enums() {
                tree.add(at, e.name(), NodeKind::Enum, Vec::new());
            }
            for service in file.services() {
                let methods = service.methods().map(|m| m.name().to_string()).collect();
                tree.add(at, service.name(), NodeKind::Service, methods);
            }
        }
        tree
    }

    fn add(&mut self, parent: usize, name: &str, kind: NodeKind, members: Vec<String>) -> usize {
        let index = self.nodes.len();
        self.nodes.push(Node {
            name: name.to_string(),
            kind,
            parent: Some(parent),
            children: Vec::new(),
            members,
        });
        self.nodes[parent].children.push(index);
        index
    }

    fn add_message(&mut self, parent: usize, message: MessageDescriptor) {
        if message.is_map_entry() {
            return;
        }
        let members = message
            .fields()
            .map(|f| f.name().to_string())
            .chain(message.oneofs().map(|o| o.name().to_string()))
            .collect();
        let name = message.name().to_string();
        let at = self.add(parent, &name, NodeKind::Message(message.clone()), members);
        for child in message.child_messages() {
            self.add_message(at, child);
        }
        for e in message.child_enums() {
            self.add(at, e.name(), NodeKind::Enum, Vec::new());
        }
    }

    fn child(&self, at: usize, name: &str) -> Option<usize> {
        self.nodes[at]
            .children
            .iter()
            .copied()
            .find(|&c| self.nodes[c].name == name)
    }

    fn is_namespace(&self, at: usize) -> bool {
        !matches!(self.nodes[at].kind, NodeKind::Enum)
    }

    fn get(&self, at: usize, name: &str) -> Option<Item> {
        let node = &self.nodes[at];
        if node.members.iter().any(|m| m == name) {
            return Some(Item::Member);
        }
        self.child(at, name).map(Item::Node)
    }

    /// `_lookupImpl`: the first segment here, else in each nested namespace in turn.
    fn lookup_impl(&self, at: usize, path: &[&str]) -> Option<Item> {
        let (first, rest) = path.split_first()?;
        match self.get(at, first) {
            Some(found) if rest.is_empty() => Some(found),
            Some(Item::Node(node)) if self.is_namespace(node) => self.lookup_impl(node, rest),
            Some(_) => None,
            None => self.nodes[at]
                .children
                .iter()
                .filter(|&&c| self.is_namespace(c))
                .find_map(|&c| self.lookup_impl(c, path)),
        }
    }

    fn walk(&self, path: &[&str]) -> Option<Item> {
        let mut at = 0;
        for (i, segment) in path.iter().enumerate() {
            match self.get(at, segment)? {
                Item::Node(node) => at = node,
                Item::Member => return (i + 1 == path.len()).then_some(Item::Member),
            }
        }
        Some(Item::Node(at))
    }

    fn found(&self, item: Option<Item>) -> Found {
        match item {
            Some(Item::Node(at)) => match &self.nodes[at].kind {
                NodeKind::Message(m) => Found::Message(m.clone()),
                _ => Found::Other,
            },
            Some(Item::Member) => Found::Other,
            None => Found::Nothing,
        }
    }
}

/// `AnyType.lookup(name)`.
pub fn lookup_from_any(pool: &DescriptorPool, name: &str) -> Found {
    let tree = Tree::build(pool);
    let path: Vec<&str> = name.split('.').collect();
    if name == "." {
        return Found::Other;
    }
    if path[0].is_empty() {
        let rest = &path[1..];
        if rest.is_empty() {
            return Found::Other;
        }
        let item = tree.walk(rest).or_else(|| tree.lookup_impl(0, rest));
        return tree.found(item);
    }
    if let Some(item) = tree.walk(&path) {
        return tree.found(Some(item));
    }
    let mut scope = match tree.walk(&ANY_PATH) {
        Some(Item::Node(at)) => Some(at),
        _ => Some(0),
    };
    while let Some(at) = scope {
        if let Some(item) = tree.lookup_impl(at, &path) {
            return tree.found(Some(item));
        }
        scope = tree.nodes[at].parent;
    }
    Found::Nothing
}

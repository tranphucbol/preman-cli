//! `model/palette.ts`: what the command palette is, minus the pixels. A subsequence matcher, the
//! shape of every editor's file finder: `pmecho` finds `payment/Echo`.
//!
//! Hits are char indices, where the original's are UTF-16 indices drawn over code points: the two
//! agree for every label without characters beyond U+FFFF, and here they also agree with what is
//! drawn when there are.

use std::collections::HashMap;

use protocol::engine::MethodChoice;
use protocol::{CatalogNode, CatalogNodeKind, MethodChoices, MethodSource, ProtoOrigin, SpecState};

use crate::model::protos::health_tag;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaletteKind {
    Request,
    Environment,
    Command,
    /// A gRPC method, in the request editor's method picker.
    Method,
    /// A `.proto` in the method picker that gave no methods: it is missing or does not load.
    Proto,
}

impl PaletteKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Environment => "environment",
            Self::Command => "command",
            Self::Method => "method",
            Self::Proto => "proto",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaletteItem {
    pub kind: PaletteKind,
    /// A node id, an environment name, a command's own id, or a proto's path.
    pub id: String,
    pub label: String,
    /// Dimmed trailing context: the folder a request lives in, or what a command does.
    pub detail: Option<String>,
    /// The heading the item sits under while the list is unfiltered: the method picker's file.
    /// A filtered list ranks across headings, so it shows `detail` instead.
    pub group: Option<String>,
    /// What the row says under its heading, where `detail` would repeat the heading.
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaletteRow {
    pub item: PaletteItem,
    pub score: i64,
    /// Char indices in `label` the query matched; empty for an empty query.
    pub hits: Vec<usize>,
    /// The same for `detail`, non-empty only when the query had to reach into the folder chain.
    pub detail_hits: Vec<usize>,
}

/// How many rows are ranked out: well past a screenful, so the bound is on the sort.
pub const PALETTE_LIMIT: usize = 200;
const PATH_SEPARATOR: char = '/';
const BOUNDARIES: [char; 6] = [' ', '/', '-', '_', '.', ':'];
const START_BONUS: i64 = 12;
const BOUNDARY_BONUS: i64 = 8;
const ADJACENT_BONUS: i64 = 6;
const CHARACTER_SCORE: i64 = 1;
const GAP_PENALTY: i64 = 1;

/// `PALETTE_COMMANDS` in `App.tsx`, in the order ties break.
pub const COMMANDS: [(&str, &str, &str); 15] = [
    ("search", "Search the workspace", "⌘⇧F"),
    ("variables", "Variables", "command"),
    ("protos", "Protos", "command"),
    ("sidebar", "Toggle sidebar", "⌘B"),
    ("console", "Toggle console", "command"),
    ("save", "Save", "⌘S"),
    ("send", "Send", "⌘↵"),
    ("open-workspace", "Open workspace…", "⌘⇧O"),
    ("create-workspace", "Create new workspace…", "command"),
    ("migrate", "Migrate from Postman…", "command"),
    ("import", "Import from cURL or grpcurl…", "command"),
    ("copy-command", "Copy as cURL or grpcurl", "command"),
    ("create-environment", "New environment…", "command"),
    ("create-personal-environment", "New personal environment…", "command"),
    ("settings", "Settings", "⌘,"),
];

pub fn commands() -> Vec<PaletteItem> {
    COMMANDS
        .iter()
        .map(|(id, label, detail)| PaletteItem {
            kind: PaletteKind::Command,
            id: (*id).to_owned(),
            label: (*label).to_owned(),
            detail: Some((*detail).to_owned()),
            group: None,
            note: None,
        })
        .collect()
}

/// Everything the palette reaches, commands first, then environments, then requests.
pub fn palette_items<'a>(
    commands: Vec<PaletteItem>,
    environments: impl IntoIterator<Item = &'a str>,
    nodes: &[CatalogNode],
) -> Vec<PaletteItem> {
    let by_id: HashMap<&str, &CatalogNode> = nodes.iter().map(|node| (node.id.as_str(), node)).collect();
    let mut items = commands;
    items.extend(environments.into_iter().map(|name| PaletteItem {
        kind: PaletteKind::Environment,
        id: name.to_owned(),
        label: name.to_owned(),
        detail: Some("environment".to_owned()),
        group: None,
        note: None,
    }));
    items.extend(
        nodes
            .iter()
            .filter(|node| node.kind == CatalogNodeKind::Request)
            .map(|node| PaletteItem {
                kind: PaletteKind::Request,
                id: node.id.clone(),
                label: node.name.clone(),
                detail: Some(parent_path(node, &by_id)),
                group: None,
                note: None,
            }),
    );
    items
}

fn parent_path(node: &CatalogNode, by_id: &HashMap<&str, &CatalogNode>) -> String {
    let mut names = Vec::new();
    let mut parent_id = node.parent_id.as_deref();
    while let Some(id) = parent_id {
        let Some(parent) = by_id.get(id) else {
            break;
        };
        names.push(parent.name.as_str());
        parent_id = parent.parent_id.as_deref();
    }
    names.reverse();
    names.join("/")
}

/// Ranks items against a query, best first; names ahead of locations, ties in the given order.
pub fn rank_palette(items: &[PaletteItem], query: &str, limit: usize) -> Vec<PaletteRow> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return items
            .iter()
            .take(limit)
            .map(|item| PaletteRow {
                item: item.clone(),
                score: 0,
                hits: Vec::new(),
                detail_hits: Vec::new(),
            })
            .collect();
    }
    let needle = fold(trimmed);
    let mut named = Vec::new();
    let mut located = Vec::new();
    for (at, item) in items.iter().enumerate() {
        if let Some((score, hits)) = match_subsequence(&item.label, &needle) {
            named.push((
                at,
                PaletteRow {
                    item: item.clone(),
                    score,
                    hits,
                    detail_hits: Vec::new(),
                },
            ));
        } else if let Some(row) = match_location(item, &needle) {
            located.push((at, row));
        }
    }
    let by_score = |rows: &mut Vec<(usize, PaletteRow)>| {
        rows.sort_by(|(left_at, left), (right_at, right)| right.score.cmp(&left.score).then(left_at.cmp(right_at)));
    };
    by_score(&mut named);
    by_score(&mut located);
    named
        .into_iter()
        .chain(located)
        .take(limit)
        .map(|(_, row)| row)
        .collect()
}

fn match_location(item: &PaletteItem, needle: &[char]) -> Option<PaletteRow> {
    let detail = item.detail.as_deref().filter(|detail| !detail.is_empty())?;
    let (score, hits) = match_subsequence(&format!("{detail}{PATH_SEPARATOR}{}", item.label), needle)?;
    let label_from = detail.chars().count() + 1;
    Some(PaletteRow {
        item: item.clone(),
        score,
        hits: hits
            .iter()
            .filter(|hit| **hit >= label_from)
            .map(|hit| hit - label_from)
            .collect(),
        detail_hits: hits.into_iter().filter(|hit| *hit < label_from - 1).collect(),
    })
}

/// One char per char, so an index into the folded text is an index into the label.
fn fold(text: &str) -> Vec<char> {
    text.chars()
        .map(|character| character.to_lowercase().next().unwrap_or(character))
        .collect()
}

/// Greedy left to right, deliberately not optimal: it agrees with the optimal answer on initials
/// and prefixes, which is what people type.
fn match_subsequence(label: &str, needle: &[char]) -> Option<(i64, Vec<usize>)> {
    let haystack = fold(label);
    let mut hits = Vec::with_capacity(needle.len());
    let mut score = 0_i64;
    let mut cursor = 0_usize;
    let mut previous: Option<usize> = None;
    for character in needle {
        let found = cursor
            + haystack
                .get(cursor..)?
                .iter()
                .position(|candidate| candidate == character)?;
        score += CHARACTER_SCORE;
        if found == 0 {
            score += START_BONUS;
        } else if BOUNDARIES.contains(&haystack[found - 1]) {
            score += BOUNDARY_BONUS;
        }
        if previous.map_or(found == 0, |previous| found == previous + 1) {
            score += ADJACENT_BONUS;
        } else {
            score -= (found - cursor) as i64 * GAP_PENALTY;
        }
        hits.push(found);
        previous = Some(found);
        cursor = found + 1;
    }
    Some((score, hits))
}

/// `methodChoiceId`: the same service is often declared in more than one proto, so the path alone
/// would collide, and choosing would write the first spec's location.
pub fn method_choice_id(choice: &MethodChoice) -> String {
    format!("{}#{}", choice.spec, choice.method_path)
}

/// `useMethodPicker`'s items, grouped by the proto they are in, in the order the engine read the
/// protos: each method path to match, with its proto as the detail a filtered list shows. A proto
/// that gave nothing is a row of its own saying why, so a failure sits where its methods would
/// have, and not in a window banner that outlives the fix. Streaming is offered and refused on
/// send, so it is named rather than left out; so is a proto the workspace does not declare, which
/// choosing offers to declare (record 084).
pub fn method_items(choices: &MethodChoices) -> Vec<PaletteItem> {
    let mut items = Vec::with_capacity(choices.methods.len() + choices.protos.len());
    let mut failed = Vec::new();
    for source in &choices.protos {
        if source.health.state != SpecState::Ok {
            failed.push(failed_item(source));
            continue;
        }
        let group = group_label(source);
        items.extend(
            choices
                .methods
                .iter()
                .filter(|choice| choice.spec == source.health.spec)
                .map(|choice| method_item(choice, Some(group.clone()))),
        );
    }
    // An engine that names no protos still has its methods offered, under no heading.
    items.extend(
        choices
            .methods
            .iter()
            .filter(|choice| !choices.protos.iter().any(|source| source.health.spec == choice.spec))
            .map(|choice| method_item(choice, None)),
    );
    // Last and under a heading of their own: a file's row under another file's heading reads as
    // one of its methods.
    items.append(&mut failed);
    items
}

fn method_item(choice: &MethodChoice, group: Option<String>) -> PaletteItem {
    // First, because a long path is cut at the end and this is what the row must say.
    let mut detail = if choice.undeclared {
        UNDECLARED_DETAIL.to_string()
    } else {
        String::new()
    };
    detail.push_str(&choice.spec_label);
    if choice.streaming {
        detail.push_str(DETAIL_SEPARATOR);
        detail.push_str(STREAMING_NOTE);
    }
    PaletteItem {
        kind: PaletteKind::Method,
        id: method_choice_id(choice),
        label: choice.method_path.clone(),
        detail: Some(detail),
        group,
        note: choice.streaming.then(|| STREAMING_NOTE.to_owned()),
    }
}

/// The heading a proto's methods sit under: its path, and whether it is declared.
fn group_label(source: &MethodSource) -> String {
    if source.origin == ProtoOrigin::Declared {
        source.spec_label.clone()
    } else {
        format!("{}{DETAIL_SEPARATOR}{UNDECLARED_NOTE}", source.spec_label)
    }
}

/// A proto that gave no methods: its path to match, and why in the Protos pane's own words.
fn failed_item(source: &MethodSource) -> PaletteItem {
    let (detail, _) = health_tag(&source.health);
    PaletteItem {
        kind: PaletteKind::Proto,
        id: source.health.spec.clone(),
        label: source.spec_label.clone(),
        note: Some(detail.clone()),
        detail: Some(detail),
        group: Some(FAILED_GROUP.to_owned()),
    }
}

/// What the method picker says above its rows, when its rows alone would leave a dead end.
#[derive(Clone, Debug, PartialEq)]
pub enum PickerNotice {
    /// `.postman/resources.yaml` declares nothing; `found` is what a walk of the checkout offers
    /// to declare instead, its methods listed below. The request's own proto is among them: it
    /// is the one file the request is known to need.
    NoProtos { found: Vec<String> },
    /// Every declared proto is missing or does not load: their rows say why.
    NoneLoads,
    /// The declared protos load and define no service.
    NoServices,
}

pub fn picker_notice(choices: &MethodChoices) -> Option<PickerNotice> {
    if choices.protos.is_empty() && !choices.methods.is_empty() {
        return None;
    }
    let declared: Vec<&MethodSource> = choices
        .protos
        .iter()
        .filter(|source| source.origin == ProtoOrigin::Declared)
        .collect();
    if declared.is_empty() {
        let found = choices
            .protos
            .iter()
            .filter(|source| source.origin != ProtoOrigin::Declared)
            .map(|source| source.health.spec.clone())
            .collect();
        return Some(PickerNotice::NoProtos { found });
    }
    if declared.iter().any(|source| source.health.methods > 0) {
        return None;
    }
    if declared.iter().all(|source| source.health.state != SpecState::Ok) {
        Some(PickerNotice::NoneLoads)
    } else {
        Some(PickerNotice::NoServices)
    }
}

const DETAIL_SEPARATOR: &str = " · ";
/// Said, not hidden: the method is in the proto, and Send refuses it (record 084).
const STREAMING_NOTE: &str = "streaming, not supported";
const UNDECLARED_NOTE: &str = "not declared";
const UNDECLARED_DETAIL: &str = "not declared · ";
/// The heading the protos that gave no methods sit under, each row saying why.
const FAILED_GROUP: &str = "Not loaded";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};
    use protocol::SpecHealth;

    fn item(kind: PaletteKind, label: &str, detail: Option<&str>) -> PaletteItem {
        PaletteItem {
            kind,
            id: label.to_owned(),
            label: label.to_owned(),
            detail: detail.map(str::to_owned),
            group: None,
            note: None,
        }
    }

    #[test]
    fn given_an_empty_query_when_ranked_then_the_order_is_kept() {
        let items = vec![
            item(PaletteKind::Command, "Save", None),
            item(PaletteKind::Request, "Echo", None),
        ];
        let rows = rank_palette(&items, "  ", PALETTE_LIMIT);
        assert_eq!(
            rows.iter().map(|row| row.item.label.as_str()).collect::<Vec<_>>(),
            ["Save", "Echo"]
        );
        assert!(rows[0].hits.is_empty());
    }

    #[test]
    fn given_a_prefix_when_ranked_then_it_beats_a_scattered_match() {
        let items = vec![
            item(PaletteKind::Request, "Deep Echo", None),
            item(PaletteKind::Request, "Echo", None),
        ];
        let rows = rank_palette(&items, "ec", PALETTE_LIMIT);
        assert_eq!(rows[0].item.label, "Echo");
        assert_eq!(rows[0].hits, [0, 1]);
        // Greedy: the first `e` of `Deep`, then the next `c`.
        assert_eq!(rows[1].hits, [1, 6]);
    }

    #[test]
    fn given_the_folder_in_the_query_when_ranked_then_the_hits_split_at_the_separator() {
        let items = vec![item(PaletteKind::Request, "Echo", Some("payment"))];
        let rows = rank_palette(&items, "pmecho", PALETTE_LIMIT);
        assert_eq!(rows.len(), 1);
        // Greedy, as Electron's: the `e` of `payment` is taken before the `E` of `Echo`.
        assert_eq!(rows[0].detail_hits, [0, 3, 4]);
        assert_eq!(rows[0].hits, [1, 2, 3]);
    }

    #[test]
    fn given_a_name_match_and_a_location_match_when_ranked_then_the_name_comes_first() {
        let items = vec![
            item(PaletteKind::Request, "Ping", Some("echo")),
            item(PaletteKind::Request, "Echo it", None),
        ];
        let rows = rank_palette(&items, "echo", PALETTE_LIMIT);
        assert_eq!(rows[0].item.label, "Echo it");
        assert_eq!(rows[1].item.label, "Ping");
    }

    #[test]
    fn given_no_match_when_ranked_then_nothing_comes_back() {
        let items = vec![item(PaletteKind::Command, "Save", Some("⌘S"))];
        assert!(rank_palette(&items, "zz", PALETTE_LIMIT).is_empty());
    }

    #[test]
    fn given_a_catalog_when_items_are_built_then_requests_carry_their_folder_chain() {
        let nodes = vec![
            collection("c", 0.0),
            folder("f", "c", 0.0, 1),
            request("r", "f", 0.0, 2),
        ];
        let items = palette_items(commands(), ["dev"], &nodes);
        assert_eq!(items.len(), COMMANDS.len() + 2);
        let environment = &items[COMMANDS.len()];
        assert_eq!(environment.kind, PaletteKind::Environment);
        let last = &items[COMMANDS.len() + 1];
        assert_eq!(last.kind, PaletteKind::Request);
        assert_eq!(last.detail.as_deref(), Some("c/f"));
    }

    fn choice(method_path: &str, spec: &str, streaming: bool) -> MethodChoice {
        MethodChoice {
            method_path: method_path.to_owned(),
            service_name: String::new(),
            method_name: String::new(),
            spec: spec.to_owned(),
            spec_label: format!("src/main/proto/{spec}"),
            request_type: String::new(),
            response_type: String::new(),
            streaming,
            schema_location: None,
            undeclared: false,
        }
    }

    fn source(spec: &str, origin: ProtoOrigin, methods: usize, state: SpecState) -> MethodSource {
        MethodSource {
            spec_label: format!("src/main/proto/{spec}"),
            origin,
            health: SpecHealth {
                spec: spec.to_owned(),
                state,
                methods,
                failure: None,
                import_roots: Vec::new(),
                used_by: Vec::new(),
            },
        }
    }

    fn choices(methods: Vec<MethodChoice>, protos: Vec<MethodSource>) -> MethodChoices {
        MethodChoices {
            methods,
            warnings: Vec::new(),
            protos,
        }
    }

    /// Methods with no protos named, as the sample engine once answered.
    fn bare(methods: Vec<MethodChoice>) -> MethodChoices {
        choices(methods, Vec::new())
    }

    #[test]
    fn given_methods_when_made_items_then_the_spec_keys_them_and_streaming_is_said() {
        let items = method_items(&bare(vec![
            choice("test.echo.EchoService.Echo", "echo.proto", false),
            choice("test.echo.EchoService.Echo", "copy.proto", true),
        ]));
        assert_eq!(items[0].id, "echo.proto#test.echo.EchoService.Echo");
        assert_eq!(items[0].kind, PaletteKind::Method);
        assert_eq!(items[0].detail.as_deref(), Some("src/main/proto/echo.proto"));
        assert_eq!(items[1].id, "copy.proto#test.echo.EchoService.Echo");
        assert_eq!(
            items[1].detail.as_deref(),
            Some("src/main/proto/copy.proto · streaming, not supported")
        );
        assert_eq!(items[1].note.as_deref(), Some("streaming, not supported"));
    }

    #[test]
    fn given_a_method_from_an_undeclared_proto_when_made_an_item_then_the_detail_says_so() {
        let items = method_items(&bare(vec![MethodChoice {
            undeclared: true,
            ..choice("test.echo.StreamingService.Watch", "streaming.proto", true)
        }]));
        assert_eq!(
            items[0].detail.as_deref(),
            Some("not declared · src/main/proto/streaming.proto · streaming, not supported")
        );
    }

    #[test]
    fn given_two_protos_when_made_items_then_methods_group_under_their_file_in_the_order_read() {
        let items = method_items(&choices(
            vec![
                choice("a.Alpha.Call", "z.proto", false),
                choice("b.Beta.Call", "a.proto", false),
                MethodChoice {
                    undeclared: true,
                    ..choice("c.Own.Call", "own.proto", false)
                },
            ],
            vec![
                source("a.proto", ProtoOrigin::Declared, 1, SpecState::Ok),
                source("z.proto", ProtoOrigin::Declared, 1, SpecState::Ok),
                source("own.proto", ProtoOrigin::Request, 1, SpecState::Ok),
            ],
        ));
        assert_eq!(
            items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(),
            ["b.Beta.Call", "a.Alpha.Call", "c.Own.Call"]
        );
        assert_eq!(items[0].group.as_deref(), Some("src/main/proto/a.proto"));
        assert_eq!(items[0].note, None);
        assert_eq!(
            items[2].group.as_deref(),
            Some("src/main/proto/own.proto · not declared")
        );
    }

    #[test]
    fn given_a_proto_that_does_not_load_when_made_items_then_it_is_a_row_naming_the_place() {
        let mut broken = source("broken.proto", ProtoOrigin::Declared, 0, SpecState::Failed);
        broken.health.failure = Some(protocol::SchemaFailure {
            message: "failed to load broken.proto".to_owned(),
            details: Vec::new(),
            location: Some(protocol::FailureLocation {
                file: "broken.proto".to_owned(),
                line: Some(4),
                column: Some(9),
            }),
            suggestion: None,
        });
        let items = method_items(&choices(
            vec![choice("a.Alpha.Call", "a.proto", false)],
            vec![
                broken,
                source("a.proto", ProtoOrigin::Declared, 1, SpecState::Ok),
                source("gone.proto", ProtoOrigin::Declared, 0, SpecState::Missing),
            ],
        ));
        // After the methods, under their own heading, whatever order they were read in.
        assert_eq!(items[0].label, "a.Alpha.Call");
        assert_eq!(items[1].kind, PaletteKind::Proto);
        assert_eq!(items[1].id, "broken.proto");
        assert_eq!(items[1].label, "src/main/proto/broken.proto");
        assert_eq!(items[1].detail.as_deref(), Some("failed · 4:9"));
        assert_eq!(items[1].group.as_deref(), Some(FAILED_GROUP));
        assert_eq!(items[2].detail.as_deref(), Some("missing"));
        assert_eq!(items[2].group.as_deref(), Some(FAILED_GROUP));
    }

    #[test]
    fn given_no_declared_proto_when_noticed_then_what_was_found_is_offered() {
        let found = choices(
            vec![
                MethodChoice {
                    undeclared: true,
                    ..choice("a.Alpha.Call", "a.proto", false)
                },
                MethodChoice {
                    undeclared: true,
                    ..choice("b.Beta.Call", "b.proto", false)
                },
            ],
            vec![
                source("b.proto", ProtoOrigin::Request, 1, SpecState::Ok),
                source("a.proto", ProtoOrigin::Found, 1, SpecState::Ok),
            ],
        );
        assert_eq!(
            picker_notice(&found),
            Some(PickerNotice::NoProtos {
                found: vec!["b.proto".to_owned(), "a.proto".to_owned()]
            })
        );
        assert_eq!(
            picker_notice(&choices(Vec::new(), Vec::new())),
            Some(PickerNotice::NoProtos { found: Vec::new() })
        );
    }

    #[test]
    fn given_declared_protos_without_methods_when_noticed_then_the_cause_is_told_apart() {
        let failed = choices(
            Vec::new(),
            vec![source("a.proto", ProtoOrigin::Declared, 0, SpecState::Failed)],
        );
        assert_eq!(picker_notice(&failed), Some(PickerNotice::NoneLoads));
        let empty = choices(
            Vec::new(),
            vec![source("common.proto", ProtoOrigin::Declared, 0, SpecState::Ok)],
        );
        assert_eq!(picker_notice(&empty), Some(PickerNotice::NoServices));
        let fine = choices(
            vec![choice("a.Alpha.Call", "a.proto", false)],
            vec![source("a.proto", ProtoOrigin::Declared, 1, SpecState::Ok)],
        );
        assert_eq!(picker_notice(&fine), None);
        assert_eq!(
            picker_notice(&bare(vec![choice("a.Alpha.Call", "a.proto", false)])),
            None
        );
    }

    #[test]
    fn given_the_fixtures_methods_when_filtered_then_they_rank_and_highlight_as_electron() {
        let items = method_items(&bare(vec![
            choice("test.echo.EchoService.Echo", "echo.proto", false),
            choice("test.echo.EchoService.Ping", "echo.proto", false),
        ]));
        let rows = rank_palette(&items, "ec", PALETTE_LIMIT);
        assert_eq!(
            rows.iter().map(|row| row.item.label.as_str()).collect::<Vec<_>>(),
            ["test.echo.EchoService.Echo", "test.echo.EchoService.Ping"]
        );
        // Greedy, as the screenshot of Electron's picker shows: `t[e]st.e[c]ho`.
        assert_eq!(rows[0].hits, [1, 6]);
        let rows = rank_palette(&items, "ping", PALETTE_LIMIT);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].item.label, "test.echo.EchoService.Ping");
        assert!(rank_palette(&items, "echozzz", PALETTE_LIMIT).is_empty());
    }
}

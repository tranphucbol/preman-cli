//! Drop planning: what a drag in the tree turns into before anything touches a file. Port of
//! `packages/desktop/src/renderer/model/order.ts` (`orderBetween`, `resolveDrop`); an empty `ops`
//! is the refusal.

use protocol::{CatalogNode, CatalogNodeKind, MutateOp, ORDER_ABSENT, ORDER_STEP};
use std::collections::{BTreeMap, HashMap};

const FIRST_SLOT: f64 = 1.0;
const MIN_GAP: f64 = 1.0;
const HALF: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropSide {
    Before,
    After,
    Inside,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DropPlan {
    /// What the drop did, which differs from where the pointer was when a request was the target
    /// of an "inside": a request holds nothing, so that means "after".
    pub side: DropSide,
    pub ops: Vec<MutateOp>,
}

fn refuse(side: DropSide) -> DropPlan {
    DropPlan { side, ops: Vec::new() }
}

fn contains(by_id: &HashMap<&str, &CatalogNode>, ancestor_id: &str, node_id: &str) -> bool {
    let mut cursor = by_id.get(node_id).and_then(|node| node.parent_id.as_deref());
    while let Some(id) = cursor {
        if id == ancestor_id {
            return true;
        }
        cursor = by_id.get(id).and_then(|node| node.parent_id.as_deref());
    }
    false
}

#[expect(clippy::cast_precision_loss, reason = "sibling positions are far below 2^53")]
fn slot_at(position: usize) -> f64 {
    (position as f64 + FIRST_SLOT) * ORDER_STEP
}

/// A number strictly between two siblings' orders, or `None` when there is no integer between
/// them and the siblings must be renumbered.
pub fn order_between(prev: Option<f64>, next: Option<f64>) -> Option<f64> {
    let below = next.filter(|order| *order != ORDER_ABSENT);
    let Some(prev) = prev else {
        return match below {
            None => Some(ORDER_STEP),
            Some(below) if below > ORDER_STEP => Some(below - ORDER_STEP),
            Some(below) if below > MIN_GAP => Some((below / HALF).floor()),
            Some(_) => None,
        };
    };
    if prev == ORDER_ABSENT {
        return None;
    }
    let Some(below) = below else {
        let after = prev + ORDER_STEP;
        return (after < ORDER_ABSENT).then_some(after);
    };
    let gap = below - prev;
    (gap > MIN_GAP).then(|| prev + (gap / HALF).floor())
}

/// `planDuplicate`: where a copy of `target_id` lands, directly below the original. Never refuses:
/// the worst case is no order at all, which core reads as last. `reorder` runs first, and only when
/// the gap below the original was exhausted.
#[derive(Debug, Clone, PartialEq)]
pub struct DuplicatePlan {
    pub order: Option<f64>,
    pub reorder: Vec<MutateOp>,
}

pub fn plan_duplicate(nodes: &[CatalogNode], target_id: &str) -> DuplicatePlan {
    let unplaced = DuplicatePlan {
        order: None,
        reorder: Vec::new(),
    };
    let Some(target) = nodes.iter().find(|node| node.id == target_id) else {
        return unplaced;
    };
    let siblings: Vec<&CatalogNode> = nodes.iter().filter(|node| node.parent_id == target.parent_id).collect();
    let Some(target_at) = siblings.iter().position(|node| node.id == target_id) else {
        return unplaced;
    };
    let next = siblings.get(target_at + 1).map(|node| node.order);
    if let Some(slot) = order_between(Some(target.order), next) {
        return DuplicatePlan {
            order: Some(slot),
            reorder: Vec::new(),
        };
    }
    let order_by_id = siblings
        .iter()
        .enumerate()
        .map(|(position, node)| {
            let position = if position <= target_at { position } else { position + 1 };
            (node.id.clone(), slot_at(position))
        })
        .collect();
    DuplicatePlan {
        order: Some(slot_at(target_at + 1)),
        reorder: vec![MutateOp::Reorder { order_by_id }],
    }
}

/// The writes that put `dragged_id` before, after or inside `over_id`.
pub fn resolve_drop(nodes: &[CatalogNode], dragged_id: &str, over_id: &str, side: DropSide) -> DropPlan {
    let by_id: HashMap<&str, &CatalogNode> = nodes.iter().map(|node| (node.id.as_str(), node)).collect();
    let (Some(dragged), Some(over)) = (by_id.get(dragged_id), by_id.get(over_id)) else {
        return refuse(side);
    };
    if dragged_id == over_id {
        return refuse(side);
    }
    let side = if side == DropSide::Inside && over.kind == CatalogNodeKind::Request {
        DropSide::After
    } else {
        side
    };
    if side == DropSide::Inside {
        plan_inside(&by_id, dragged, over)
    } else {
        plan_beside(nodes, &by_id, dragged, over, side)
    }
}

fn plan_inside(by_id: &HashMap<&str, &CatalogNode>, dragged: &CatalogNode, over: &CatalogNode) -> DropPlan {
    let side = DropSide::Inside;
    if dragged.parent_id.as_deref() == Some(over.id.as_str()) || contains(by_id, &dragged.id, &over.id) {
        return refuse(side);
    }
    DropPlan {
        side,
        ops: vec![MutateOp::Move {
            target_id: dragged.id.clone(),
            parent_id: over.id.clone(),
            order: None,
        }],
    }
}

fn plan_beside(
    nodes: &[CatalogNode],
    by_id: &HashMap<&str, &CatalogNode>,
    dragged: &CatalogNode,
    over: &CatalogNode,
    side: DropSide,
) -> DropPlan {
    let parent_id = over.parent_id.as_deref();
    if let Some(parent) = parent_id
        && (parent == dragged.id || contains(by_id, &dragged.id, parent))
    {
        return refuse(side);
    }
    let siblings: Vec<&CatalogNode> = nodes
        .iter()
        .filter(|node| node.parent_id.as_deref() == parent_id)
        .collect();
    let sequence: Vec<&CatalogNode> = siblings.iter().copied().filter(|node| node.id != dragged.id).collect();
    let Some(over_at) = sequence.iter().position(|node| node.id == over.id) else {
        return refuse(side);
    };
    let insert_at = if side == DropSide::Before { over_at } else { over_at + 1 };
    let prev = insert_at
        .checked_sub(1)
        .and_then(|at| sequence.get(at))
        .map(|node| node.order);
    let slot = order_between(prev, sequence.get(insert_at).map(|node| node.order));

    if dragged.parent_id.as_deref() == parent_id {
        if siblings.iter().position(|node| node.id == dragged.id) == Some(insert_at) {
            return refuse(side);
        }
        let order_by_id = match slot {
            Some(slot) => BTreeMap::from([(dragged.id.clone(), slot)]),
            None => {
                let mut fin = sequence;
                fin.insert(insert_at, dragged);
                fin.iter()
                    .enumerate()
                    .map(|(position, node)| (node.id.clone(), slot_at(position)))
                    .collect()
            }
        };
        return DropPlan {
            side,
            ops: vec![MutateOp::Reorder { order_by_id }],
        };
    }
    let Some(parent_id) = parent_id else {
        return refuse(side);
    };
    let moved = |order| MutateOp::Move {
        target_id: dragged.id.clone(),
        parent_id: parent_id.to_owned(),
        order: Some(order),
    };
    if let Some(slot) = slot {
        return DropPlan {
            side,
            ops: vec![moved(slot)],
        };
    }
    let order_by_id = sequence
        .iter()
        .enumerate()
        .map(|(position, node)| {
            let position = if position < insert_at { position } else { position + 1 };
            (node.id.clone(), slot_at(position))
        })
        .collect();
    DropPlan {
        side,
        ops: vec![MutateOp::Reorder { order_by_id }, moved(slot_at(insert_at))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};

    fn three_in_a_row() -> Vec<CatalogNode> {
        vec![
            collection("alpha", ORDER_STEP),
            request("alpha/one", "alpha", ORDER_STEP, 1),
            request("alpha/two", "alpha", ORDER_STEP * 2.0, 1),
            request("alpha/three", "alpha", ORDER_STEP * 3.0, 1),
        ]
    }

    fn reorder(op: &MutateOp) -> &BTreeMap<String, f64> {
        match op {
            MutateOp::Reorder { order_by_id } => order_by_id,
            other => panic!("expected a reorder, got {other:?}"),
        }
    }

    #[test]
    fn given_gaps_when_ordered_between_then_the_typescript_answers_come_back() {
        assert_eq!(order_between(Some(ORDER_STEP), Some(ORDER_STEP * 2.0)), Some(1500.0));
        assert_eq!(order_between(Some(7.0), Some(8.0)), None);
        assert_eq!(order_between(None, Some(4000.0)), Some(3000.0));
        assert_eq!(order_between(None, Some(5.0)), Some(2.0));
        assert_eq!(order_between(Some(2000.0), None), Some(3000.0));
        assert_eq!(order_between(None, None), Some(ORDER_STEP));
        assert_eq!(order_between(Some(ORDER_ABSENT), None), None);
        assert!(order_between(None, Some(ORDER_ABSENT)).is_some());
    }

    #[test]
    fn given_room_below_when_a_duplicate_is_planned_then_the_copy_lands_in_the_gap() {
        let plan = plan_duplicate(&three_in_a_row(), "alpha/one");
        assert_eq!(plan.order, Some(1500.0));
        assert!(plan.reorder.is_empty());
        assert_eq!(plan_duplicate(&three_in_a_row(), "alpha/three").order, Some(4000.0));
        assert_eq!(plan_duplicate(&three_in_a_row(), "missing").order, None);
    }

    #[test]
    fn given_no_room_below_when_a_duplicate_is_planned_then_the_siblings_open_a_hole() {
        let nodes = vec![
            collection("alpha", ORDER_STEP),
            request("alpha/one", "alpha", 1.0, 1),
            request("alpha/two", "alpha", 2.0, 1),
        ];
        let plan = plan_duplicate(&nodes, "alpha/one");
        assert_eq!(plan.order, Some(2000.0));
        assert_eq!(
            reorder(&plan.reorder[0]),
            &BTreeMap::from([("alpha/one".to_owned(), 1000.0), ("alpha/two".to_owned(), 3000.0)])
        );
    }

    #[test]
    fn given_a_drop_into_a_gap_when_planned_then_one_order_is_rewritten() {
        let plan = resolve_drop(&three_in_a_row(), "alpha/three", "alpha/one", DropSide::After);
        assert_eq!(plan.side, DropSide::After);
        assert_eq!(
            reorder(&plan.ops[0]),
            &BTreeMap::from([("alpha/three".to_owned(), 1500.0)])
        );
    }

    #[test]
    fn given_no_room_when_planned_then_every_sibling_is_renumbered() {
        let nodes = vec![
            collection("alpha", ORDER_STEP),
            request("alpha/one", "alpha", 1.0, 1),
            request("alpha/two", "alpha", 2.0, 1),
            request("alpha/three", "alpha", 3.0, 1),
        ];
        let plan = resolve_drop(&nodes, "alpha/three", "alpha/one", DropSide::After);
        assert_eq!(
            reorder(&plan.ops[0]),
            &BTreeMap::from([
                ("alpha/one".to_owned(), 1000.0),
                ("alpha/three".to_owned(), 2000.0),
                ("alpha/two".to_owned(), 3000.0),
            ])
        );
    }

    #[test]
    fn given_refused_drops_when_planned_then_ops_are_empty() {
        let nodes = three_in_a_row();
        assert!(
            resolve_drop(&nodes, "alpha/two", "alpha/one", DropSide::After)
                .ops
                .is_empty()
        );
        assert!(
            resolve_drop(&nodes, "alpha/two", "alpha/two", DropSide::Before)
                .ops
                .is_empty()
        );
        assert!(
            resolve_drop(&nodes, "alpha/ghost", "alpha/one", DropSide::After)
                .ops
                .is_empty()
        );
        assert!(
            resolve_drop(&nodes, "alpha/one", "alpha", DropSide::Inside)
                .ops
                .is_empty()
        );
        let nested = vec![
            collection("alpha", ORDER_STEP),
            folder("alpha/outer", "alpha", ORDER_STEP, 1),
            folder("alpha/outer/inner", "alpha/outer", ORDER_STEP, 2),
            request("alpha/outer/inner/leaf", "alpha/outer/inner", ORDER_STEP, 3),
        ];
        assert!(
            resolve_drop(&nested, "alpha/outer", "alpha/outer/inner", DropSide::Inside)
                .ops
                .is_empty()
        );
        assert!(
            resolve_drop(&nested, "alpha/outer", "alpha/outer/inner/leaf", DropSide::Before)
                .ops
                .is_empty()
        );
        let roots = vec![
            collection("alpha", ORDER_STEP),
            request("alpha/one", "alpha", ORDER_STEP, 1),
            collection("beta", ORDER_STEP * 2.0),
        ];
        assert!(
            resolve_drop(&roots, "alpha/one", "beta", DropSide::After)
                .ops
                .is_empty()
        );
    }

    #[test]
    fn given_moves_when_planned_then_they_carry_the_right_parent_and_order() {
        let nodes = vec![
            collection("alpha", ORDER_STEP),
            folder("alpha/inner", "alpha", ORDER_STEP, 1),
            request("alpha/one", "alpha", ORDER_STEP * 2.0, 1),
        ];
        let inside = resolve_drop(&nodes, "alpha/one", "alpha/inner", DropSide::Inside);
        assert_eq!(
            inside.ops,
            vec![MutateOp::Move {
                target_id: "alpha/one".to_owned(),
                parent_id: "alpha/inner".to_owned(),
                order: None
            }]
        );
        let onto_request = resolve_drop(&three_in_a_row(), "alpha/three", "alpha/one", DropSide::Inside);
        assert_eq!(onto_request.side, DropSide::After);

        let crowded = vec![
            collection("alpha", ORDER_STEP),
            folder("alpha/inner", "alpha", ORDER_STEP, 1),
            request("alpha/inner/first", "alpha/inner", 1.0, 2),
            request("alpha/inner/second", "alpha/inner", 2.0, 2),
            request("alpha/loose", "alpha", ORDER_STEP * 2.0, 1),
        ];
        let plan = resolve_drop(&crowded, "alpha/loose", "alpha/inner/first", DropSide::After);
        assert_eq!(plan.ops.len(), 2);
        let holes = reorder(&plan.ops[0]);
        assert_eq!(holes["alpha/inner/first"], 1000.0);
        assert_eq!(holes["alpha/inner/second"], 3000.0);
        assert!(matches!(
            plan.ops[1],
            MutateOp::Move {
                order: Some(2000.0),
                ..
            }
        ));
    }
}

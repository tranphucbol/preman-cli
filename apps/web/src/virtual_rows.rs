//! A list of rows of which only those in view are in the document: a stream's events, a Kafka
//! read's records.
//!
//! Virtualized as Electron's stream viewer was: a collapsed row is estimated at the density's row
//! height plus its rule, an expanded row reports its measured height, and only the rows in view
//! and `OVERSCAN` either side are painted. Heights are keyed by the row's own key, so an expanded
//! row keeps its size while newer rows arrive above it.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;

use crate::model::stream::row_window;
use crate::shell::AppearanceStore;

const OVERSCAN: usize = 12;
/// The `border-b` under each row, which the density's row height does not include.
const ROW_RULE_PX: f64 = 1.0;
/// Until the list reports its size: enough rows for any window the app opens at.
const FALLBACK_VIEWPORT_PX: f64 = 1200.0;

/// `keys` name the rows in the order they are drawn; `row` paints the one at an index. A row
/// whose key is in `expanded` is measured; every other row is one density row tall.
#[component]
pub fn VirtualRows(
    keys: Vec<String>,
    expanded: ReadSignal<HashSet<String>>,
    row: Callback<usize, Element>,
    #[props(default)] id: Option<&'static str>,
) -> Element {
    let mut measured = use_signal(HashMap::<String, f64>::new);
    let mut scroll_top = use_signal(|| 0.0_f64);
    let mut viewport = use_signal(|| FALLBACK_VIEWPORT_PX);
    let appearance = use_context::<AppearanceStore>();
    let estimate = appearance.preferences.read().density.tokens().row + ROW_RULE_PX;
    let heights: Vec<f64> = {
        let open = expanded.read();
        let sizes = measured.read();
        keys.iter()
            .map(|key| match open.contains(key) {
                true => sizes.get(key).copied().unwrap_or(estimate),
                false => estimate,
            })
            .collect()
    };
    let window = row_window(&heights, scroll_top(), viewport(), OVERSCAN);
    rsx! {
        div {
            id,
            class: "min-h-0 flex-1 overflow-y-auto overscroll-contain",
            onscroll: move |event| scroll_top.set(event.data().scroll_top()),
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    viewport.set(size.height);
                }
            },
            div { class: "relative w-full", style: "height: {window.total}px",
                for index in window.first..window.last {
                    div {
                        key: "{keys[index]}",
                        class: "absolute top-0 left-0 w-full",
                        style: "transform: translateY({window.tops[index]}px)",
                        onresize: {
                            let key = keys[index].clone();
                            move |event: Event<ResizeData>| {
                                // Only an open row can differ from the estimate.
                                if let Ok(size) = event.data().get_border_box_size()
                                    && expanded.peek().contains(&key)
                                    && measured.peek().get(&key) != Some(&size.height)
                                {
                                    measured.write().insert(key.clone(), size.height);
                                }
                            }
                        },
                        {row.call(index)}
                    }
                }
            }
        }
    }
}

//! A fold that opens and shuts by height, as the console's call detail does: mounted when it
//! opens, unmounted only once its shut has run. The sidebar's lower sections and the agent and
//! request folds inside Agents share it.
//!
//! Only a change animates. A fold that is open when it first renders (on launch, a workspace
//! switch, an agent's first call) appears as it is: nothing was toggled, so nothing moves.

use dioxus::prelude::*;

use crate::{dom, motion};

#[derive(Clone, Copy)]
pub struct Fold {
    present: Signal<bool>,
    element: Signal<Option<web_sys::Element>>,
    shutting: Signal<Option<motion::Running>>,
    turn: Signal<u32>,
    /// The next mount is an opening, not a first render.
    opening: Signal<bool>,
    moving: Signal<bool>,
}

pub fn use_fold(open: bool) -> Fold {
    let mut fold = Fold {
        present: use_signal(|| open),
        element: use_signal(|| None),
        shutting: use_signal(|| None),
        turn: use_signal(|| 0),
        opening: use_signal(|| false),
        moving: use_signal(|| false),
    };
    use_effect(use_reactive!(|open| {
        let turn = *fold.turn.peek() + 1;
        fold.turn.set(turn);
        if open {
            // Opened again mid-shut: stop the shut and open the rows still mounted.
            let shut = fold.shutting.write().take();
            if let Some(running) = shut {
                running.cancel();
                let opening = fold.element.peek().as_ref().and_then(motion::open_height);
                fold.settle(turn, opening);
            } else if !*fold.present.peek() {
                fold.opening.set(true);
                fold.moving.set(true);
                fold.present.set(true);
            }
        } else if *fold.present.peek() {
            let element = fold.element.peek().clone();
            fold.shutting.set(element.as_ref().and_then(motion::shut_height));
            fold.moving.set(true);
            spawn(async move {
                dom::sleep(motion::DETAIL_MS).await;
                if *fold.turn.peek() == turn {
                    fold.shutting.set(None);
                    fold.element.set(None);
                    fold.moving.set(false);
                    fold.present.set(false);
                }
            });
        }
    }));
    fold
}

impl Fold {
    /// Whether the rows are mounted: open, or still shutting.
    pub fn present(&self) -> bool {
        (self.present)()
    }

    /// Whether the fold is changing height. A scrolling list clips instead while it does, so a
    /// scrollbar does not flash on rows that are only passing through.
    pub fn moving(&self) -> bool {
        (self.moving)()
    }

    /// The rows' wrapper mounted: it opens from nothing when a toggle mounted it.
    pub fn mounted(mut self, event: &MountedEvent) {
        let element = dom::element_of(&event.data());
        if *self.opening.peek() {
            self.opening.set(false);
            let opening = element.as_ref().and_then(motion::open_height);
            self.settle(*self.turn.peek(), opening);
        }
        self.element.set(element);
    }

    fn settle(mut self, turn: u32, opening: Option<motion::Running>) {
        spawn(async move {
            dom::sleep(motion::DETAIL_MS).await;
            if *self.turn.peek() == turn {
                if let Some(opening) = opening {
                    opening.finish();
                }
                self.moving.set(false);
            }
        });
    }
}

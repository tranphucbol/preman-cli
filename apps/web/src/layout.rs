//! Where the window's dividers are, and where they were left: `useDefaultLayout` in `App.tsx` and
//! `RunnerPane.tsx`. One store for every split, so a share outlives the pane it sizes (the
//! exchange is remounted with every tab) and the next launch opens on the same arrangement.

use dioxus::prelude::*;
use protocol::session::{Layout, SidebarSections};

use crate::bridge;
use crate::dom;

/// `App.tsx`'s `SIDEBAR_OPEN`, `SIDEBAR_MIN` and `SIDEBAR_MAX`, as shares of the row.
pub const SIDEBAR_DEFAULT: f64 = 0.22;
pub const SIDEBAR_MIN: f64 = 0.14;
pub const SIDEBAR_MAX: f64 = 0.40;
pub const CONSOLE_DEFAULT: f64 = 0.30;
pub const REQUEST_DEFAULT: f64 = 0.55;
pub const COMMAND_DEFAULT: f64 = 1.0 / 3.0;
pub const RUNNER_LIST_DEFAULT: f64 = 0.38;
/// A drag writes a share on every pointer move; the file is written once it settles.
const SAVE_SETTLE_MS: u32 = 400;

#[derive(Clone, Copy)]
pub struct LayoutStore {
    pub sidebar: Signal<f64>,
    pub sidebar_open: Signal<bool>,
    pub console: Signal<f64>,
    pub request: Signal<f64>,
    pub command: Signal<f64>,
    pub runner: Signal<f64>,
    pub sections: Signal<SidebarSections>,
}

impl LayoutStore {
    pub fn new(layout: &Layout) -> Self {
        Self {
            sidebar: Signal::new(layout.sidebar.map_or(SIDEBAR_DEFAULT, sidebar_share)),
            sidebar_open: Signal::new(layout.sidebar_open.unwrap_or(true)),
            console: Signal::new(layout.console.unwrap_or(CONSOLE_DEFAULT)),
            request: Signal::new(layout.request.unwrap_or(REQUEST_DEFAULT)),
            command: Signal::new(layout.command.unwrap_or(COMMAND_DEFAULT)),
            runner: Signal::new(layout.runner.unwrap_or(RUNNER_LIST_DEFAULT)),
            sections: Signal::new(layout.sections.unwrap_or_default()),
        }
    }
}

/// The sidebar's share, kept between its floor and its ceiling.
pub fn sidebar_share(share: f64) -> f64 {
    share.clamp(SIDEBAR_MIN, SIDEBAR_MAX)
}

/// Writes the layout back whenever a divider or a pane's open state settles.
pub fn use_layout_persistence(layout: LayoutStore, console_open: Signal<bool>) {
    let mut serial = use_signal(|| 0_u64);
    let mut first = use_signal(|| true);
    use_effect(move || {
        let current = Layout {
            sidebar: Some((layout.sidebar)()),
            sidebar_open: Some((layout.sidebar_open)()),
            console: Some((layout.console)()),
            console_open: Some(console_open()),
            request: Some((layout.request)()),
            command: Some((layout.command)()),
            runner: Some((layout.runner)()),
            sections: Some((layout.sections)()),
        };
        // The first run is what was read at launch: writing it back would only touch the file.
        if *first.peek() {
            first.set(false);
            return;
        }
        let mine = *serial.peek() + 1;
        serial.set(mine);
        spawn(async move {
            dom::sleep(SAVE_SETTLE_MS).await;
            if *serial.peek() != mine {
                return;
            }
            if let Err(error) = bridge::save_layout(&current).await {
                web_sys::console::warn_1(&format!("layout not saved: {error}").into());
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_stored_share_out_of_bounds_when_read_then_the_sidebar_stays_within_them() {
        assert!((sidebar_share(0.9) - SIDEBAR_MAX).abs() < f64::EPSILON);
        assert!((sidebar_share(0.01) - SIDEBAR_MIN).abs() < f64::EPSILON);
        assert!((sidebar_share(0.3) - 0.3).abs() < f64::EPSILON);
    }
}

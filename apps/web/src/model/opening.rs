//! Whether a workspace is on its way in, and what the placeholder that says so looks like. Port of
//! `model/opening.ts`, plus `SKELETON_DELAY_MS` from `stores/session.ts`.
//!
//! An empty pane and a pane about to have something in it look identical; telling the user "No
//! workspace open." while one is opening is the lie this module exists to stop.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

/// How long an open may take before a skeleton is drawn: one that appears and vanishes inside this
/// reads as a flash of noise. Lives in `stores/session.ts` in the TypeScript.
pub const SKELETON_DELAY_MS: u32 = 150;

/// The four facts that decide it. `reopening` is the main process's pre-port hint, `session_root`
/// means a client arrived, `catalog_root` that its catalog landed, `failed` that the host died.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpeningInputs<'a> {
    pub reopening: Option<&'a str>,
    pub session_root: Option<&'a str>,
    pub catalog_root: Option<&'a str>,
    pub failed: bool,
}

/// The workspace between "asked for" and "on screen", or `None`. A root rather than a boolean so
/// the delay in front of the skeleton has an identity to expire against.
pub fn opening_target<'a>(inputs: &OpeningInputs<'a>) -> Option<&'a str> {
    // A host that died is not slow; the banner is what that state looks like.
    if inputs.failed || inputs.catalog_root.is_some() {
        return None;
    }
    inputs.session_root.or(inputs.reopening)
}

/// What a pane draws. `Quiet` is opening but inside the delay: nothing at all, not a flash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpeningState {
    Idle,
    Quiet,
    Opening,
}

pub fn opening_state(opening: bool, delay_elapsed: bool) -> OpeningState {
    if !opening {
        OpeningState::Idle
    } else if delay_elapsed {
        OpeningState::Opening
    } else {
        OpeningState::Quiet
    }
}

/// Placeholder row widths in percent, cycled. Fixed rather than random so rows do not twitch on
/// every resize; uneven so a column of them does not read as a pattern.
pub const SKELETON_WIDTHS: [u32; 7] = [62, 44, 78, 53, 70, 38, 66];

/// One row always: a zero-row skeleton is the empty pane it replaces.
const SKELETON_MIN_ROWS: usize = 1;
/// A ceiling, so a bad measurement cannot cost thousands of nodes.
const SKELETON_MAX_ROWS: usize = 128;

/// How many rows fill a pane. A clipped last row counts, as it does in a real list.
pub fn skeleton_row_count(height: f64, row_height: f64) -> usize {
    // Comparisons rather than `<= 0` so NaN lands here too, as `!(x > 0)` does in the TypeScript.
    let measured = height > 0.0 && row_height > 0.0;
    if !measured {
        return SKELETON_MIN_ROWS;
    }
    let rows = (height / row_height).ceil().min(SKELETON_MAX_ROWS as f64);
    // In range 1..=128 after the clamp, so the cast is exact.
    (rows as usize).clamp(SKELETON_MIN_ROWS, SKELETON_MAX_ROWS)
}

/// The widths for `rows` rows, in order.
pub fn skeleton_widths(rows: usize) -> Vec<u32> {
    SKELETON_WIDTHS.iter().copied().cycle().take(rows).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const SOME_ROOT: &str = "/tmp/preman-workspace";
    const OTHER_ROOT: &str = "/tmp/preman-elsewhere";
    const IDLE_INPUTS: OpeningInputs<'static> = OpeningInputs {
        reopening: None,
        session_root: None,
        catalog_root: None,
        failed: false,
    };
    const DELAY_ELAPSED: bool = true;
    const DELAY_PENDING: bool = false;
    const OPENING: bool = true;
    const NOT_OPENING: bool = false;
    const ROW_HEIGHT_PX: f64 = 28.0;
    const COMPACT_ROW_PX: f64 = 24.0;
    const NO_ROWS: usize = 0;
    const ONE_ROW: usize = 1;
    const TEN_ROWS: usize = 10;
    const FULL_PERCENT: u32 = 100;
    const ONE_PIXEL_ROW: f64 = 1.0;
    const ABSURD_HEIGHT_PX: f64 = 1_000_000.0;
    const SANE_ROW_CEILING: usize = 1_000;

    #[test]
    fn given_nothing_open_and_nothing_arriving_when_asked_then_no_target() {
        assert_eq!(opening_target(&IDLE_INPUTS), None);
    }

    #[test]
    fn given_a_reopen_hint_and_no_client_yet_when_asked_then_the_hint_is_the_target() {
        let inputs = OpeningInputs {
            reopening: Some(SOME_ROOT),
            ..IDLE_INPUTS
        };
        assert_eq!(opening_target(&inputs), Some(SOME_ROOT));
    }

    #[test]
    fn given_a_client_whose_catalog_has_not_landed_when_asked_then_its_root_is_the_target() {
        let inputs = OpeningInputs {
            session_root: Some(SOME_ROOT),
            ..IDLE_INPUTS
        };
        assert_eq!(opening_target(&inputs), Some(SOME_ROOT));
    }

    #[test]
    fn given_a_catalog_on_screen_when_asked_then_no_target() {
        let inputs = OpeningInputs {
            session_root: Some(SOME_ROOT),
            catalog_root: Some(SOME_ROOT),
            ..IDLE_INPUTS
        };
        assert_eq!(opening_target(&inputs), None);
    }

    #[test]
    fn given_a_stale_hint_beside_a_live_catalog_when_asked_then_the_catalog_decides() {
        let settled = OpeningInputs {
            reopening: Some(SOME_ROOT),
            session_root: Some(OTHER_ROOT),
            catalog_root: Some(OTHER_ROOT),
            failed: false,
        };
        assert_eq!(opening_target(&settled), None);
        // While that switch is in flight it is the client's root, never the hint's.
        assert_eq!(
            opening_target(&OpeningInputs {
                catalog_root: None,
                ..settled
            }),
            Some(OTHER_ROOT)
        );
    }

    #[test]
    fn given_a_host_failure_before_the_port_when_asked_then_no_target() {
        let inputs = OpeningInputs {
            reopening: Some(SOME_ROOT),
            failed: true,
            ..IDLE_INPUTS
        };
        assert_eq!(opening_target(&inputs), None);
    }

    #[test]
    fn given_a_host_failure_after_the_port_when_asked_then_no_target() {
        let inputs = OpeningInputs {
            session_root: Some(SOME_ROOT),
            failed: true,
            ..IDLE_INPUTS
        };
        assert_eq!(opening_target(&inputs), None);
    }

    #[test]
    fn given_not_opening_when_resolved_then_idle_whatever_the_clock_says() {
        assert_eq!(opening_state(NOT_OPENING, DELAY_PENDING), OpeningState::Idle);
        assert_eq!(opening_state(NOT_OPENING, DELAY_ELAPSED), OpeningState::Idle);
    }

    #[test]
    fn given_opening_inside_the_delay_when_resolved_then_quiet() {
        assert_eq!(opening_state(OPENING, DELAY_PENDING), OpeningState::Quiet);
    }

    #[test]
    fn given_opening_past_the_delay_when_resolved_then_opening() {
        assert_eq!(opening_state(OPENING, DELAY_ELAPSED), OpeningState::Opening);
    }

    #[test]
    fn given_a_pane_an_exact_number_of_rows_tall_when_counted_then_that_many_rows() {
        assert_eq!(
            skeleton_row_count(ROW_HEIGHT_PX * TEN_ROWS as f64, ROW_HEIGHT_PX),
            TEN_ROWS
        );
    }

    #[test]
    fn given_a_pane_with_half_a_row_spare_when_counted_then_the_half_row_counts() {
        let height = ROW_HEIGHT_PX * TEN_ROWS as f64 + ROW_HEIGHT_PX / 2.0;
        assert_eq!(skeleton_row_count(height, ROW_HEIGHT_PX), TEN_ROWS + ONE_ROW);
    }

    #[test]
    fn given_a_denser_row_height_when_counted_then_more_rows_fit() {
        let height = ROW_HEIGHT_PX * TEN_ROWS as f64;
        assert!(skeleton_row_count(height, COMPACT_ROW_PX) > skeleton_row_count(height, ROW_HEIGHT_PX));
    }

    #[test]
    fn given_an_unmeasured_pane_when_counted_then_one_row() {
        assert_eq!(skeleton_row_count(0.0, ROW_HEIGHT_PX), ONE_ROW);
    }

    #[test]
    fn given_a_nonsensical_row_height_when_counted_then_one_row() {
        let height = ROW_HEIGHT_PX * TEN_ROWS as f64;
        assert_eq!(skeleton_row_count(height, 0.0), ONE_ROW);
        assert_eq!(skeleton_row_count(height, -ROW_HEIGHT_PX), ONE_ROW);
        assert_eq!(skeleton_row_count(f64::NAN, ROW_HEIGHT_PX), ONE_ROW);
    }

    #[test]
    fn given_an_absurd_height_when_counted_then_the_count_is_bounded() {
        assert!(skeleton_row_count(ABSURD_HEIGHT_PX, ONE_PIXEL_ROW) < SANE_ROW_CEILING);
        assert!(skeleton_row_count(f64::INFINITY, ONE_PIXEL_ROW) < SANE_ROW_CEILING);
    }

    #[test]
    fn given_a_row_count_when_widths_are_taken_then_there_is_one_per_row() {
        assert_eq!(skeleton_widths(TEN_ROWS).len(), TEN_ROWS);
        assert_eq!(skeleton_widths(NO_ROWS).len(), NO_ROWS);
    }

    #[test]
    fn given_the_same_row_count_twice_when_widths_are_taken_then_they_are_identical() {
        assert_eq!(skeleton_widths(TEN_ROWS), skeleton_widths(TEN_ROWS));
    }

    #[test]
    fn given_many_rows_when_widths_are_taken_then_they_vary_and_stay_on_the_pane() {
        let widths = skeleton_widths(TEN_ROWS);
        assert!(widths.iter().collect::<HashSet<_>>().len() > 1);
        for width in widths {
            assert!(width > 0);
            assert!(width <= FULL_PERCENT);
        }
    }

    #[test]
    fn given_an_opening_workspace_when_the_engine_dies_then_the_skeleton_gives_way_to_the_banner() {
        let opening = OpeningInputs {
            session_root: Some(SOME_ROOT),
            ..IDLE_INPUTS
        };
        assert_eq!(
            opening_state(opening_target(&opening).is_some(), DELAY_ELAPSED),
            OpeningState::Opening
        );

        let died = OpeningInputs {
            failed: true,
            ..opening
        };
        assert_eq!(
            opening_state(opening_target(&died).is_some(), DELAY_ELAPSED),
            OpeningState::Idle
        );
    }
}

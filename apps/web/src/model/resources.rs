//! `model/resources.ts`: the Resources tab's figures, history and sparkline geometry.

use std::collections::HashMap;

use protocol::session::{ProcessReading, ResourceSample};

use super::format::{js_number, to_fixed};
use super::response::{Tone, tone_class};

/// A minute of once-a-second samples.
pub const HISTORY_CAPACITY: usize = 60;
/// A quiet process draws a quiet line: the ceiling never drops below this, or 0.3% would fill it.
pub const SPARKLINE_MIN_CEILING_PERCENT: f64 = 10.0;
pub const SPARKLINE_VIEW_WIDTH: usize = HISTORY_CAPACITY - 1;
pub const SPARKLINE_VIEW_HEIGHT: f64 = 100.0;

const KB_PER_MB: f64 = 1024.0;
const DECIMALS: usize = 1;
const LOAD_WARN_PERCENT: f64 = 25.0;
const LOAD_DANGER_PERCENT: f64 = 90.0;
const QUIET_LOAD: &str = "text-ink-dim";

pub fn format_memory(kilobytes: f64) -> String {
    format!("{} MB", to_fixed(kilobytes / KB_PER_MB, DECIMALS))
}

pub fn format_cpu(percent: f64) -> String {
    format!("{}%", to_fixed(percent, DECIMALS))
}

/// CPU and memory summed across processes; there is no total peak, since peaks taken at
/// different moments do not add up to one.
pub fn total_of(processes: &[ProcessReading]) -> (f64, f64) {
    processes.iter().fold((0.0, 0.0), |(cpu, memory), process| {
        (cpu + process.cpu_percent, memory + process.memory_kb)
    })
}

/// Each process's last minute of CPU after `sample`. A process that is gone is dropped.
pub fn remember(history: &HashMap<u32, Vec<f64>>, sample: &ResourceSample) -> HashMap<u32, Vec<f64>> {
    sample
        .processes
        .iter()
        .map(|process| {
            let mut series = history.get(&process.pid).cloned().unwrap_or_default();
            series.push(process.cpu_percent);
            let over = series.len().saturating_sub(HISTORY_CAPACITY);
            series.drain(..over);
            (process.pid, series)
        })
        .collect()
}

fn plotted(series: &[f64]) -> Vec<(usize, f64)> {
    let ceiling = series.iter().copied().fold(SPARKLINE_MIN_CEILING_PERCENT, f64::max);
    // One sample is a flat line across two points, not a dot.
    let doubled: Vec<f64> = if series.len() == 1 {
        [series, series].concat()
    } else {
        series.to_vec()
    };
    doubled
        .into_iter()
        .enumerate()
        .map(|(index, percent)| {
            (
                index,
                SPARKLINE_VIEW_HEIGHT - (percent / ceiling) * SPARKLINE_VIEW_HEIGHT,
            )
        })
        .collect()
}

pub fn sparkline_points(series: &[f64]) -> String {
    plotted(series)
        .into_iter()
        .map(|(x, y)| format!("{x},{}", js_number(y)))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn sparkline_area(series: &[f64]) -> String {
    let points = plotted(series);
    let Some(&(last, _)) = points.last() else {
        return String::new();
    };
    let floor = js_number(SPARKLINE_VIEW_HEIGHT);
    format!("{} {last},{floor} 0,{floor}", sparkline_points(series))
}

/// Amber or red by size, as htop bands it: a busy process is not a broken one. Below amber it is
/// not coloured at all, so a table of idle processes is not a wall of green that says nothing.
pub fn load_class(cpu_percent: f64) -> &'static str {
    if cpu_percent >= LOAD_DANGER_PERCENT {
        tone_class(Tone::Danger)
    } else if cpu_percent >= LOAD_WARN_PERCENT {
        tone_class(Tone::Warn)
    } else {
        QUIET_LOAD
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(pid: u32, cpu_percent: f64) -> ProcessReading {
        ProcessReading {
            pid,
            label: "Main".to_owned(),
            cpu_percent,
            memory_kb: 2048.0,
            peak_memory_kb: 4096.0,
        }
    }

    #[test]
    fn given_figures_when_formatted_then_one_decimal_and_a_unit() {
        assert_eq!(format_memory(2048.0), "2.0 MB");
        assert_eq!(format_cpu(12.345), "12.3%");
        assert_eq!(total_of(&[reading(1, 1.5), reading(2, 2.0)]), (3.5, 4096.0));
    }

    #[test]
    fn given_samples_when_remembered_then_a_minute_is_kept_and_the_gone_are_dropped() {
        let mut history = HashMap::new();
        for second in 0..70 {
            history = remember(
                &history,
                &ResourceSample {
                    taken_at: 0.0,
                    processes: vec![reading(1, f64::from(second))],
                },
            );
        }
        assert_eq!(history.get(&1).map(Vec::len), Some(HISTORY_CAPACITY));
        let next = remember(
            &history,
            &ResourceSample {
                taken_at: 0.0,
                processes: vec![reading(2, 1.0)],
            },
        );
        assert!(!next.contains_key(&1));
    }

    #[test]
    fn given_a_series_when_plotted_then_the_ceiling_is_at_least_ten_percent() {
        assert_eq!(sparkline_points(&[]), "");
        assert_eq!(sparkline_area(&[]), "");
        assert_eq!(sparkline_points(&[5.0]), "0,50 1,50");
        assert_eq!(sparkline_points(&[0.0, 20.0]), "0,100 1,0");
        assert_eq!(sparkline_area(&[0.0, 20.0]), "0,100 1,0 1,100 0,100");
        assert_eq!(load_class(1.0), "text-ink-dim");
        assert_eq!(load_class(30.0), "text-warn");
        assert_eq!(load_class(95.0), "text-danger");
    }
}

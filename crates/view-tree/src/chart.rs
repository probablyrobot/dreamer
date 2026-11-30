//! Line charts: what both renderers share. A chart's series are thinned
//! to a bounded number of points, and its ranges, ticks, and labels are
//! worked out here, so the desktop and a terminal draw the same axes.

use serde::{Deserialize, Serialize};

/// One line of a chart: its name (for the legend) and its points, each
/// `[x, y]`, oldest first.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Series {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub points: Vec<[f64; 2]>,
}

/// What a chart's x values are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum XAxis {
    /// A count: a step, an epoch, a row number.
    #[default]
    Step,
    /// A time, in milliseconds since the Unix epoch; labelled by how long
    /// before the newest point it was.
    Time,
}

impl XAxis {
    pub fn is_step(&self) -> bool {
        *self == XAxis::Step
    }
}

/// Points a series keeps when the chart names no limit.
pub const DEFAULT_LIMIT: usize = 500;
/// The most points a series may keep.
pub const MAX_LIMIT: usize = 5000;
/// Series drawn at most; the rest are left out.
pub const MAX_SERIES: usize = 8;

/// `points` with at most `limit` of them: the newest half as they are,
/// the older ones thinned evenly. The newest point is always kept, and so
/// is the oldest. Points that are not numbers are dropped.
pub fn thin(points: &[[f64; 2]], limit: usize) -> Vec<[f64; 2]> {
    let limit = limit.clamp(2, MAX_LIMIT);
    let finite: Vec<[f64; 2]> = points
        .iter()
        .copied()
        .filter(|p| p[0].is_finite() && p[1].is_finite())
        .collect();
    if finite.len() <= limit {
        return finite;
    }
    let recent = limit / 2;
    let slots = limit - recent;
    let older = &finite[..finite.len() - recent];
    let mut out = Vec::with_capacity(limit);
    for i in 0..slots {
        let at = if slots == 1 {
            0
        } else {
            i * (older.len() - 1) / (slots - 1)
        };
        out.push(older[at]);
    }
    out.extend_from_slice(&finite[finite.len() - recent..]);
    out
}

/// A mark on an axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub at: f64,
    pub label: String,
}

/// A chart ready to draw: its series (thinned), the range of each axis,
/// and evenly spaced ticks from one end of each range to the other.
#[derive(Debug, Clone, PartialEq)]
pub struct Plot {
    pub series: Vec<Series>,
    pub x: (f64, f64),
    pub y: (f64, f64),
    pub x_ticks: Vec<Tick>,
    pub y_ticks: Vec<Tick>,
    pub legend: bool,
}

/// A step that divides a range of `span` into about `parts`: 1, 2, or 5
/// times a power of ten.
fn nice_step(span: f64, parts: f64) -> f64 {
    let raw = span / parts;
    let pow = 10f64.powf(raw.log10().floor());
    let m = raw / pow;
    // The nearest of them, not the next one up: fewer, wider steps would
    // leave much of the chart empty.
    let m = if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    };
    m * pow
}

/// A number as an axis shows it, with the decimals `step` needs.
pub fn number(v: f64, step: f64) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    if v != 0.0 && (v.abs() >= 1e6 || v.abs() < 1e-4) {
        return format!("{v:.1e}");
    }
    let decimals = if step > 0.0 && step.is_finite() {
        (-step.log10().floor()).clamp(0.0, 6.0) as usize
    } else {
        0
    };
    format!("{v:.decimals$}")
}

/// How long before the newest point `ms` milliseconds is: `now`, `-30s`,
/// `-5m`, `-2h`, `-3d`.
pub fn ago(ms: f64) -> String {
    let s = (ms / 1000.0).round();
    if s <= 0.0 {
        "now".to_owned()
    } else if s < 120.0 {
        format!("-{s:.0}s")
    } else if s < 7200.0 {
        format!("-{:.0}m", s / 60.0)
    } else if s < 172_800.0 {
        format!("-{:.0}h", s / 3600.0)
    } else {
        format!("-{:.0}d", s / 86_400.0)
    }
}

/// `n` ticks evenly from `lo` to `hi`, labelled by `label`.
fn ticks(lo: f64, hi: f64, n: usize, label: impl Fn(f64) -> String) -> Vec<Tick> {
    (0..n)
        .map(|i| {
            let at = lo + (hi - lo) * i as f64 / (n - 1) as f64;
            Tick {
                label: label(at),
                at,
            }
        })
        .collect()
}

/// Work out how to draw `series`: `None` when there is no point to draw.
/// The y range is `y_min` to `y_max` where given, and otherwise the data's
/// own, widened to round numbers. A legend is drawn when asked for, or by
/// default when a series is named or there are several.
pub fn plot(
    series: &[Series],
    x: XAxis,
    y_min: Option<f64>,
    y_max: Option<f64>,
    legend: Option<bool>,
    limit: Option<u32>,
) -> Option<Plot> {
    let limit = limit.map_or(DEFAULT_LIMIT, |l| l as usize);
    let series: Vec<Series> = series
        .iter()
        .take(MAX_SERIES)
        .map(|s| Series {
            name: s.name.clone(),
            points: thin(&s.points, limit),
        })
        .filter(|s| !s.points.is_empty())
        .collect();
    let all = || series.iter().flat_map(|s| s.points.iter());
    let fold = |i: usize, f: fn(f64, f64) -> f64, start: f64| all().map(|p| p[i]).fold(start, f);
    if series.is_empty() {
        return None;
    }
    let (mut x0, mut x1) = (
        fold(0, f64::min, f64::INFINITY),
        fold(0, f64::max, f64::NEG_INFINITY),
    );
    if x0 == x1 {
        let pad = if x == XAxis::Time { 500.0 } else { 0.5 };
        (x0, x1) = (x0 - pad, x1 + pad);
    }
    let (d0, d1) = (
        fold(1, f64::min, f64::INFINITY),
        fold(1, f64::max, f64::NEG_INFINITY),
    );
    let given = |v: Option<f64>| v.filter(|v| v.is_finite());
    let (mut y0, mut y1) = (given(y_min).unwrap_or(d0), given(y_max).unwrap_or(d1));
    if y0 > y1 {
        (y0, y1) = (y1, y0);
    }
    if y0 == y1 {
        let pad = if y0 == 0.0 { 1.0 } else { y0.abs() * 0.1 };
        (y0, y1) = (y0 - pad, y1 + pad);
    }
    // An end the chart did not name is widened to a round number, so the
    // ticks are round too.
    let step = nice_step(y1 - y0, 4.0);
    if given(y_min).is_none() {
        y0 = (y0 / step).floor() * step;
    }
    if given(y_max).is_none() {
        y1 = (y1 / step).ceil() * step;
    }
    // Ticks at the round step when the range is a whole number of them
    // (it always is when the chart named neither end); five otherwise.
    let y_parts = (y1 - y0) / step;
    let whole = (y_parts - y_parts.round()).abs() < 1e-9;
    let y_n = if whole && (2.0..=8.0).contains(&y_parts.round()) {
        y_parts.round() as usize + 1
    } else {
        5
    };
    let y_step = (y1 - y0) / (y_n - 1) as f64;
    let y_ticks = ticks(y0, y1, y_n, |v| number(v, y_step));
    let x_ticks = match x {
        XAxis::Step => {
            let step = (x1 - x0) / 2.0;
            // Whole steps read as whole numbers.
            let whole = x0.fract() == 0.0 && x1.fract() == 0.0 && step.fract() == 0.0;
            ticks(x0, x1, 3, |v| number(v, if whole { 1.0 } else { step }))
        }
        XAxis::Time => ticks(x0, x1, 3, |v| ago(x1 - v)),
    };
    let legend = legend.unwrap_or(series.len() > 1 || series.iter().any(|s| !s.name.is_empty()));
    Some(Plot {
        series,
        x: (x0, x1),
        y: (y0, y1),
        x_ticks,
        y_ticks,
        legend,
    })
}

/// A sparkline's values as one unnamed series over their index, for a
/// chart that has axes but was given `values`.
pub fn from_values(values: &[f64]) -> Series {
    Series {
        name: String::new(),
        points: values
            .iter()
            .enumerate()
            .map(|(i, v)| [i as f64, *v])
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(n: usize) -> Vec<[f64; 2]> {
        (0..n).map(|i| [i as f64, (i * 2) as f64]).collect()
    }

    #[test]
    fn a_series_over_the_limit_is_thinned_and_keeps_its_newest_point() {
        let all = ramp(2000);
        let kept = thin(&all, 500);
        assert_eq!(kept.len(), 500);
        assert_eq!(kept.last(), all.last(), "the newest point is always drawn");
        assert_eq!(kept.first(), all.first());
        // The newest half is as it was; the older part is spread evenly.
        assert_eq!(&kept[250..], &all[1750..]);
        assert!(kept.windows(2).all(|w| w[0][0] < w[1][0]), "still in order");
        assert_eq!(thin(&ramp(10), 500), ramp(10), "under the limit: untouched");
        assert_eq!(thin(&[[0.0, f64::NAN], [1.0, 2.0]], 500), [[1.0, 2.0]]);
    }

    #[test]
    fn ranges_are_round_and_ticks_run_end_to_end() {
        let s = [Series {
            name: "loss".into(),
            points: vec![[0.0, 0.13], [50.0, 2.4], [100.0, 0.9]],
        }];
        let p = plot(&s, XAxis::Step, None, None, None, None).expect("plot");
        assert_eq!(p.x, (0.0, 100.0));
        assert_eq!(p.y, (0.0, 2.5));
        let labels = |t: &[Tick]| t.iter().map(|t| t.label.clone()).collect::<Vec<_>>();
        assert_eq!(
            labels(&p.y_ticks),
            ["0.0", "0.5", "1.0", "1.5", "2.0", "2.5"]
        );
        assert_eq!(labels(&p.x_ticks), ["0", "50", "100"]);
        assert!(p.legend, "a named series has a legend");
        // A given range is kept exactly.
        let p = plot(&s, XAxis::Step, Some(0.0), Some(3.0), Some(false), None).expect("plot");
        assert_eq!(p.y, (0.0, 3.0));
        assert_eq!(labels(&p.y_ticks), ["0", "1", "2", "3"]);
        assert!(!p.legend);
        // One end given: the other is still rounded, and the ticks with it.
        let p = plot(&s, XAxis::Step, Some(0.0), None, None, None).expect("plot");
        assert_eq!(p.y, (0.0, 2.5));
        assert_eq!(p.y_ticks.len(), 6);
        // A range that is no whole number of round steps gets five ticks.
        let p = plot(&s, XAxis::Step, Some(0.1), Some(2.45), None, None).expect("plot");
        assert_eq!(p.y_ticks.len(), 5);
        assert!(plot(&[], XAxis::Step, None, None, None, None).is_none());
    }

    #[test]
    fn a_time_axis_says_how_long_ago() {
        let s = [Series {
            name: String::new(),
            points: vec![[1_000_000.0, 1.0], [1_600_000.0, 2.0]],
        }];
        let p = plot(&s, XAxis::Time, None, None, None, None).expect("plot");
        let labels: Vec<&str> = p.x_ticks.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["-10m", "-5m", "now"]);
        assert!(!p.legend, "one unnamed series has none");
        assert_eq!(ago(30_000.0), "-30s");
        assert_eq!(ago(3.0 * 3_600_000.0), "-3h");
    }

    #[test]
    fn one_point_and_a_flat_line_still_have_a_range() {
        let s = [Series {
            name: String::new(),
            points: vec![[5.0, 7.0]],
        }];
        let p = plot(&s, XAxis::Step, None, None, None, None).expect("plot");
        assert!(p.x.0 < 5.0 && p.x.1 > 5.0);
        assert!(p.y.0 < 7.0 && p.y.1 > 7.0);
    }
}

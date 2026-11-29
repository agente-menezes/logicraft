//! Statistics over timestamped digital and analog samples.

use std::ops::Range;

const DIGITAL_THRESHOLD: f64 = 0.5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sampling {
    Digital,
    Analog,
}

#[derive(Debug)]
pub struct Summary {
    pub count: usize,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub rms: f64,
    pub frequency: Option<f64>,
    pub high_fraction: Option<f64>,
}

/// Computes amplitude and timing statistics over a sample range. Missing
/// values break the timing interval. Analog edge times are interpolated.
pub fn measure(
    range: Range<usize>,
    sampling: Sampling,
    time_at: impl Fn(usize) -> f64,
    value_at: impl Fn(usize) -> Option<f64>,
) -> Option<Summary> {
    let digital = sampling == Sampling::Digital;
    let values = || {
        range
            .clone()
            .filter_map(&value_at)
            .filter(|value| value.is_finite())
    };
    let mut count = 0;
    let (mut min, mut max, mut sum, mut squares) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0.0);
    for value in values() {
        min = min.min(value);
        max = max.max(value);
        count += 1;
        sum += value;
        squares = value.mul_add(value, squares);
    }
    if count == 0 {
        return None;
    }
    let midpoint = if digital {
        DIGITAL_THRESHOLD
    } else {
        min * 0.5 + max * 0.5
    };
    let mut previous = None;
    let mut rising = None;
    let (mut cycles, mut cycle_time, mut high_time, mut known_time) = (0, 0.0, 0.0, 0.0);
    for index in range {
        let Some(value) = value_at(index).filter(|value| value.is_finite()) else {
            previous = None;
            rising = None;
            continue;
        };
        let at = time_at(index);
        if let Some((previous_at, previous_value)) = previous {
            let elapsed = at - previous_at;
            if elapsed >= 0.0 {
                known_time += elapsed;
                if previous_value >= midpoint {
                    high_time += elapsed;
                } else if value >= midpoint && min < max {
                    let crossing = if digital {
                        at
                    } else {
                        previous_at
                            + elapsed * (midpoint - previous_value) / (value - previous_value)
                    };
                    if let Some(last) = rising
                        && crossing > last
                    {
                        cycles += 1;
                        cycle_time += crossing - last;
                    }
                    rising = Some(crossing);
                }
            }
        }
        previous = Some((at, value));
    }
    Some(Summary {
        count,
        min,
        max,
        mean: sum / count as f64,
        rms: (squares / count as f64).sqrt(),
        frequency: (cycle_time > 0.0).then(|| f64::from(cycles) / cycle_time),
        high_fraction: (known_time > 0.0).then(|| high_time / known_time),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_frequency_from_elapsed_time_with_uneven_update_spacing() {
        let samples = [
            (0.0, 0),
            (0.1, 1),
            (0.18, 1),
            (0.2, 0),
            (0.5, 1),
            (0.6, 0),
            (0.9, 1),
        ];
        let summary = measure(
            0..samples.len(),
            Sampling::Digital,
            |index| samples[index].0,
            |index| Some(f64::from(samples[index].1)),
        )
        .unwrap();
        assert!((summary.frequency.unwrap() - 2.5).abs() < 1e-9);
        assert!((summary.high_fraction.unwrap() - 2.0 / 9.0).abs() < 1e-9);
    }

    #[test]
    fn analog_measurements_interpolate_edges_and_skip_unknown_intervals() {
        let values = [
            Some(-1.0),
            Some(1.0),
            Some(-1.0),
            Some(1.0),
            Some(-1.0),
            Some(1.0),
            None,
            Some(-1.0),
            Some(1.0),
        ];
        let times = [0.0, 1.0, 2.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0];
        let stats = measure(
            0..times.len(),
            Sampling::Analog,
            |i| times[i],
            |i| values[i],
        )
        .unwrap();
        assert_eq!(stats.count, 8);
        assert_eq!(
            (stats.min, stats.max, stats.mean, stats.rms),
            (-1.0, 1.0, 0.0, 1.0)
        );
        assert!((stats.frequency.unwrap() - 0.4).abs() < 1e-9);
        assert!((stats.high_fraction.unwrap() - 2.0 / 7.0).abs() < 1e-9);
    }
}

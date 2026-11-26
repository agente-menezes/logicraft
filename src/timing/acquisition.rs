use super::Capture;
use std::{collections::VecDeque, ops::Range, sync::Arc};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Live,
    Auto,
    Normal,
    Single,
}

impl Mode {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Auto => "Auto",
            Self::Normal => "Normal",
            Self::Single => "Single",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Edge {
    #[default]
    Rising,
    Falling,
    Either,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Trigger {
    pub mode: Mode,
    pub channel: usize,
    pub edge: Edge,
    pub level: f64,
    pub hysteresis: f64,
    pub samples: usize,
    pub pretrigger: usize,
    pub holdoff_ms: f64,
}

impl Default for Trigger {
    fn default() -> Self {
        Self {
            mode: Mode::Live,
            channel: 0,
            edge: Edge::Rising,
            level: 0.0,
            hysteresis: 0.0,
            samples: 0,
            pretrigger: 25,
            holdoff_ms: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Persistence {
    #[default]
    Off,
    Fade,
    Hold,
}

pub(crate) struct Sweep<T> {
    pub frame: Arc<T>,
    pub range: Range<usize>,
    pub edge: usize,
    acquired_at: f64,
}

pub(super) struct Acquisition<T> {
    pub trigger: Trigger,
    pub persistence: Persistence,
    pub visible: bool,
    pub latest: Option<Sweep<T>>,
    pub past: VecDeque<Sweep<T>>,
    pub digital_time_span: Option<f64>,
    last_edge: Option<(f64, f64)>,
    arm_after: Option<f64>,
    last_frame: std::sync::Weak<T>,
}

impl<T> Default for Acquisition<T> {
    fn default() -> Self {
        Self {
            trigger: Trigger::default(),
            persistence: Persistence::Off,
            visible: false,
            latest: None,
            past: VecDeque::new(),
            digital_time_span: None,
            last_edge: None,
            arm_after: None,
            last_frame: std::sync::Weak::new(),
        }
    }
}

const AUTO_TIMEOUT: f64 = 0.35;
const FADE_SECONDS: f64 = 0.75;
const HISTORY: usize = 6;

impl<T: Capture> Acquisition<T> {
    pub fn reset(&mut self, arm_after: Option<f64>) {
        *self = Self {
            trigger: self.trigger,
            persistence: self.persistence,
            arm_after,
            ..Self::default()
        };
    }

    pub fn advance(&mut self, frame: &Arc<T>, now: f64) {
        let mode = self.trigger.mode;
        if mode == Mode::Live {
            return;
        }
        if self.persistence == Persistence::Fade {
            self.past
                .retain(|sweep| now - sweep.acquired_at < FADE_SECONDS);
        }
        if (mode != Mode::Single || self.latest.is_none())
            && !self.last_frame.ptr_eq(&Arc::downgrade(frame))
        {
            self.last_frame = Arc::downgrade(frame);
            if let Some(sweep) = self.acquire(frame, now) {
                if T::SUPPORTS_VCD && self.digital_time_span.is_none() {
                    let start = frame.event_time(sweep.range.start);
                    let edge = frame.event_time(sweep.edge);
                    let end = frame.event_time(sweep.range.end - 1);
                    if end > start {
                        let tail = (end - start) / (sweep.range.len() - 1) as f64;
                        let before = self.trigger.pretrigger as f64 * 0.01;
                        let pre_span = if before > 0.0 {
                            (edge - start) / before
                        } else {
                            0.0
                        };
                        let post_span = (end + tail - edge) / (1.0 - before);
                        self.digital_time_span = Some(pre_span.max(post_span));
                    }
                }
                self.last_edge = Some((frame.event_key(sweep.edge), frame.event_time(sweep.edge)));
                if let Some(previous) = self.latest.replace(sweep)
                    && self.persistence != Persistence::Off
                {
                    self.past.push_back(previous);
                    if self.past.len() > HISTORY {
                        self.past.pop_front();
                    }
                }
            }
        }
        self.visible = self
            .latest
            .as_ref()
            .is_some_and(|sweep| mode != Mode::Auto || now - sweep.acquired_at <= AUTO_TIMEOUT);
    }

    fn acquire(&self, frame: &Arc<T>, now: f64) -> Option<Sweep<T>> {
        let trigger = self.trigger;
        let width = if trigger.samples == 0 {
            T::DEFAULT_SWEEP
        } else {
            trigger.samples
        };
        if frame.sample_count() < width {
            return None;
        }
        let before = width * trigger.pretrigger / 100;
        let after = width - before;
        let (level, band) = if T::SUPPORTS_VCD {
            (0.5, 0.0)
        } else {
            (trigger.level, trigger.hysteresis * 0.5)
        };
        let mut previous = None;
        let mut found = None;
        for index in 0..=frame.sample_count() - after {
            let Some(value) = frame.trigger_value(index, trigger.channel) else {
                previous = None;
                continue;
            };
            let high = if value >= level + band {
                true
            } else if value < level - band {
                false
            } else {
                continue;
            };
            if previous.replace(high).is_none_or(|old| old == high)
                || index < before
                || !matches!(
                    (trigger.edge, high),
                    (Edge::Either, _) | (Edge::Rising, true) | (Edge::Falling, false)
                )
            {
                continue;
            }
            let key = frame.event_key(index);
            let time = frame.event_time(index);
            if self.arm_after.is_some_and(|arm| key <= arm)
                || self.last_edge.is_some_and(|(last_key, last_time)| {
                    key <= last_key || time - last_time < trigger.holdoff_ms * 0.001
                })
            {
                continue;
            }
            found = Some(Sweep {
                frame: Arc::clone(frame),
                range: index - before..index + after,
                edge: index,
                acquired_at: now,
            });
            if trigger.mode == Mode::Single {
                break;
            }
        }
        found
    }

    pub fn past_sweeps(&self, now: f64) -> impl Iterator<Item = (&Sweep<T>, f32)> {
        self.past.iter().filter_map(move |sweep| {
            let strength = match self.persistence {
                Persistence::Off => return None,
                Persistence::Fade => {
                    (1.0 - (now - sweep.acquired_at) / FADE_SECONDS).clamp(0.0, 1.0) as f32
                }
                Persistence::Hold => 1.0,
            };
            (strength > 0.0 && self.visible).then_some((sweep, 0.42 * strength))
        })
    }

    pub fn repaint_after(&self, now: f64) -> Option<std::time::Duration> {
        if self.visible && self.persistence == Persistence::Fade && !self.past.is_empty() {
            return Some(std::time::Duration::from_millis(40));
        }
        (self.visible && self.trigger.mode == Mode::Auto).then(|| {
            std::time::Duration::from_secs_f64(
                (AUTO_TIMEOUT - (now - self.latest.as_ref().unwrap().acquired_at)).max(0.001),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        analog::{Sample, TraceRow},
        circuit::Signal,
        runtime::SimulationFrame,
    };

    fn digital(first: u64, levels: &[u8]) -> Arc<SimulationFrame> {
        let mut frame = SimulationFrame::default();
        frame.updates = first + levels.len() as u64 - 1;
        frame.trace = levels
            .iter()
            .map(|&level| vec![Signal::Bits(level.into(), 1)])
            .collect();
        frame.trace_times = (first..=frame.updates)
            .map(|row| row as f64 * 0.001)
            .collect();
        Arc::new(frame)
    }

    #[test]
    fn triggered_records_align_and_holdoff_rejects_nearby_sweeps() {
        let mut capture = Acquisition::<SimulationFrame>::default();
        capture.trigger.mode = Mode::Normal;
        capture.trigger.samples = 8;
        capture.trigger.pretrigger = 25;
        capture.trigger.holdoff_ms = 8.0;
        capture.persistence = Persistence::Hold;
        let frame = digital(0, &[0, 0, 0, 1, 1, 1, 1, 0, 0]);
        capture.advance(&frame, 0.0);
        let first = capture.latest.as_ref().unwrap();
        assert_eq!(first.range, 1..9);
        assert_eq!(first.edge - first.range.start, 2);
        let early = digital(4, &[0, 0, 0, 0, 1, 1, 0, 0, 0, 0]);
        capture.advance(&early, 0.1);
        assert!(Arc::ptr_eq(&capture.latest.as_ref().unwrap().frame, &frame));
        let later = digital(9, &[0, 0, 0, 1, 1, 1, 0, 0, 0]);
        capture.advance(&later, 0.2);
        assert!(Arc::ptr_eq(&capture.latest.as_ref().unwrap().frame, &later));
        assert_eq!(capture.past_sweeps(5.0).count(), 1);
        capture.advance(&later, 0.3);
        assert_eq!(capture.past.len(), 1);
        capture.persistence = Persistence::Fade;
        capture.advance(&later, 1.0);
        assert!(capture.past.is_empty());
    }

    #[test]
    fn auto_returns_to_live_and_single_waits_for_an_edge_after_arming() {
        let mut capture = Acquisition::<SimulationFrame>::default();
        capture.trigger.samples = 4;
        capture.trigger.mode = Mode::Auto;
        let first = digital(20, &[0, 0, 1, 1, 1]);
        capture.advance(&first, 0.0);
        assert!(capture.visible);
        capture.advance(&first, 0.4);
        assert!(!capture.visible);
        capture.trigger.mode = Mode::Single;
        capture.reset(Some(24.0));
        capture.advance(&first, 0.5);
        assert!(capture.latest.is_none());
        let second = digital(23, &[1, 0, 0, 1, 1, 1]);
        capture.advance(&second, 0.6);
        assert_eq!(capture.latest.as_ref().unwrap().edge, 3);
        let third = digital(33, &[0, 0, 1, 1, 1]);
        capture.advance(&third, 1.0);
        assert!(Arc::ptr_eq(
            &capture.latest.as_ref().unwrap().frame,
            &second
        ));
        capture.reset(Some(28.0));
        capture.advance(&third, 1.1);
        assert!(Arc::ptr_eq(&capture.latest.as_ref().unwrap().frame, &third));
    }

    #[test]
    fn analog_hysteresis_requires_both_thresholds_and_unavailable_values_break_edges() {
        let mut capture = Acquisition::<Sample>::default();
        capture.trigger.mode = Mode::Normal;
        capture.trigger.samples = 4;
        capture.trigger.hysteresis = 0.2;
        let input = [
            Some(-1.0),
            None,
            Some(0.12),
            Some(0.05),
            Some(-0.02),
            Some(0.12),
            Some(-0.11),
            Some(0.02),
            Some(0.13),
            Some(0.1),
            Some(0.0),
        ];
        let sample = Arc::new(Sample {
            trace: input
                .into_iter()
                .enumerate()
                .map(|(index, value)| TraceRow {
                    time: index as f64 * 1e-6,
                    values: [value, None, None, None],
                })
                .collect(),
            ..Sample::default()
        });
        capture.advance(&sample, 0.0);
        let sweep = capture.latest.as_ref().unwrap();
        assert_eq!(sweep.edge, 8);
        assert_eq!(sweep.range, 7..11);
    }
}

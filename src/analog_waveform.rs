use super::Part;
use std::f64::consts::TAU;

#[derive(Clone, Copy)]
pub(super) struct Sweep {
    phase: f64,
    frequency: f64,
    direction: f64,
}

impl Sweep {
    pub(super) fn new(start: f64) -> Self {
        Self {
            phase: 0.0,
            frequency: start,
            direction: 1.0,
        }
    }

    pub(super) fn value(self) -> f64 {
        self.phase.sin()
    }

    pub(super) fn advance(&mut self, settings: [f64; 5], dt: f64) {
        let [start, end, duration, logarithmic, bidirectional] = settings;
        self.phase = (self.phase + TAU * self.frequency * dt).rem_euclid(TAU);
        if start >= end {
            return;
        }
        let fraction = self.direction * dt / duration;
        self.frequency = if logarithmic == 0.0 {
            self.frequency + (end - start) * fraction
        } else {
            self.frequency * (end / start).powf(fraction)
        };
        if self.direction > 0.0 && self.frequency >= end {
            if bidirectional != 0.0 {
                self.direction = -1.0;
            } else {
                self.frequency = start;
            }
        } else if self.direction < 0.0 && self.frequency <= start {
            self.direction = 1.0;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Piecewise {
    Triangle,
    Saw,
    Pulse { duty: f64, edge: f64, bipolar: bool },
}

#[derive(Clone, Copy, Default)]
pub(super) struct Segment {
    pub end: f64,
    pub value: f64,
    pub slope: f64,
}

impl Piecewise {
    pub(super) fn new(kind: Part, duty: f64, edge: f64) -> Option<Self> {
        match kind {
            Part::TriangleVoltage => Some(Self::Triangle),
            Part::SawVoltage => Some(Self::Saw),
            Part::SquareVoltage | Part::SquareRail | Part::PulseVoltage | Part::Clock => {
                Some(Self::Pulse {
                    duty,
                    edge: edge.min(2.0 * duty.min(1.0 - duty)),
                    bipolar: kind != Part::PulseVoltage,
                })
            }
            _ => None,
        }
    }

    pub(super) fn value(self, phase: f64) -> f64 {
        match self {
            Self::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
            Self::Saw => 2.0 * phase - 1.0,
            Self::Pulse {
                duty,
                edge,
                bipolar,
            } => {
                let high = if duty <= 0.0 || duty >= 1.0 {
                    duty
                } else if edge == 0.0 {
                    f64::from(phase <= duty)
                } else {
                    let half = edge / 2.0;
                    if phase < half {
                        0.5 + phase / edge
                    } else if phase < duty - half {
                        1.0
                    } else if phase < duty + half {
                        0.5 - (phase - duty) / edge
                    } else if phase < 1.0 - half {
                        0.0
                    } else {
                        0.5 + (phase - 1.0) / edge
                    }
                };
                if bipolar { 2.0 * high - 1.0 } else { high }
            }
        }
    }

    pub(super) fn mean(self) -> f64 {
        match self {
            Self::Triangle | Self::Saw => 0.0,
            Self::Pulse { duty, bipolar, .. } => {
                if bipolar {
                    2.0 * duty - 1.0
                } else {
                    duty
                }
            }
        }
    }

    pub(super) fn segments(self) -> impl ExactSizeIterator<Item = Segment> {
        let mut segments = [Segment::default(); 5];
        let mut len = 0;
        let mut previous_end = 0.0;
        let mut push = |end, value, slope| {
            if previous_end < end {
                segments[len] = Segment { end, value, slope };
                len += 1;
                previous_end = end;
            }
        };
        match self {
            Self::Triangle => {
                push(0.5, -1.0, 4.0);
                push(1.0, 1.0, -4.0);
            }
            Self::Saw => push(1.0, -1.0, 2.0),
            Self::Pulse {
                duty,
                edge,
                bipolar,
            } => {
                let gain = if bipolar { 2.0 } else { 1.0 };
                let offset = if bipolar { -1.0 } else { 0.0 };
                if duty <= 0.0 || duty >= 1.0 {
                    push(1.0, gain * duty + offset, 0.0);
                } else if edge == 0.0 {
                    push(duty, gain + offset, 0.0);
                    push(1.0, offset, 0.0);
                } else {
                    let half = edge / 2.0;
                    push(half, 0.5 * gain + offset, gain / edge);
                    push(duty - half, gain + offset, 0.0);
                    push(duty + half, gain + offset, -gain / edge);
                    push(1.0 - half, offset, 0.0);
                    push(1.0, offset, gain / edge);
                }
            }
        }
        segments.into_iter().take(len)
    }
}

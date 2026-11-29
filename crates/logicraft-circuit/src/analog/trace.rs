use crate::Point;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceTarget {
    Voltage(Point),
    VoltageBetween(Point, Point),
    Current(usize),
}

pub type VoltageNodes = HashMap<Point, Option<usize>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum VoltageKey {
    Net(Option<usize>),
    Point(Point),
}

impl VoltageKey {
    pub fn at(nets: Option<&VoltageNodes>, point: Point) -> Self {
        nets.and_then(|nets| nets.get(&point))
            .map_or(Self::Point(point), |&net| Self::Net(net))
    }
}

impl TraceTarget {
    pub fn unit(self) -> &'static str {
        match self {
            Self::Voltage(_) | Self::VoltageBetween(_, _) => "V",
            Self::Current(_) => "A",
        }
    }

    pub fn same_signal(self, other: Self, nets: Option<&VoltageNodes>) -> bool {
        match (self, other) {
            (Self::Voltage(a), Self::Voltage(b)) => {
                VoltageKey::at(nets, a) == VoltageKey::at(nets, b)
            }
            _ => self == other,
        }
    }

    pub fn measure(
        self,
        voltage: impl Fn(Point) -> Option<f64>,
        current: impl Fn(usize) -> Option<f64>,
    ) -> Option<f64> {
        match self {
            Self::Voltage(point) => voltage(point),
            Self::VoltageBetween(a, b) => Some(voltage(a)? - voltage(b)?),
            Self::Current(index) => current(index),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceChannel {
    pub target: TraceTarget,
    pub label: String,
}

use crate::analog::{Part, TraceChannel, TraceTarget};
use crate::circuit::{Circuit, Kind};
use crate::format::CircuitDocument as _;

#[derive(Clone, Copy)]
pub struct Example {
    pub id: &'static str,
    pub title: &'static str,
    json: &'static str,
    traces: &'static [ExampleTrace],
}

enum ExampleTrace {
    Voltage(usize, &'static str),
    Current(usize, &'static str),
}

macro_rules! example {
    ($id:literal, $title:literal $(, $kind:ident($index:literal, $label:literal))* $(,)?) => {
        Example {
            id: $id,
            title: $title,
            json: include_str!(concat!("../examples/analog/", $id, ".logicraft")),
            traces: &[$(ExampleTrace::$kind($index, $label)),*],
        }
    };
}

impl Example {
    pub const GROUPS: &[(&str, &[Self])] = &[
        (
            "Fundamentals",
            &[
                example!(
                    "ohms",
                    "Ohm’s law",
                    Voltage(1, "Supply"),
                    Current(0, "100 Ω"),
                    Current(3, "1 kΩ")
                ),
                example!(
                    "resistors",
                    "Series and parallel resistors",
                    Voltage(0, "Supply"),
                    Current(0, "Source branch"),
                    Current(4, "100 Ω branch")
                ),
                example!("voltdivide", "Voltage dividers"),
                example!("potdivide", "Potentiometer divider"),
            ],
        ),
        (
            "Passive filters",
            &[
                example!(
                    "filt-hipass",
                    "RC high-pass filter",
                    Voltage(4, "Input"),
                    Voltage(2, "Output")
                ),
                example!(
                    "filt-lopass",
                    "RC low-pass sweep",
                    Voltage(4, "Input"),
                    Voltage(0, "Output")
                ),
                example!(
                    "filt-hipass-l",
                    "RL high-pass filter",
                    Voltage(4, "Input"),
                    Voltage(0, "Output")
                ),
                example!(
                    "bandpass",
                    "RLC band-pass filter",
                    Voltage(5, "Input"),
                    Voltage(3, "Output")
                ),
            ],
        ),
        (
            "Diodes and rectifiers",
            &[
                example!(
                    "rectify",
                    "Half-wave rectifier",
                    Voltage(0, "Supply"),
                    Voltage(1, "Load")
                ),
                example!(
                    "fullrect",
                    "Bridge rectifier",
                    Voltage(0, "Input"),
                    Voltage(5, "Rectified output")
                ),
                example!(
                    "fullrectf",
                    "Bridge rectifier with filter",
                    Voltage(0, "Input"),
                    Voltage(6, "Filtered output")
                ),
                example!(
                    "zenerref",
                    "Zener voltage reference",
                    Voltage(0, "Input"),
                    Voltage(3, "Reference"),
                    Current(1, "Zener")
                ),
            ],
        ),
        (
            "Amplifiers",
            &[
                example!(
                    "amp-invert",
                    "Inverting amplifier",
                    Voltage(0, "Input"),
                    Voltage(5, "Output")
                ),
                example!(
                    "amp-noninvert",
                    "Noninverting amplifier",
                    Voltage(0, "Input"),
                    Voltage(5, "Output")
                ),
                example!(
                    "amp-follower",
                    "Voltage follower",
                    Voltage(0, "Input"),
                    Voltage(3, "Output")
                ),
                example!(
                    "amp-sum",
                    "Summing amplifier",
                    Voltage(5, "Sine input"),
                    Voltage(6, "Square input"),
                    Voltage(7, "Output")
                ),
            ],
        ),
        (
            "Switches and power",
            &[
                example!(
                    "cap",
                    "Capacitor charge and discharge",
                    Voltage(2, "Capacitor"),
                    Current(2, "Capacitor")
                ),
                example!(
                    "3way",
                    "Two-location switch circuit",
                    Voltage(0, "Supply"),
                    Voltage(1, "Load")
                ),
                example!(
                    "powerfactor1",
                    "Inductive load",
                    Voltage(0, "Supply"),
                    Current(0, "Source branch"),
                    Current(2, "Inductor")
                ),
                example!(
                    "powerfactor2",
                    "Power-factor correction",
                    Voltage(0, "Supply"),
                    Current(0, "Source branch"),
                    Current(2, "Inductor")
                ),
            ],
        ),
        (
            "Bipolar transistors",
            &[
                example!(
                    "npn",
                    "NPN characteristics",
                    Voltage(0, "Base bias"),
                    Current(3, "Collector")
                ),
                example!(
                    "pnp",
                    "PNP characteristics",
                    Voltage(0, "Base bias"),
                    Current(1, "Collector")
                ),
                example!(
                    "transswitch",
                    "Bipolar transistor switch",
                    Voltage(4, "Load"),
                    Current(1, "Collector")
                ),
                example!(
                    "follower",
                    "Emitter follower",
                    Voltage(5, "Input"),
                    Voltage(8, "Output")
                ),
                example!(
                    "ceamp",
                    "Common-emitter amplifier",
                    Voltage(8, "Input"),
                    Voltage(10, "Output")
                ),
            ],
        ),
        (
            "MOSFETs",
            &[
                example!(
                    "nmosfet",
                    "N-channel characteristics",
                    Voltage(1, "Gate"),
                    Current(0, "Drain")
                ),
                example!(
                    "pmosfet",
                    "P-channel characteristics",
                    Voltage(0, "Gate"),
                    Current(1, "Drain")
                ),
                example!(
                    "mosswitch",
                    "MOSFET switch",
                    Voltage(1, "Load"),
                    Current(2, "Drain")
                ),
            ],
        ),
    ];

    pub fn traces(self, circuit: &Circuit) -> Vec<TraceChannel> {
        let voltage = |index: usize, label: &str| {
            let node = &circuit.nodes[index];
            let pins = node.pins();
            let pin = |i: usize| node.transform(pins[i].offset);
            let target = if pins.len() == 1 {
                TraceTarget::Voltage(pin(0))
            } else {
                TraceTarget::VoltageBetween(pin(0), pin(1))
            };
            TraceChannel {
                target,
                label: label.into(),
            }
        };
        let current = |index, label: &str| TraceChannel {
            target: TraceTarget::Current(index),
            label: label.into(),
        };
        if self.traces.is_empty() {
            return circuit
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| node.kind == Kind::Analog(Part::Probe))
                .map(|(index, node)| voltage(index, node.display_label()))
                .collect();
        }
        self.traces
            .iter()
            .map(|trace| match trace {
                ExampleTrace::Voltage(index, label) => voltage(*index, label),
                ExampleTrace::Current(index, label) => current(*index, label),
            })
            .collect()
    }

    pub fn native_document(self) -> &'static str {
        self.json
    }

    pub fn circuit(self) -> Result<Circuit, String> {
        Circuit::from_json(self.json)
    }
}

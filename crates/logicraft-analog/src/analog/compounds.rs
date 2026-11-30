//! Expand packaged analog devices to their electrical models after net resolution.
use super::{Branch, PORTS, Parameters, Part};
use crate::circuit::{Circuit, Kind};

type Pins = [Option<usize>; PORTS];

pub(super) struct Primitive {
    pub kind: Part,
    pub analog: Parameters,
    pub initial: u64,
    pub pins: Pins,
    pub optical_transfer: bool,
}

pub(super) struct Compound {
    pub current_pin: usize,
    pub position: Option<u64>,
    /// Child whose live position the part reports.
    pub position_child: Option<usize>,
    children: Vec<(usize, Pins)>,
}

/// Pin ids of a part whose expansion numbers its pins from one.
const SEQUENTIAL: [usize; PORTS] = {
    let mut ids = [0; PORTS];
    let mut index = 0;
    while index < PORTS {
        ids[index] = index + 1;
        index += 1;
    }
    ids
};

/// Resistance limits of a unijunction transistor's lower bar in ohms. The
/// upper one is its conductance of 0.28 mS with no emitter current.
pub(super) const UJT_LOW: f64 = 0.1;
pub(super) const UJT_HIGH: f64 = 1.0 / 0.00028;
/// Gain from a timing resistor's current to the capacitor current.
const VCO_MIRROR: f64 = 1.0;

/// First net id an expansion with sequential pins can use internally.
const INTERNAL: usize = PORTS + 1;

/// The pin that reports a packaged part's current, when this node expands
/// into children.
fn current_pin(kind: Part, analog: Parameters) -> Option<usize> {
    match kind {
        // A single-pole relay is one primitive.
        Part::Relay => (analog.relay_poles() > 1).then_some(0),
        // A MOSFET with a body pin adds the two body junctions.
        Part::Nmos | Part::Pmos => (analog.structure(kind, 0) != 0).then_some(1),
        _ => analog
            .logic_outputs(kind)
            .map(|outputs| outputs.start)
            .or(kind.compound_current_pin()),
    }
}

impl Compound {
    /// Branch index of the child added at the given position.
    pub(super) fn child(&self, position: usize) -> usize {
        self.children[position].0
    }

    pub(super) fn pin_currents(
        &self,
        branches: &[Option<Branch>],
        solution: &[f64],
    ) -> [f64; PORTS] {
        let mut totals = [0.0; PORTS];
        for (child, terminals) in &self.children {
            let currents = branches[*child].unwrap().pin_currents(solution);
            for (&terminal, current) in terminals.iter().zip(currents) {
                if let Some(pin) = terminal {
                    totals[pin] += current;
                }
            }
        }
        totals
    }
}

struct Expansion<'a> {
    base: usize,
    external: &'static [usize],
    nets: Vec<Option<Option<usize>>>,
    next_net: &'a mut usize,
    children: &'a mut Vec<Option<Primitive>>,
    ports: Vec<(usize, Pins)>,
}

impl Expansion<'_> {
    fn net(&mut self, id: usize) -> Option<usize> {
        if id >= self.nets.len() {
            self.nets.resize(id + 1, None);
        }
        *self.nets[id].get_or_insert_with(|| {
            let index = *self.next_net;
            *self.next_net += 1;
            Some(index)
        })
    }

    fn add(&mut self, kind: Part, ids: &[usize], configure: impl FnOnce(&mut Parameters)) {
        let mut pins = [None; PORTS];
        let mut external_ports = [None; PORTS];
        assert_eq!(ids.len(), kind.terminals());
        for (i, &id) in ids.iter().enumerate() {
            pins[i] = self.net(id);
            external_ports[i] = self.external.iter().position(|&net| net == id);
        }
        let mut analog = Parameters::new(Kind::Analog(kind));
        configure(&mut analog);
        self.ports
            .push((self.base + self.children.len(), external_ports));
        self.children.push(Some(Primitive {
            kind,
            analog,
            initial: 0,
            pins,
            optical_transfer: false,
        }));
    }

    fn value(&mut self, kind: Part, pins: &[usize], value: f64) {
        self.add(kind, pins, |parameters| {
            // The internal models can use component values beyond the editor's range.
            parameters.set_internal_value(value);
        });
    }

    fn contact(&mut self, pins: &[usize], value: f64, closed: bool) {
        self.value(Part::Switch, pins, value);
        self.children.last_mut().unwrap().as_mut().unwrap().initial = u64::from(closed);
    }
}

pub(super) fn expand(
    circuit: &Circuit,
    pins: Vec<Pins>,
    next_net: &mut usize,
) -> (Vec<Option<Primitive>>, Vec<Option<Compound>>) {
    let mut parts = Vec::with_capacity(circuit.nodes.len());
    let mut parents = Vec::with_capacity(circuit.nodes.len());
    let mut children = Vec::new();
    for (node, pins) in circuit.nodes.iter().zip(pins) {
        let Kind::Analog(kind) = node.kind else {
            parts.push(None);
            parents.push(None);
            continue;
        };
        let Some(current_pin) = current_pin(kind, node.analog) else {
            let mut analog = node.analog;
            let kind = match kind {
                Part::PhysicalWire => {
                    analog.set_internal_value(analog.value() * analog.extra(0));
                    Part::Resistor
                }
                Part::DistributedCable => {
                    let length = analog.value();
                    analog.set_internal_value(analog.extra(0));
                    analog.set_internal_extra(0, length * analog.extra(1) * 1e-3);
                    analog.set_internal_extra(1, length * analog.extra(2));
                    Part::TransmissionLine
                }
                _ => kind,
            };
            parts.push(Some(Primitive {
                kind,
                analog,
                initial: node.initial,
                pins,
                optical_transfer: false,
            }));
            parents.push(None);
            continue;
        };
        let external: &[usize] = match kind {
            Part::Ndarlington | Part::Pdarlington => &[1, 2, 3],
            Part::Optocoupler => &[6, 2, 4, 5],
            Part::Norton => &[3, 1, 4],
            Part::Ota => &[7, 5, 15, 1, 13],
            Part::OpAmp741 => &[2, 3, 6, 7, 4],
            Part::Dpdt => &[1, 2, 3, 4, 5, 6],
            Part::CrossSwitch => &[1, 2, 3, 4],
            Part::MakeBeforeBreak => &[1, 2, 3],
            Part::DFlipFlop | Part::JkFlipFlop | Part::Timer555 => &[1, 2, 3, 4, 5, 6, 7, 8],
            _ => &SEQUENTIAL,
        };
        let mut expansion = Expansion {
            base: circuit.nodes.len(),
            external,
            nets: vec![Some(None)],
            next_net,
            children: &mut children,
            ports: Vec::new(),
        };
        for (&id, pin) in external.iter().zip(pins) {
            if id >= expansion.nets.len() {
                expansion.nets.resize(id + 1, None);
            }
            expansion.nets[id] = Some(pin);
        }
        match kind {
            Part::CrtDisplay => {
                if node.analog.value() > 0.0 {
                    for channel in 1..=3 {
                        expansion.value(
                            Part::Resistor,
                            &[channel, 6],
                            node.analog.value().max(1e-6),
                        );
                    }
                }
            }
            Part::Cable => {
                let length = node.analog.value();
                let conductor = length * node.analog.extra(0);
                let return_resistance = length * node.analog.extra(1);
                let inductance = length * node.analog.extra(2) * 1e-6;
                // Capacitor values are expressed in microfarads.
                let end_capacitance = length * node.analog.extra(3) * 0.5e-6;
                if inductance > 0.0 {
                    expansion.add(Part::Inductor, &[1, 3], |parameters| {
                        parameters.set_internal_value(inductance);
                        parameters.set_series_resistance(conductor);
                    });
                } else {
                    expansion.value(Part::Resistor, &[1, 3], conductor);
                }
                expansion.value(Part::Resistor, &[2, 4], return_resistance);
                if end_capacitance > 0.0 {
                    expansion.value(Part::Capacitor, &[1, 2], end_capacitance);
                    expansion.value(Part::Capacitor, &[3, 4], end_capacitance);
                }
            }
            Part::Ndarlington | Part::Pdarlington => {
                let transistor = if kind == Part::Ndarlington {
                    Part::Npn
                } else {
                    Part::Pnp
                };
                expansion.value(transistor, &[1, 2, 4], node.analog.value());
                expansion.value(transistor, &[4, 2, 3], node.analog.value());
            }
            Part::Optocoupler => {
                expansion.add(Part::Diode, &[6, 1], |parameters| {
                    parameters.set_extra(Part::Diode, 0, 1.714e-7);
                    parameters.set_extra(Part::Diode, 1, 4.077);
                });
                expansion.value(Part::Cccs, &[1, 2, 3, 4], node.analog.value() / 100.0);
                expansion
                    .children
                    .last_mut()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .optical_transfer = true;
                expansion.value(Part::Npn, &[3, 4, 5], 700.0);
            }
            Part::Norton => {
                expansion.add(Part::Diode, &[1, 0], |_| {});
                expansion.add(Part::Diode, &[2, 0], |_| {});
                expansion.value(Part::Cccs, &[3, 2, 1, 0], -1.0);
                expansion.add(Part::OpAmp, &[1, 0, 4], |parameters| {
                    parameters.set_extra(Part::OpAmp, 0, 12.0);
                    parameters.set_extra(Part::OpAmp, 1, 0.0);
                });
            }
            Part::Ota => {
                expansion.value(Part::DcRail, &[4], node.analog.extra(0));
                expansion.value(Part::DcRail, &[10], node.analog.extra(1));
                for pins in [
                    [1, 2, 3],
                    [3, 1, 4],
                    [3, 3, 4],
                    [5, 6, 2],
                    [7, 8, 2],
                    [14, 14, 4],
                    [14, 12, 4],
                    [12, 13, 14],
                    [15, 15, 5],
                    [15, 15, 7],
                ] {
                    expansion.add(Part::Npn, &pins, |_| {});
                }
                for pins in [
                    [9, 6, 10],
                    [9, 9, 10],
                    [6, 12, 9],
                    [11, 8, 10],
                    [11, 11, 10],
                    [8, 13, 11],
                ] {
                    expansion.add(Part::Pnp, &pins, |_| {});
                }
            }
            Part::DFlipFlop | Part::JkFlipFlop => {
                // Q and its complement are gate outputs that the solver's
                // logic device drives. Net 0 is ground.
                let outputs = if kind == Part::DFlipFlop {
                    [2, 3]
                } else {
                    [4, 5]
                };
                for (net, inverted) in outputs.into_iter().zip([false, true]) {
                    let source = node.analog;
                    expansion.add(Part::NotGate, &[0, net], |parameters| {
                        parameters.set_extra(Part::NotGate, 0, source.extra(0));
                        parameters.set_extra(Part::NotGate, 1, source.extra(1));
                        let high = (source.extra(2) != 0.0) != inverted;
                        parameters.set_extra(Part::NotGate, 2, f64::from(high));
                    });
                }
            }
            part if node.analog.logic_outputs(part).is_some() => {
                // One output stage per driven pin. A converter's analog
                // output has no family resistance or delay.
                let source = node.analog;
                let family = if part == Part::Dac {
                    super::logic::Family::Ideal.field()
                } else {
                    source.extra(0)
                };
                for pin in source.logic_outputs(part).unwrap() {
                    expansion.add(Part::NotGate, &[0, pin + 1], |parameters| {
                        parameters.set_extra(Part::NotGate, 0, family);
                        parameters.set_extra(Part::NotGate, 1, source.extra(1));
                    });
                }
            }
            Part::Nmos | Part::Pmos => {
                // Pins: 1 gate, 2 drain, 3 source, 4 body. The channel
                // conducts either way, and the body forms a junction with
                // each end of it.
                let source = node.analog;
                expansion.add(kind, &[1, 2, 3], |parameters| {
                    *parameters = source;
                    parameters.set_structure(kind, 0, 0);
                    parameters.set_extra(kind, 2, 0.0);
                });
                if source.extra(2) != 0.0 {
                    for end in [2, 3] {
                        let pins = if kind == Part::Nmos {
                            [4, end]
                        } else {
                            [end, 4]
                        };
                        expansion.add(Part::Diode, &pins, |_| {});
                    }
                }
            }
            Part::Ujt => {
                // Pins: 1 emitter, 2 base 1, 3 base 2. CircuitJS1's 2N2646
                // network: the emitter junction meets the bar at net 15,
                // 2518 Ω from base 2. The lower bar is a resistance that
                // the solver's logic device lowers as the emitter current
                // rises, in parallel with 35 pF and in series with 38.15 Ω.
                expansion.add(Part::Diode, &[1, INTERNAL], |_| {});
                expansion.add(Part::Memristor, &[INTERNAL, INTERNAL + 1], |parameters| {
                    parameters.set_internal_value(UJT_LOW);
                    parameters.set_internal_extra(0, UJT_HIGH);
                    // The state changes only when the device sets it.
                    parameters.set_internal_extra(2, 0.0_f64);
                });
                expansion.value(Part::Capacitor, &[INTERNAL, INTERNAL + 1], 3.5e-5);
                expansion.value(Part::Resistor, &[INTERNAL + 1, 2], 38.15);
                expansion.value(Part::Resistor, &[3, INTERNAL], 2518.0);
            }
            Part::Vco => {
                // Pins: 1 input, 2 output, 3 and 4 capacitor, 5 and 6
                // resistors. The R1 pin follows the input and the R2 pin
                // sits at 5 V. The sum of their currents flows from net 16
                // to net 17, and four switches steer it through the
                // capacitor in the direction the logic device selects.
                let (follower, supply, from, to) =
                    (INTERNAL, INTERNAL + 3, INTERNAL + 1, INTERNAL + 2);
                let ideal = super::logic::Family::Ideal.field();
                expansion.add(Part::NotGate, &[0, 2], |parameters| {
                    parameters.set_extra(Part::NotGate, 0, ideal);
                });
                for (pins, closed) in [
                    ([from, 4], true),
                    ([to, 3], true),
                    ([from, 3], false),
                    ([to, 4], false),
                ] {
                    expansion.add(Part::SparkGap, &pins, |parameters| {
                        parameters.set_internal_value(f64::INFINITY);
                        parameters.set_extra(Part::SparkGap, 0, 1e-3);
                        parameters.set_extra(Part::SparkGap, 1, 1e9);
                        parameters.set_extra(Part::SparkGap, 2, 0.0);
                    });
                    expansion
                        .children
                        .last_mut()
                        .unwrap()
                        .as_mut()
                        .unwrap()
                        .initial = u64::from(closed);
                }
                expansion.value(Part::Vcvs, &[1, 0, follower, 0], 1.0);
                expansion.value(Part::Cccs, &[follower, 5, from, to], VCO_MIRROR);
                expansion.value(Part::DcRail, &[supply], 5.0);
                expansion.value(Part::Cccs, &[supply, 6, from, to], VCO_MIRROR);
                expansion.value(Part::Resistor, &[3, 4], 1e6);
                expansion.value(Part::Resistor, &[to, 0], 1e6);
            }
            Part::Scr => {
                // Pins: 1 anode, 2 cathode, 3 gate. The main path is a
                // switch in series with one diode, or with two opposed
                // diodes when bidirectional. The solver's logic device closes the switch, which
                // never fires or releases by itself.
                let source = node.analog;
                let switch = |expansion: &mut Expansion<'_>, pins: [usize; 2], on: f64| {
                    expansion.add(Part::SparkGap, &pins, |parameters| {
                        parameters.set_internal_value(f64::INFINITY);
                        parameters.set_extra(Part::SparkGap, 0, on);
                        parameters.set_extra(Part::SparkGap, 1, 1e6);
                        parameters.set_extra(Part::SparkGap, 2, 0.0);
                    });
                };
                if source.structure(kind, 0) == 0 {
                    switch(&mut expansion, [1, INTERNAL], 0.0105);
                    expansion.add(Part::Diode, &[INTERNAL, 2], |_| {});
                } else {
                    expansion.add(Part::Diode, &[1, INTERNAL], |_| {});
                    expansion.add(Part::Diode, &[INTERNAL, 1], |_| {});
                    switch(&mut expansion, [INTERNAL, 2], 0.01);
                }
                expansion.value(Part::Resistor, &[3, 2], source.extra(1));
            }
            Part::Timer555 => {
                // Pins: 1 discharge, 2 trigger, 3 threshold, 4 Vcc, 5 control,
                // 6 output, 7 reset, 8 ground. Net 9 is the output stage and
                // net 10 closes the discharge switch.
                let high = node.analog.extra(0) != 0.0;
                let ideal = super::logic::Family::Ideal.field();
                expansion.value(Part::Resistor, &[4, 5], 5000.0);
                expansion.value(Part::Resistor, &[5, 8], 10000.0);
                expansion.add(Part::NotGate, &[0, 9], |parameters| {
                    parameters.set_extra(Part::NotGate, 0, ideal);
                    parameters.set_extra(Part::NotGate, 2, f64::from(high));
                });
                expansion.value(Part::Resistor, &[9, 6], 1.0);
                expansion.add(Part::NotGate, &[0, 10], |parameters| {
                    parameters.set_extra(Part::NotGate, 0, ideal);
                    parameters.set_extra(Part::NotGate, 2, f64::from(!high));
                });
                expansion.add(Part::AnalogSwitch, &[1, 8, 10], |parameters| {
                    parameters.set_value(Part::AnalogSwitch, 10.0);
                    parameters.set_extra(Part::AnalogSwitch, 3, 0.0);
                });
            }
            Part::Relay => {
                // The first pole belongs to the relay primitive. Each further
                // pole is a relay with no coil connection. The solver's logic
                // device copies the coil state into it after every step, so
                // all poles move in the same step.
                let source = node.analog;
                expansion.add(Part::Relay, &[1, 2, 3, 4, 5], |parameters| {
                    *parameters = source;
                    parameters.set_relay(1, source.relay_mode());
                });
                for pole in 1..usize::from(source.relay_poles()) {
                    let common = 3 + 3 * pole;
                    expansion.add(
                        Part::Relay,
                        &[0, 0, common, common + 1, common + 2],
                        |parameters| {
                            *parameters = source;
                            parameters.set_relay(1, source.relay_mode());
                        },
                    );
                }
            }
            Part::OpAmp741 => op_amp_741(&mut expansion, node.analog),
            Part::Dpdt | Part::CrossSwitch | Part::MakeBeforeBreak => {
                let position = (node.initial % kind.toggle_positions()) as usize;
                let r = node.analog.value();
                match kind {
                    Part::Dpdt => {
                        expansion.contact(&[1, 2 + position], r, true);
                        expansion.contact(&[4, 5 + position], r, true);
                    }
                    Part::CrossSwitch => {
                        expansion.contact(&[1, 2 + 2 * position], r, true);
                        expansion.contact(&[3, 4 - 2 * position], r, true);
                    }
                    _ => {
                        expansion.contact(&[1, 2], r, position != 2);
                        expansion.contact(&[1, 3], r, position != 0);
                    }
                }
            }
            _ => unreachable!(),
        }
        parts.push(None);
        parents.push(Some(Compound {
            current_pin,
            position: kind
                .mechanical()
                .then(|| node.initial % kind.toggle_positions()),
            position_child: (kind == Part::Relay).then(|| expansion.ports[0].0),
            children: expansion.ports,
        }));
    }
    parts.append(&mut children);
    (parts, parents)
}

fn op_amp_741(model: &mut Expansion<'_>, settings: Parameters) {
    use Part::{Npn, Pnp};
    let current_scale = settings.extra(0) / 23.1;
    let selected_beta = 100.0 * current_scale;
    for (index, (part, pins)) in [
        (Npn, [3, 8, 9]),
        (Npn, [2, 8, 10]),
        (Pnp, [11, 12, 9]),
        (Pnp, [11, 13, 10]),
        (Npn, [14, 12, 1]),
        (Npn, [14, 13, 5]),
        (Npn, [12, 7, 14]),
        (Pnp, [8, 8, 7]),
        (Pnp, [8, 11, 7]),
        (Npn, [17, 11, 16]),
        (Npn, [17, 17, 4]),
        (Pnp, [18, 18, 7]),
        (Pnp, [18, 20, 7]),
        (Npn, [20, 7, 25]),
        (Npn, [13, 22, 24]),
        (Npn, [21, 20, 22]),
        (Npn, [25, 20, 6]),
        (Npn, [24, 22, 23]),
        (Pnp, [22, 4, 15]),
        (Npn, [23, 13, 4]),
    ]
    .into_iter()
    .enumerate()
    {
        model.value(
            part,
            &pins,
            if matches!(index, 13 | 18) {
                selected_beta
            } else {
                100.0
            },
        );
    }
    model.value(Part::Capacitor, &[13, 20], 30e-6 * 0.6 / settings.value());
    for (pins, resistance) in [
        ([15, 6], 50.0 / current_scale),
        ([6, 25], 25.0 / current_scale),
        ([4, 1], 1e3),
        ([4, 14], 50e3),
        ([4, 5], 1e3),
        ([4, 16], 5e3),
        ([4, 24], 50e3),
        ([4, 23], 50.0),
        ([17, 18], 39e3),
        ([22, 21], 7500.0),
        ([21, 20], 4500.0),
    ] {
        model.value(Part::Resistor, &pins, resistance);
    }
}

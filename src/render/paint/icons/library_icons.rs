//! Compact component symbols drawn in a common 20 × 18 pixel area.
use super::{AnalogPart, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, vec2};
use eframe::egui::{Align2, Color32};
use std::f32::consts::PI;

struct Glyph<'a> {
    painter: &'a Painter,
    center: Pos2,
    stroke: Stroke,
}

impl Glyph<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.center + vec2(x, y)
    }

    fn line(&self, from: (f32, f32), to: (f32, f32)) {
        self.painter
            .line_segment([self.at(from.0, from.1), self.at(to.0, to.1)], self.stroke);
    }

    fn path(&self, points: &[(f32, f32)]) {
        self.painter.add(Shape::line(
            points.iter().map(|&(x, y)| self.at(x, y)).collect(),
            self.stroke,
        ));
    }

    fn circle(&self, x: f32, y: f32, r: f32) {
        self.painter.circle_stroke(self.at(x, y), r, self.stroke);
    }

    fn dot(&self, x: f32, y: f32) {
        self.painter
            .circle_filled(self.at(x, y), 1.2, self.stroke.color);
    }

    fn rect(&self, w: f32, h: f32) {
        self.painter.rect_stroke(
            Rect::from_center_size(self.center, vec2(w, h)),
            1.6,
            self.stroke,
            StrokeKind::Inside,
        );
    }

    fn arrow(&self, from: (f32, f32), to: (f32, f32)) {
        let start = self.at(from.0, from.1);
        let tip = self.at(to.0, to.1);
        let direction = (tip - start).normalized();
        self.painter.line_segment([start, tip], self.stroke);
        for side in [-1.0, 1.0] {
            self.painter.line_segment(
                [tip, tip - 2.7 * direction + side * 1.7 * direction.rot90()],
                self.stroke,
            );
        }
    }

    fn text(&self, x: f32, y: f32, text: &str, point_size: f32) {
        super::mono(
            self.painter,
            self.at(x, y),
            Align2::CENTER_CENTER,
            text,
            point_size,
            self.stroke.color,
        );
    }

    fn leads(&self, half_width: f32) {
        self.line((-10., 0.), (-half_width, 0.));
        self.line((half_width, 0.), (10., 0.));
    }

    fn resistor(&self) {
        self.leads(6.0);
        self.path(&[
            (-6., 0.),
            (-5., -2.5),
            (-3., 2.5),
            (-1., -2.5),
            (1., 2.5),
            (3., -2.5),
            (5., 2.5),
            (6., 0.),
        ]);
    }

    fn coil(&self, origin: Vec2, along: Vec2, across: Vec2) {
        let points = (0..=24)
            .map(|i| {
                let distance = i as f32 / 2.0 - 6.0;
                self.center
                    + origin
                    + along * distance
                    + across * (2.5 * (i as f32 * PI / 8.0).sin().abs())
            })
            .collect();
        self.painter.add(Shape::line(points, self.stroke));
    }

    fn wave(&self, part: AnalogPart) {
        use AnalogPart::*;
        let wave: &[(f32, f32)] = match part {
            SquareVoltage | SquareRail | Clock => &[
                (-4., 2.),
                (-2., 2.),
                (-2., -2.),
                (2., -2.),
                (2., 2.),
                (4., 2.),
            ],
            TriangleVoltage => &[(-4., 2.), (-2., -2.), (0., 2.), (2., -2.), (4., 2.)],
            SawVoltage => &[(-4., 2.), (0., -2.), (0., 2.), (4., -2.)],
            PulseVoltage => &[
                (-4., 2.),
                (-1., 2.),
                (-1., -2.),
                (1., -2.),
                (1., 2.),
                (4., 2.),
            ],
            Sweep => &[
                (-4., 1.),
                (-2., -2.),
                (0., 2.),
                (1.5, -2.),
                (3., 2.),
                (4., -2.),
            ],
            Noise => &[
                (-4., 1.),
                (-2.6, -2.),
                (-1.1, 2.5),
                (0., 0.),
                (1.3, 2.),
                (2.2, -2.5),
                (4., 1.),
            ],
            _ => &[
                (-4., 0.),
                (-2.5, -2.),
                (-1., -1.7),
                (1., 1.7),
                (2.5, 2.),
                (4., 0.),
            ],
        };
        self.path(wave);
    }

    fn triangle(&self) {
        self.path(&[(-7., -7.), (8., 0.), (-7., 7.), (-7., -7.)]);
        self.line((8., 0.), (10., 0.));
    }

    fn diode(&self) {
        self.path(&[(-5., -4.), (3., 0.), (-5., 4.), (-5., -4.)]);
        self.line((3., -4.5), (3., 4.5));
        self.leads(5.0);
        self.line((3., 0.), (5., 0.));
    }

    fn meter(&self, caption: &str) {
        self.circle(0., 0., 6.4);
        self.leads(6.4);
        self.text(0., 0., caption, 8.);
    }
}

pub(super) fn analog(painter: &Painter, center: Pos2, part: AnalogPart, color: Color32) {
    use AnalogPart::*;
    let g = Glyph {
        painter,
        center,
        stroke: Stroke::new(1.15, color),
    };
    match part {
        CrtDisplay => {
            g.path(&[(-9., -7.), (9., -7.), (10., 5.), (-10., 5.), (-9., -7.)]);
            g.line((-6., -2.), (6., -2.));
            g.line((-6., 1.), (6., 1.));
            g.line((-4., 8.), (4., 8.));
        }
        Resistor | Potentiometer | Photoresistor | Thermistor => {
            g.resistor();
            match part {
                Potentiometer => g.arrow((4.5, -7.5), (0., -2.)),
                Photoresistor => {
                    g.arrow((-7.5, -7.5), (-4., -4.));
                    g.arrow((-2.8, -7.5), (0.7, -4.));
                }
                Thermistor => g.path(&[(-4., 6.), (-1., 6.), (4., -6.)]),
                _ => {}
            }
        }
        Capacitor | PolarCapacitor | Crystal => {
            let plate = if part == Crystal { 4. } else { 2.1 };
            g.leads(plate);
            g.line((-plate, -5.), (-plate, 5.));
            if part == PolarCapacitor {
                g.path(&[(4., -5.), (2.6, -3.), (2.1, 0.), (2.6, 3.), (4., 5.)]);
                g.line((-8., -5.5), (-4., -5.5));
                g.line((-6., -7.5), (-6., -3.5));
            } else {
                g.line((plate, -5.), (plate, 5.));
                if part == Crystal {
                    g.rect(4.6, 7.5);
                }
            }
        }
        Inductor => {
            g.leads(6.);
            g.coil(Vec2::ZERO, Vec2::X, -Vec2::Y);
        }
        Transformer | TappedTransformer => {
            g.coil(vec2(-4., 0.), Vec2::Y, Vec2::X);
            g.coil(vec2(4., 0.), Vec2::Y, -Vec2::X);
            for y in [-6., 6.] {
                g.line((-10., y), (-4., y));
                g.line((4., y), (10., y));
            }
            g.line((0., -7.), (0., 7.));
            if part == TappedTransformer {
                g.line((1.5, 0.), (10., 0.));
                g.dot(3.9, 0.);
            }
        }
        PhysicalWire => {
            g.leads(5.);
            g.rect(10., 4.);
        }
        Cable => {
            g.line((-10., -5.), (10., -5.));
            g.line((-10., 5.), (10., 5.));
            for x in [-5., 5.] {
                g.line((x, -5.), (x, -1.));
                g.line((x, 1.), (x, 5.));
                g.line((x - 2., -1.), (x + 2., -1.));
                g.line((x - 2., 1.), (x + 2., 1.));
            }
        }
        TransmissionLine | DistributedCable => {
            for y in [-4., 4.] {
                g.line((-10., y), (10., y));
                g.circle(-6.5, y, 1.4);
                g.circle(6.5, y, 1.4);
            }
            if part == DistributedCable {
                g.arrow((-4., 1.), (4., 1.));
                g.arrow((4., -1.), (-4., -1.));
            } else {
                g.arrow((-3., 0.), (3., 0.));
            }
        }
        Gyrator => {
            g.rect(13., 13.);
            for y in [-3.5, 3.5] {
                g.line((-10., y), (-6.5, y));
                g.line((6.5, y), (10., y));
            }
            g.arrow((-4., -2.5), (4., -2.5));
            g.arrow((4., 2.5), (-4., 2.5));
        }
        Memristor | Fuse | SparkGap => {
            g.leads(6.5);
            match part {
                Memristor => {
                    g.rect(13., 8.);
                    for x in [-3., 0., 3.] {
                        g.line((x, -3.), (x, 3.));
                    }
                }
                Fuse => {
                    g.rect(13., 7.);
                    g.line((-6.5, 0.), (6.5, 0.));
                }
                _ => {
                    g.path(&[(-6.5, 0.), (-3., -3.), (-3., 3.), (-6.5, 0.)]);
                    g.path(&[(6.5, 0.), (3., -3.), (3., 3.), (6.5, 0.)]);
                    g.path(&[(1., -7.), (-1., -3.), (1., -3.), (-1., 1.)]);
                }
            }
        }
        Ground => {
            g.line((0., -7.), (0., 0.));
            for (y, width) in [(0., 6.), (3., 4.), (6., 2.)] {
                g.line((-width, y), (width, y));
            }
        }
        Battery => {
            g.leads(5.5);
            for (x, y) in [(-5.5, 6.), (-1.8, 3.), (1.8, 6.), (5.5, 3.)] {
                g.line((x, -y), (x, y));
            }
        }
        DcVoltage | DcRail | VariableRail | Current => {
            g.circle(0., 0., 6.1);
            if matches!(part, DcVoltage | Current) {
                g.leads(6.1);
            } else {
                g.line((0., 6.1), (0., 8.8));
            }
            if part == Current {
                g.arrow((-3.6, 0.), (3.6, 0.));
            } else {
                g.line((-3.7, 0.), (3.7, 0.));
                g.line((0., -3.7), (0., 3.7));
                if part == VariableRail {
                    g.arrow((-5.5, 5.5), (6.7, -6.7));
                }
            }
        }
        AcVoltage | AcRail | SquareVoltage | SquareRail | TriangleVoltage | SawVoltage
        | PulseVoltage | Sweep | Noise => {
            g.circle(0., 0., 6.1);
            if matches!(
                part,
                AcVoltage | SquareVoltage | TriangleVoltage | SawVoltage | PulseVoltage
            ) {
                g.leads(6.1);
            } else {
                g.line((0., 6.1), (0., 8.8));
            }
            g.wave(part);
        }
        Clock | Am | Fm => {
            g.rect(17., 13.);
            if part == Clock {
                g.wave(part);
            } else {
                g.text(0., 0., if part == Am { "AM" } else { "FM" }, 8.);
            }
        }
        Antenna => {
            g.line((0., -5.5), (0., 7.8));
            g.path(&[(-7., -6.), (0., 0.), (7., -6.)]);
            g.line((-5., -6.), (5., -6.));
        }
        Switch | PushSwitch | Spdt | MakeBeforeBreak | AnalogSwitch | AnalogSwitchSpdt | Dpdt
        | CrossSwitch | Relay => match part {
            Dpdt | CrossSwitch | Relay => {
                for y in [-4.5, 4.5] {
                    g.line((-10., y), (-5.5, y));
                    g.line((5.5, y), (10., y));
                }
                if part == CrossSwitch {
                    g.line((-5.5, -4.5), (5.5, 4.5));
                    g.line((-5.5, 4.5), (5.5, -4.5));
                } else if part == Relay {
                    g.line((-5.5, -4.5), (3., -7.5));
                    g.path(&[
                        (-5.5, 4.5),
                        (-4., 2.5),
                        (-2., 4.5),
                        (0., 2.5),
                        (2., 4.5),
                        (4., 2.5),
                        (5.5, 4.5),
                    ]);
                } else {
                    g.line((-5.5, -4.5), (4., -7.5));
                    g.line((-5.5, 4.5), (4., 1.5));
                    g.line((-0.5, -3.5), (-0.5, 1.));
                }
            }
            Spdt | AnalogSwitchSpdt | MakeBeforeBreak => {
                g.line((-10., 0.), (-4., 0.));
                g.dot(-4., 0.);
                let throws: &[f32] = if part == Spdt {
                    &[-6., 0., 6.]
                } else {
                    &[-4., 4.]
                };
                for &y in throws {
                    g.dot(4., y);
                    g.line((4., y), (10., y));
                }
                g.line((-4., 0.), (4., throws[0]));
                if part == MakeBeforeBreak {
                    g.line((-4., 0.), (4., 4.));
                }
                if part == AnalogSwitchSpdt {
                    g.path(&[(-1., 7.5), (-1., 3.), (-3., 3.)]);
                }
            }
            _ => {
                g.leads(5.);
                g.dot(-5., 0.);
                g.dot(5., 0.);
                g.line((-5., 0.), (4., -4.));
                if part == PushSwitch {
                    g.path(&[(-3., -6.5), (0., -6.5), (3., -6.5)]);
                    g.line((0., -6.5), (0., -2.5));
                }
                if part == AnalogSwitch {
                    g.path(&[(-1., 7.5), (-1., 3.), (-3., 3.)]);
                }
            }
        },
        Diode | ConfigurableDiode | Zener | TunnelDiode | Varactor | Led => {
            g.diode();
            match part {
                Zener => {
                    g.line((3., -4.5), (0., -6.));
                    g.line((3., 4.5), (6., 6.));
                }
                TunnelDiode => {
                    for y in [-4.5, 4.5] {
                        g.line((3., y), (6., y));
                    }
                }
                Varactor => g.line((5.5, -4.5), (5.5, 4.5)),
                Led => {
                    g.arrow((-2., -3.5), (1., -7.5));
                    g.arrow((3.2, -3.5), (6.2, -7.5));
                }
                ConfigurableDiode => g.dot(8.0, -7.5),
                _ => {}
            }
        }
        Lamp => {
            g.circle(0., 0., 6.3);
            g.leads(6.3);
            g.line((-3.8, -3.8), (3.8, 3.8));
            g.line((-3.8, 3.8), (3.8, -3.8));
        }
        Optocoupler => {
            g.rect(20., 14.);
            g.path(&[(-7., -4.), (-3., 0.), (-7., 4.), (-7., -4.)]);
            g.arrow((-1., -3.), (3., -3.));
            g.arrow((-1., 2.), (3., 2.));
            g.line((5., -4.), (5., 4.));
            g.path(&[(8., -4.), (5., 0.), (8., 4.)]);
        }
        Npn | Pnp | ConfigurableBjt | Ndarlington | Pdarlington => {
            let pnp = matches!(part, Pnp | Pdarlington);
            let pair = matches!(part, Ndarlington | Pdarlington);
            g.line((-10., 0.), (-4., 0.));
            g.line((-4., -5.), (-4., 5.));
            g.path(&[(-4., -2.), (4., -6.), (9., -6.)]);
            if pnp {
                g.arrow((5., 6.), (-3., 2.));
            } else {
                g.arrow((-4., 2.), (5., 6.));
            }
            g.line((5., 6.), (9., 6.));
            if pair {
                g.line((-7., -4.5), (-7., 4.5));
            }
            if part == ConfigurableBjt {
                g.dot(8.0, -9.0);
            }
        }
        Nmos | Pmos | ConfigurableMosfet | Njfet | Pjfet => {
            let p_channel = matches!(part, Pmos | Pjfet);
            let mos = matches!(part, Nmos | Pmos | ConfigurableMosfet);
            g.path(&[(9., -6.), (2.5, -6.), (2.5, 6.), (9., 6.)]);
            if mos {
                g.line((-3., -5.), (-3., 5.));
                if p_channel {
                    g.circle(-5., 0., 1.7);
                    g.line((-10., 0.), (-6.7, 0.));
                } else {
                    g.line((-10., 0.), (-3., 0.));
                }
            } else if p_channel {
                g.arrow((2.5, 0.), (-8., 0.));
            } else {
                g.arrow((-10., 0.), (2.5, 0.));
            }
            if part == ConfigurableMosfet {
                g.dot(8.0, -9.0);
            }
        }
        Triode => {
            g.circle(0., 0., 6.8);
            g.line((-10., 0.), (-4., 0.));
            for x in [-4., -1., 2.] {
                g.line((x, 0.), (x + 1.4, 0.));
            }
            g.path(&[(-3., -3.2), (3., -3.2), (3., -7.5)]);
            g.path(&[(-2.8, 4.5), (-0.4, 2.4), (2.4, 4.5), (2.4, 7.5)]);
        }
        OpAmp | ConfigurableOpAmp | OpAmp741 | Norton | Ota | Comparator | Schmitt
        | InvertingSchmitt | DelayBuffer | TriStateBuffer => {
            g.triangle();
            match part {
                OpAmp => g.text(-3., 0., "±", 8.),
                ConfigurableOpAmp => {
                    g.text(-3., 0., "±", 8.);
                    g.line((0., -8.), (0., -4.));
                    g.line((0., 4.), (0., 8.));
                }
                OpAmp741 => g.text(-2.6, 0., "741", 6.5),
                Norton => g.text(-2.5, 0., "I", 8.),
                Ota => g.text(-2.6, 0., "gm", 7.5),
                Comparator => g.text(-2.8, 0., ">", 8.5),
                Schmitt | InvertingSchmitt => {
                    g.path(&[
                        (-5., 2.),
                        (-3., 2.),
                        (1., -2.),
                        (-2., -2.),
                        (-5., 2.),
                        (-2., 2.),
                    ]);
                    if part == InvertingSchmitt {
                        g.painter.circle_filled(g.at(8.5, 0.), 2., super::SURFACE);
                        g.circle(8.5, 0., 1.7);
                    }
                }
                DelayBuffer => {
                    g.circle(-2.5, 0., 3.2);
                    g.path(&[(-2.5, -2.), (-2.5, 0.), (-1., 0.7)]);
                }
                _ => g.path(&[(2.5, 6.), (2.5, 2.5), (0.5, 2.5)]),
            }
        }
        Vcvs | Vccs | Ccvs | Cccs => {
            let voltage = matches!(part, Vcvs | Ccvs);
            g.path(&[(-6., 0.), (1., -7.5), (8., 0.), (1., 7.5), (-6., 0.)]);
            g.text(
                -8.,
                -5.,
                if matches!(part, Vcvs | Vccs) {
                    "V"
                } else {
                    "I"
                },
                6.5,
            );
            if voltage {
                g.line((1., -2.1), (1., 2.1));
                g.line((-1.1, 0.), (3.1, 0.));
            } else {
                g.arrow((1., 3.), (1., -3.));
            }
        }
        CciiPlus | CciiMinus => {
            g.rect(15., 12.);
            g.line((-10., -3.), (-7.5, -3.));
            g.line((-10., 3.), (-7.5, 3.));
            g.line((7.5, 0.), (10., 0.));
            g.text(0., 0., if part == CciiPlus { "I+" } else { "I−" }, 8.5);
        }
        Probe => {
            g.path(&[
                (-8., 6.),
                (-4., 2.),
                (-1., 2.),
                (6., -5.),
                (3., -8.),
                (-4., -1.),
                (-4., 2.),
            ]);
            g.dot(-8., 6.);
        }
        LogicInput => {
            g.circle(0., -1.5, 6.1);
            g.line((0., 4.6), (0., 8.8));
            g.text(0., -1.5, "H", 8.);
        }
        NotGate => {
            g.path(&[(-7., -7.), (5.5, 0.), (-7., 7.), (-7., -7.)]);
            g.circle(7.2, 0., 1.7);
            g.line((-10., 0.), (-7., 0.));
        }
        AndGate | NandGate | OrGate | NorGate | XorGate => {
            let and_shape = matches!(part, AndGate | NandGate);
            if and_shape {
                g.path(&[
                    (-6., -6.),
                    (0., -6.),
                    (3., -5.),
                    (5.4, -2.6),
                    (6., 0.),
                    (5.4, 2.6),
                    (3., 5.),
                    (0., 6.),
                    (-6., 6.),
                    (-6., -6.),
                ]);
            } else {
                g.path(&[
                    (-6., -6.),
                    (-1., -6.),
                    (3., -4.),
                    (6., 0.),
                    (3., 4.),
                    (-1., 6.),
                    (-6., 6.),
                    (-4.4, 2.),
                    (-4.4, -2.),
                    (-6., -6.),
                ]);
            }
            let back = if and_shape { -6. } else { -4.8 };
            let back = if part == XorGate {
                g.path(&[(-8., -6.), (-6.4, -2.), (-6.4, 2.), (-8., 6.)]);
                -6.8
            } else {
                back
            };
            g.line((-10., -3.), (back, -3.));
            g.line((-10., 3.), (back, 3.));
            if matches!(part, NandGate | NorGate) {
                g.circle(7.6, 0., 1.6);
                g.line((9.2, 0.), (10.5, 0.));
            } else {
                g.line((6., 0.), (10., 0.));
            }
        }
        Speaker => {
            g.path(&[
                (-7., -3.),
                (-3., -3.),
                (3., -7.),
                (3., 7.),
                (-3., 3.),
                (-7., 3.),
                (-7., -3.),
            ]);
            g.path(&[(5.5, -3.5), (7.5, 0.), (5.5, 3.5)]);
        }
        DFlipFlop | JkFlipFlop | Timer555 | Counter => {
            g.path(&[(-7., -7.5), (7., -7.5), (7., 7.5), (-7., 7.5), (-7., -7.5)]);
            g.line((-10., -3.5), (-7., -3.5));
            g.line((7., -3.5), (10., -3.5));
            if part == Timer555 {
                g.text(0., 0., "555", 6.5);
            } else {
                g.path(&[(-7., 1.5), (-4.5, 3.5), (-7., 5.5)]);
                g.line((-10., 3.5), (-7., 3.5));
                let caption = match part {
                    DFlipFlop => "D",
                    JkFlipFlop => "JK",
                    _ => "+1",
                };
                g.text(1., -1., caption, 7.);
            }
        }
        Register => {
            g.path(&[(-7., -7.5), (7., -7.5), (7., 7.5), (-7., 7.5), (-7., -7.5)]);
            for y in [-4.5, -1.5] {
                g.line((-10., y), (-7., y));
                g.line((7., y), (10., y));
            }
            g.path(&[(-7., 2.5), (-4.5, 4.5), (-7., 6.5)]);
            g.line((-10., 4.5), (-7., 4.5));
        }
        Multiplexer => {
            g.path(&[(-5., -8.), (5., -4.5), (5., 4.5), (-5., 8.), (-5., -8.)]);
            for y in [-5., 0., 5.] {
                g.line((-10., y), (-5., y));
            }
            g.line((5., 0.), (10., 0.));
        }
        Ujt => {
            g.line((0., -7.), (0., 7.));
            g.path(&[(0., -4.), (6., -4.), (6., -10.)]);
            g.path(&[(0., 4.), (6., 4.), (6., 10.)]);
            g.path(&[(-10., 5.), (-5., 5.), (0., 0.)]);
            g.path(&[(-3.5, 1.), (0., 0.), (-1., 3.5)]);
        }
        Vco => {
            g.path(&[(-7., -6.5), (7., -6.5), (7., 6.5), (-7., 6.5), (-7., -6.5)]);
            g.line((-10., 0.), (-7., 0.));
            g.line((7., 0.), (10., 0.));
            g.path(&[(-4., 2.), (-4., -2.), (-1., -2.), (-1., 2.), (2., 2.), (2., -2.), (4., -2.)]);
        }
        Adc | Dac => {
            g.path(&[(-7., -6.5), (7., -6.5), (7., 6.5), (-7., 6.5), (-7., -6.5)]);
            g.line((-10., 0.), (-7., 0.));
            g.line((7., 0.), (10., 0.));
            g.text(0., 0., if part == Adc { "A/D" } else { "D/A" }, 5.5);
        }
        Scr => {
            g.line((-10., 0.), (-4., 0.));
            g.line((4., 0.), (10., 0.));
            g.line((4., -6.), (4., 6.));
            g.path(&[(-4., -6.), (-4., 6.), (4., 0.), (-4., -6.)]);
            g.line((4., 6.), (8., 9.));
        }
        DifferentialProbe => g.meter("V"),
        Ammeter => g.meter("A"),
        Ohmmeter => g.meter("Ω"),
        AnalogOutput => {
            g.line((-10., 0.), (-6., 0.));
            g.path(&[
                (-6., -5.),
                (4., -5.),
                (9., 0.),
                (4., 5.),
                (-6., 5.),
                (-6., -5.),
            ]);
            g.dot(0., 0.);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::Kind;
    use eframe::egui::{self, pos2};
    use std::collections::HashMap;

    #[test]
    fn component_icons_are_distinct_and_fit_their_tiles() {
        let context = egui::Context::default();
        let center = pos2(40., 40.);
        let tile = Rect::from_center_size(center, vec2(26., 25.));
        let digital = Kind::library_kinds();
        let analog = AnalogPart::ALL.iter().copied().map(Kind::Analog);
        let mut drawings = HashMap::new();
        for kind in digital.chain(analog) {
            let mut output = context.run_ui(egui::RawInput::default(), |ui| {
                super::super::component_icon(ui.painter(), center, kind, Color32::WHITE);
            });
            output.textures_delta.clear();
            let shapes: Vec<_> = output
                .shapes
                .iter()
                .map(|shape| &shape.shape)
                .filter(|shape| shape.visual_bounding_rect().is_positive())
                .collect();
            assert!(!shapes.is_empty(), "{kind:?}");
            for shape in &shapes {
                assert!(
                    tile.contains_rect(shape.visual_bounding_rect()),
                    "{kind:?}: {shape:?}"
                );
            }
            // Matching symbols across simulation modes are intentional, such as ground.
            let key = (matches!(kind, Kind::Analog(_)), format!("{shapes:?}"));
            assert!(
                drawings.insert(key, kind).is_none(),
                "repeated icon for {kind:?}"
            );
        }
    }
}

use crate::bus::Splitter;
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use crate::package::{DEFAULT_PIN_SPACING, Package};
use crate::subcircuit::Module;
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
};

type Gate = (u16, &'static [u16]);
const QUAD: &[Gate] = &[(3, &[1, 2]), (6, &[4, 5]), (8, &[9, 10]), (11, &[12, 13])];
const QUAD_NOR: &[Gate] = &[(1, &[2, 3]), (4, &[5, 6]), (10, &[8, 9]), (13, &[11, 12])];
const HEX: &[Gate] = &[
    (2, &[1]),
    (4, &[3]),
    (6, &[5]),
    (8, &[9]),
    (10, &[11]),
    (12, &[13]),
];
const TRIPLE: &[Gate] = &[(12, &[1, 2, 13]), (6, &[3, 4, 5]), (8, &[9, 10, 11])];
const DUAL: &[Gate] = &[(6, &[1, 2, 4, 5]), (8, &[9, 10, 12, 13])];

#[derive(Clone, Copy)]
enum Function {
    Gates(Kind, &'static [Gate]),
    Decoder,
    Mux,
    Register,
    SerialLatch { tri_state: bool },
    Buffer,
    Transceiver { invert: bool },
    Adder,
}

pub struct Chip {
    pub number: &'static str,
    pub description: &'static str,
    count: u16,
    function: Function,
}

impl Chip {
    const fn gates(
        number: &'static str,
        description: &'static str,
        kind: Kind,
        gates: &'static [Gate],
    ) -> Self {
        Self {
            number,
            description,
            count: 14,
            function: Function::Gates(kind, gates),
        }
    }

    const fn new(
        number: &'static str,
        description: &'static str,
        count: u16,
        function: Function,
    ) -> Self {
        Self {
            number,
            description,
            count,
            function,
        }
    }

    pub const CATEGORIES: &'static [&'static str] = &[
        "74xx gates",
        "74xx signal routing",
        "74xx arithmetic",
        "74xx registers",
    ];

    pub fn category(&self) -> &'static str {
        match self.function {
            Function::Gates(..) => Self::CATEGORIES[0],
            Function::Decoder | Function::Mux | Function::Buffer | Function::Transceiver { .. } => {
                Self::CATEGORIES[1]
            }
            Function::Adder => Self::CATEGORIES[2],
            Function::Register | Function::SerialLatch { .. } => Self::CATEGORIES[3],
        }
    }

    pub fn palette_kind(&self) -> Kind {
        match self.function {
            Function::Gates(Kind::Not, _) if self.number == "7414" => {
                Kind::Analog(crate::analog::Part::InvertingSchmitt)
            }
            Function::Gates(kind, _) => kind,
            Function::Decoder => Kind::Decoder,
            Function::Mux => Kind::Mux,
            Function::Register => Kind::Register,
            Function::SerialLatch { .. } => Kind::ShiftRegister,
            Function::Buffer => Kind::Driver,
            Function::Transceiver { invert: true } => Kind::Not,
            Function::Transceiver { invert: false } => Kind::Splitter,
            Function::Adder => Kind::Add,
        }
    }

    pub fn datasheet(&self) -> String {
        if let Function::SerialLatch { tri_state } = self.function {
            let suffix = if tri_state { 595 } else { 594 };
            return format!("https://www.ti.com/lit/ds/symlink/sn74hc{suffix}.pdf");
        }
        let suffix = self.number.strip_prefix("74").expect("74xx catalog part");
        let suffix = if suffix == "86" { "86a" } else { suffix };
        format!("https://www.ti.com/lit/ds/symlink/sn74ls{suffix}.pdf")
    }

    pub fn operation(&self) -> &'static str {
        match self.function {
            Function::Gates(Kind::Not, _) if self.number == "7414" => {
                "Each output inverts its input. The simulator models digital levels. The real chip uses separate switching thresholds for rising and falling inputs."
            }
            Function::Gates(kind, _) => match kind {
                Kind::Nand => "Each output goes low only when all inputs on its gate are high.",
                Kind::Nor => "Each output goes high only when all inputs on its gate are low.",
                Kind::Xor => "Each output goes high when its two inputs differ.",
                _ => kind.description(),
            },
            Function::Decoder => {
                "With G high and both active-low enables low, C:B:A selects one output to go low. The remaining outputs stay high. Disabling the chip drives every output high."
            }
            Function::Mux => {
                "S picks all four A inputs when low, or all four B inputs when high. Setting G high forces all four outputs low."
            }
            Function::Register => {
                "A rising clock edge stores all four D inputs. Each channel provides Q and its inverse. Driving the shared clear low resets Q immediately."
            }
            Function::SerialLatch { tri_state: true } => {
                "SRCLK shifts SER into the eight-bit register. RCLK copies it to the storage register. SRCLR low clears the shift register. OE high disconnects QA–QH and QH′ remains driven."
            }
            Function::SerialLatch { tri_state: false } => {
                "SRCLK shifts SER into the eight-bit register. RCLK copies it to QA–QH. SRCLR low clears only the shift register, and RCLR low clears only QA–QH. QH′ provides the serial output for cascading."
            }
            Function::Buffer => {
                "Each active-low enable controls four channels. With the enable low, each output follows its input. With it high, those outputs disconnect from the bus."
            }
            Function::Transceiver { invert: false } => {
                "With OE low, DIR high copies A to B and DIR low copies B to A. OE high disconnects both sides."
            }
            Function::Transceiver { invert: true } => {
                "With G low, DIR high sends inverted A data to B and DIR low sends inverted B data to A. G high disconnects both sides."
            }
            Function::Adder => {
                "Adds the two four-bit inputs and carry-in C0. S1–S4 are the four sum bits. C4 goes high when the sum exceeds 15."
            }
        }
    }

    fn build(&self) -> Arc<Module> {
        let mut builder = ChipBuilder::default();
        match self.function {
            Function::Gates(kind, gates) => builder.gates(kind, gates),
            Function::Decoder => builder.decoder(),
            Function::Mux => builder.multiplexer(),
            Function::Register => builder.register(),
            Function::SerialLatch { tri_state } => builder.serial_latch(tri_state),
            Function::Buffer => builder.buffer(),
            Function::Transceiver { invert } => builder.transceiver(invert),
            Function::Adder => builder.adder(),
        }
        builder.input(self.count, "VCC");
        builder.input(self.count / 2, "GND");
        let mut circuit = builder.circuit;
        let numbers = circuit
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| node.pin_number.map(|number| (index, number)))
            .collect::<Vec<_>>();
        circuit.configure_chip(
            true,
            Package {
                width: 5,
                count: self.count,
                spacing: DEFAULT_PIN_SPACING,
            },
            &numbers,
        );
        let mut module =
            Module::from_circuit(PathBuf::from(format!("{}.dig", self.number)), circuit)
                .expect("built-in chips have valid pin layouts");
        module.built_in = true;
        Arc::new(module)
    }
}

pub const CATALOG: &[Chip] = &[
    Chip::gates("7400", "Quad 2-input NAND", Kind::Nand, QUAD),
    Chip::gates("7402", "Quad 2-input NOR", Kind::Nor, QUAD_NOR),
    Chip::gates("7404", "Hex inverter", Kind::Not, HEX),
    Chip::gates("7408", "Quad 2-input AND", Kind::And, QUAD),
    Chip::gates("7410", "Triple 3-input NAND", Kind::Nand, TRIPLE),
    Chip::gates("7411", "Triple 3-input AND", Kind::And, TRIPLE),
    Chip::gates("7414", "Hex Schmitt inverter (digital)", Kind::Not, HEX),
    Chip::gates("7420", "Dual 4-input NAND", Kind::Nand, DUAL),
    Chip::gates("7421", "Dual 4-input AND", Kind::And, DUAL),
    Chip::gates("7427", "Triple 3-input NOR", Kind::Nor, TRIPLE),
    Chip::gates("7432", "Quad 2-input OR", Kind::Or, QUAD),
    Chip::gates("7486", "Quad 2-input XOR", Kind::Xor, QUAD),
    Chip::new("74138", "3-to-8 decoder", 16, Function::Decoder),
    Chip::new("74157", "Quad 2-to-1 multiplexer", 16, Function::Mux),
    Chip::new(
        "74175",
        "Quad D flip-flop with clear",
        16,
        Function::Register,
    ),
    Chip::new(
        "74HC595",
        "8-bit shift and storage register with tri-state outputs",
        16,
        Function::SerialLatch { tri_state: true },
    ),
    Chip::new("74244", "Octal tri-state buffer", 20, Function::Buffer),
    Chip::new(
        "74245",
        "Octal bus transceiver",
        20,
        Function::Transceiver { invert: false },
    ),
    Chip::new("74283", "4-bit full adder", 16, Function::Adder),
    Chip::new(
        "74640",
        "Octal inverting bus transceiver",
        20,
        Function::Transceiver { invert: true },
    ),
    Chip::new(
        "74594",
        "8-bit shift and storage register with separate clears",
        16,
        Function::SerialLatch { tri_state: false },
    ),
];

pub fn find(reference: &str) -> Option<usize> {
    let number = reference.strip_suffix(".dig")?;
    CATALOG
        .iter()
        .position(|chip| chip.number.eq_ignore_ascii_case(number))
}

pub fn definition(index: usize) -> Arc<Module> {
    static MODULES: LazyLock<Vec<Arc<Module>>> =
        LazyLock::new(|| CATALOG.iter().map(Chip::build).collect());
    Arc::clone(&MODULES[index])
}

#[derive(Default)]
struct ChipBuilder {
    circuit: Circuit,
}

impl ChipBuilder {
    fn place(&mut self, mut part: Node, inputs: &[Point]) -> Vec<Point> {
        part.pos = Point(0, self.circuit.nodes.len() as i32 * 200);
        let pins = part.pins();
        let mut inside = pins.iter().filter(|pin| !pin.output);
        for &point in inputs {
            let pin = inside.next().expect("each chip input has a pin");
            self.circuit
                .wires
                .push(Wire(point, part.transform(pin.offset)));
        }
        assert!(inside.next().is_none(), "each chip input is wired");
        let outputs = pins
            .iter()
            .filter(|pin| pin.output)
            .map(|pin| part.transform(pin.offset))
            .collect();
        self.circuit.nodes.push(part);
        outputs
    }

    fn input(&mut self, pin: u16, name: impl Into<String>) -> Point {
        let mut node = Node::new(Kind::Input, Point::default(), name);
        node.pin_number = Some(pin);
        self.place(node, &[])[0]
    }

    fn inout(&mut self, pin: u16, name: String) -> Point {
        let mut node = Node::new(Kind::Input, Point::default(), name);
        node.pin_number = Some(pin);
        node.bidirectional = Some(true);
        node.high_z = true;
        node.three_state = true;
        self.place(node, &[])[0]
    }

    fn output(&mut self, pin: u16, name: impl Into<String>, from: Point) {
        let mut node = Node::new(Kind::Output, Point::default(), name);
        node.pin_number = Some(pin);
        self.place(node, &[from]);
    }

    fn part(&mut self, kind: Kind, bits: u8, inputs: &[Point]) -> Vec<Point> {
        let mut node = Node::new(kind, Point::default(), "");
        node.bits = bits;
        if kind.fan_in() {
            node.inputs = inputs.len() as u8;
        }
        self.place(node, inputs)
    }

    fn gates(&mut self, kind: Kind, gates: &[Gate]) {
        for (index, &(out, pin_numbers)) in gates.iter().enumerate() {
            let prefix = index + 1;
            let input = pin_numbers
                .iter()
                .zip(['A', 'B', 'C', 'D'])
                .map(|(&pin, name)| self.input(pin, format!("{prefix}{name}")))
                .collect::<Vec<_>>();
            let result = self.part(kind, 1, &input)[0];
            self.output(out, format!("{prefix}Y"), result);
        }
    }

    fn bus(&mut self, join: bool, width: usize, inputs: &[Point]) -> Vec<Point> {
        let mut node = Node::new(Kind::Splitter, Point::default(), "");
        let singles = format!("1*{width}");
        let word = width.to_string();
        let (input, output) = if join {
            (singles, word)
        } else {
            (word, singles)
        };
        node.splitter = Some(Box::new(Splitter::new(input, output, 1)));
        self.place(node, inputs)
    }

    fn invert(&mut self, input: Point) -> Point {
        self.part(Kind::Not, 1, &[input])[0]
    }

    fn decoder(&mut self) {
        let a = self.input(1, "A");
        let b = self.input(2, "B");
        let c = self.input(3, "C");
        let ga = self.input(4, "~GA");
        let gb = self.input(5, "~GB");
        let g = self.input(6, "G");
        let ga = self.invert(ga);
        let gb = self.invert(gb);
        let enable = self.part(Kind::And, 1, &[ga, gb, g])[0];
        let address = self.bus(true, 3, &[a, b, c])[0];
        let mut decoder = Node::new(Kind::Decoder, Point::default(), "");
        decoder.selector_bits = 3;
        let selected = self.place(decoder, &[address]);
        for (index, (pin, decoded)) in [15, 14, 13, 12, 11, 10, 9, 7]
            .into_iter()
            .zip(selected)
            .enumerate()
        {
            let low = self.part(Kind::Nand, 1, &[enable, decoded])[0];
            self.output(pin, format!("~Y{index}"), low);
        }
    }

    fn multiplexer(&mut self) {
        let select = self.input(1, "S");
        let disable = self.input(15, "G");
        let enable = self.invert(disable);
        for (index, (a, b, y)) in [(2, 3, 4), (5, 6, 7), (11, 10, 9), (14, 13, 12)]
            .into_iter()
            .enumerate()
        {
            let i = index + 1;
            let a = self.input(a, format!("A{i}"));
            let b = self.input(b, format!("B{i}"));
            let value = self.part(Kind::Mux, 1, &[select, a, b])[0];
            let gated = self.part(Kind::And, 1, &[value, enable])[0];
            self.output(y, format!("Y{i}"), gated);
        }
    }

    fn register(&mut self) {
        let clk = self.input(9, "CLK");
        let clear = self.input(1, "~CL");
        let ground = self.part(Kind::Ground, 1, &[])[0];
        for (index, (data, q, not_q)) in [(4, 2, 3), (5, 7, 6), (12, 10, 11), (13, 15, 14)]
            .into_iter()
            .enumerate()
        {
            let i = index + 1;
            let data = self.input(data, format!("D{i}"));
            let mut flip_flop = Node::new(Kind::DffAsync, Point::default(), "");
            flip_flop.async_invert = 8;
            let out = self.place(flip_flop, &[ground, data, clk, clear]);
            self.output(q, format!("Q{i}"), out[0]);
            self.output(not_q, format!("~Q{i}"), out[1]);
        }
    }

    fn tri_state(&mut self, data: Point, enable: Point, active_low: bool, invert: bool) -> Point {
        let mut driver = Node::new(Kind::Driver, Point::default(), "");
        if active_low {
            driver.original_id = "DriverInvSel".into();
        }
        driver.invert_output = invert;
        self.place(driver, &[data, enable])[0]
    }

    fn serial_latch(&mut self, tri_state: bool) {
        let mut serial = self.input(14, "SER");
        let shift = self.input(11, "SRCLK");
        let latch = self.input(12, "RCLK");
        let clear = self.input(10, "~SRCLR");
        let control = self.input(13, if tri_state { "~OE" } else { "~RCLR" });
        let ground = self.part(Kind::Ground, 1, &[])[0];
        for (pin, bit) in [15, 1, 2, 3, 4, 5, 6, 7].into_iter().zip('A'..='H') {
            let mut shift_bit = Node::new(Kind::DffAsync, Point::default(), "");
            shift_bit.async_invert = 8;
            serial = self.place(shift_bit, &[ground, serial, shift, clear])[0];
            let driven = if tri_state {
                let value = self.part(Kind::Dff, 1, &[serial, latch])[0];
                self.tri_state(value, control, true, false)
            } else {
                let mut storage = Node::new(Kind::DffAsync, Point::default(), "");
                storage.async_invert = 8;
                self.place(storage, &[ground, serial, latch, control])[0]
            };
            self.output(pin, format!("Q{bit}"), driven);
        }
        self.output(9, "QH′", serial);
    }

    fn buffer(&mut self) {
        for (group, (enable_pin, channels)) in [
            (1, [(2, 18), (4, 16), (6, 14), (8, 12)]),
            (19, [(11, 9), (13, 7), (15, 5), (17, 3)]),
        ]
        .into_iter()
        .enumerate()
        {
            let prefix = group + 1;
            let select = self.input(enable_pin, format!("{prefix}~G"));
            for (index, (a, y)) in channels.into_iter().enumerate() {
                let name = index + 1;
                let a = self.input(a, format!("{prefix}A{name}"));
                let out = self.tri_state(a, select, true, false);
                self.output(y, format!("{prefix}Y{name}"), out);
            }
        }
    }

    fn transceiver(&mut self, invert: bool) {
        let dir = self.input(1, "DIR");
        let disable = self.input(19, if invert { "~G" } else { "~OE" });
        let control = self.bus(true, 2, &[dir, disable])[0];
        let mut decoder = Node::new(Kind::Decoder, Point::default(), "");
        decoder.selector_bits = 2;
        let enables = self.place(decoder, &[control]);

        for channel in 1..=8 {
            let a = self.inout(channel + 1, format!("A{channel}"));
            let b = self.inout(19 - channel, format!("B{channel}"));
            for (source, target, enable) in [(b, a, enables[0]), (a, b, enables[1])] {
                let output = self.tri_state(source, enable, false, invert);
                self.circuit.wires.push(Wire(output, target));
            }
        }
    }

    fn adder(&mut self) {
        let cin = self.input(7, "C0");
        let a = [5, 3, 14, 12]
            .into_iter()
            .enumerate()
            .map(|(i, pin)| self.input(pin, format!("A{}", i + 1)))
            .collect::<Vec<_>>();
        let b = [6, 2, 15, 11]
            .into_iter()
            .enumerate()
            .map(|(i, pin)| self.input(pin, format!("B{}", i + 1)))
            .collect::<Vec<_>>();
        let a = self.bus(true, 4, &a)[0];
        let b = self.bus(true, 4, &b)[0];
        let result = self.part(Kind::Add, 4, &[a, b, cin]);
        let sum = self.bus(false, 4, &[result[0]]);
        for (i, (pin, value)) in [4, 1, 13, 10].into_iter().zip(sum).enumerate() {
            self.output(pin, format!("S{}", i + 1), value);
        }
        self.output(9, "C4", result[1]);
    }
}

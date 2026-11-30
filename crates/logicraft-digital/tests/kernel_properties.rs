use logicraft_circuit::circuit::{Circuit, Kind, Node, Point, Signal};
use logicraft_digital::sim::{Kernel, Simulator};
use logicraft_test_support::driven_component;
use proptest::prelude::*;

const KERNELS: [Kernel; 3] = [Kernel::FullScan, Kernel::Dirty, Kernel::Planned];
const SOURCE_COUNT: usize = 3;

#[derive(Clone, Copy, Debug)]
enum Gate {
    And,
    Or,
    Xor,
    Not,
}

impl Gate {
    fn kind(self) -> Kind {
        match self {
            Self::And => Kind::And,
            Self::Or => Kind::Or,
            Self::Xor => Kind::Xor,
            Self::Not => Kind::Not,
        }
    }

    fn bit(self, a: bool, b: bool) -> bool {
        match self {
            Self::And => a && b,
            Self::Or => a || b,
            Self::Xor => a != b,
            Self::Not => !a,
        }
    }
}

fn word_mask(width: u8) -> u64 {
    u64::MAX >> (u64::BITS - u32::from(width))
}

fn width() -> impl Strategy<Value = u8> {
    prop_oneof![Just(1), Just(64), 2_u8..64]
}

fn feed_forward_circuit(width: u8, gates: &[(Gate, usize, usize)]) -> (Circuit, Vec<Point>) {
    let mut circuit = Circuit::default();
    let tunnel = |point, input| Node::new(Kind::Tunnel, point, format!("net{input}"));
    for index in 0..SOURCE_COUNT {
        let mut source = Node::new(Kind::Input, Point(-200, index as i32 * 100), "");
        source.bits = width;
        circuit.nodes.push(tunnel(source.pos, index));
        circuit.nodes.push(source);
    }
    let outputs = gates
        .iter()
        .enumerate()
        .map(|(index, &(gate, a, b))| {
            let mut node = Node::new(gate.kind(), Point(index as i32 * 120, 0), "");
            node.bits = width;
            let pins: Vec<_> = node.positioned_pins().map(|(_, point)| point).collect();
            for (&point, input) in pins[..pins.len() - 1].iter().zip([a, b]) {
                circuit.nodes.push(tunnel(point, input));
            }
            let output = *pins.last().unwrap();
            circuit.nodes.push(tunnel(output, index + SOURCE_COUNT));
            circuit.nodes.push(node);
            output
        })
        .collect();
    (circuit, outputs)
}

fn signed(word: u64, width: u8) -> i128 {
    let value = i128::from(word);
    let modulus = 1_i128 << width;
    if value < modulus / 2 {
        value
    } else {
        value - modulus
    }
}

proptest! {
    #[test]
    fn feed_forward_kernels_match_composed_scalar_truth_tables(
        width in width(),
        graph in prop::collection::vec(
            (prop::sample::select(vec![Gate::And, Gate::Or, Gate::Xor, Gate::Not]), any::<u8>(), any::<u8>()),
            2..14,
        ),
        updates in prop::collection::vec(any::<[u64; SOURCE_COUNT]>(), 2..8),
    ) {
        let gates: Vec<_> = graph.into_iter().enumerate().map(|(i, (gate, a, b))| {
            let available = i + SOURCE_COUNT;
            (gate, usize::from(a) % available, usize::from(b) % available)
        }).collect();
        let (circuit, outputs) = feed_forward_circuit(width, &gates);
        let mut simulators = KERNELS.map(|kernel| Simulator::with_kernel(&circuit, kernel));
        for words in updates {
            let mut expected = vec![0; gates.len()];
            for lane in 0..width {
                let mut values: Vec<_> = words.iter().map(|word| word & (1 << lane) != 0).collect();
                for (index, &(gate, a, b)) in gates.iter().enumerate() {
                    let output = gate.bit(values[a], values[b]);
                    values.push(output);
                    expected[index] |= u64::from(output) << lane;
                }
            }
            for (sim, kernel) in simulators.iter_mut().zip(KERNELS) {
                for (index, word) in words.into_iter().enumerate() {
                    sim.set_source(2 * index + 1, Signal::Bits(word & word_mask(width), width));
                }
                sim.settle();
                prop_assert!(!sim.oscillating, "{:?} reported feedback in an acyclic graph", kernel);
                for (gate, (&pin, &expected)) in outputs.iter().zip(&expected).enumerate() {
                    prop_assert_eq!(sim.at(pin), Signal::Bits(expected, width), "{:?}, gate {}", kernel, gate);
                }
            }
        }
    }

    #[test]
    fn add_and_subtract_preserve_the_word_and_carry_or_borrow(
        width in width(),
        a in prop_oneof![Just(0), Just(u64::MAX), any::<u64>()],
        b in prop_oneof![Just(0), Just(u64::MAX), any::<u64>()],
        carry in any::<bool>(),
    ) {
        let a = a & word_mask(width);
        let b = b & word_mask(width);
        let carry = u64::from(carry);
        let modulus = 1_i128 << width;
        let a_exact = i128::from(a);
        let rhs = i128::from(b) + i128::from(carry);
        for (kind, exact) in [(Kind::Add, a_exact + rhs), (Kind::Subtract, a_exact - rhs)] {
            let mut node = Node::new(kind, Point(0, 0), "");
            node.bits = width;
            let outputs: Vec<_> = node.positioned_pins()
                .filter_map(|(pin, point)| pin.output.then_some(point))
                .collect();
            let circuit = driven_component(node, &[a, b, carry]);
            let expected_word = Signal::Bits(exact.rem_euclid(modulus) as u64, width);
            let expected_flag = Signal::Bits(u64::from(!(0..modulus).contains(&exact)), 1);
            for kernel in KERNELS {
                let sim = Simulator::with_kernel(&circuit, kernel);
                prop_assert_eq!(sim.at(outputs[0]), expected_word, "{:?}, {:?}", kernel, kind);
                prop_assert_eq!(sim.at(outputs[1]), expected_flag, "{:?}, {:?}", kernel, kind);
            }
        }
    }

    #[test]
    fn signed_division_obeys_the_remainder_law_at_the_bus_width(
        width in width(),
        dividend in prop_oneof![Just(0), Just(u64::MAX), any::<u64>()],
        divisor in prop_oneof![Just(0), Just(1), Just(u64::MAX), any::<u64>()],
        use_minimum in any::<bool>(),
    ) {
        let mask = word_mask(width);
        let dividend = if use_minimum { 1 << (width - 1) } else { dividend & mask };
        let divisor = divisor & mask;
        let a = signed(dividend, width);
        let b = if divisor == 0 { 1 } else { signed(divisor, width) };
        for euclidean in [false, true] {
            let mut node = Node::new(Kind::DigitalDivide, Point(0, 0), "");
            node.bits = width;
            node.signed = true;
            node.remainder_positive = euclidean;
            let outputs: Vec<_> = node.positioned_pins().filter_map(|(pin, point)| pin.output.then_some(point)).collect();
            let circuit = driven_component(node, &[dividend, divisor]);
            for kernel in KERNELS {
                let sim = Simulator::with_kernel(&circuit, kernel);
                let (Signal::Bits(q, qw), Signal::Bits(r, rw)) = (sim.at(outputs[0]), sim.at(outputs[1])) else {
                    return Err(TestCaseError::fail(format!("{kernel:?}: integer division did not produce two known words")));
                };
                prop_assert_eq!((qw, rw), (width, width));
                let q = signed(q, width);
                let r = signed(r, width);
                let modulus = 1_i128 << width;
                // The quotient is uniquely determined by the remainder law.
                // Only its encoding wraps when MIN is divided by -1.
                prop_assert_eq!((a - r) % b, 0);
                let quotient_word = ((a - r) / b).rem_euclid(modulus) as u64;
                prop_assert_eq!(q, signed(quotient_word, width));
                if euclidean {
                    prop_assert!((0..b.abs()).contains(&r), "{:?}: Euclidean remainder {}", kernel, r);
                } else {
                    prop_assert!(r.abs() < b.abs() && (r == 0 || r.signum() == a.signum()));
                }
            }
        }
    }

    #[test]
    fn multiply_preserves_both_halves_of_the_exact_product(
        width in prop_oneof![Just(1), Just(32), 2_u8..32],
        a in any::<u32>(),
        b in prop_oneof![Just(u32::MAX), any::<u32>()],
    ) {
        let a = u64::from(a) & word_mask(width);
        let b = u64::from(b) & word_mask(width);
        for interpret_as_signed in [false, true] {
            let mut node = Node::new(Kind::Multiply, Point(0, 0), "");
            node.bits = width;
            node.signed = interpret_as_signed;
            let output = node.positioned_pins().find(|(pin, _)| pin.output).unwrap().1;
            let circuit = driven_component(node, &[a, b]);
            let product = if interpret_as_signed {
                signed(a, width) * signed(b, width)
            } else {
                i128::from(a) * i128::from(b)
            };
            let output_width = 2 * width;
            let expected = product.rem_euclid(1_i128 << output_width) as u64;
            for kernel in KERNELS {
                let sim = Simulator::with_kernel(&circuit, kernel);
                prop_assert_eq!(sim.at(output), Signal::Bits(expected, output_width), "{:?}", kernel);
            }
        }
    }
}

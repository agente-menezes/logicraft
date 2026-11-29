use logic_workbench::circuit::Circuit;
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::import::digital_fsm::{compile, load};
use std::path::Path;

#[cfg(test)]
mod tests {
    use super::*;
    use logic_workbench::{
        circuit::Signal,
        sim::{Kernel, Simulator},
    };

    #[test]
    fn state_machine_uses_initial_state_clock_and_mealy_outputs_after_saving() {
        let document = r#"
<fsm>
    <states>
        <state><number>0</number><values>light=01</values></state>
        <state><number>1</number><isInitial>true</isInitial><values>light=10</values></state>
    </states>
    <transitions>
        <transition><fromState reference="../../../states/state[2]"/><toState reference="../../../states/state[2]"/></transition>
        <transition><fromState reference="../../../states/state[2]"/><toState reference="../../../states/state"/>
           <condition>advance = 1</condition><values>light=11, pulse=1</values>
        </transition>
    </transitions>
</fsm>"#;
        let circuit = compile(document).unwrap();
        let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
        let index = |label| {
            circuit
                .nodes
                .iter()
                .position(|node| node.label == label)
                .unwrap()
        };
        let light = index("light");
        let pulse = index("pulse");
        let input = index("advance");
        let clock = index("Clock");
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let mut sim = Simulator::with_kernel(&circuit, kernel);
            let read = |sim: &Simulator, index| sim.read_node(index, &circuit.nodes[index]);
            assert_eq!(read(&sim, light), Signal::Bits(2, 2));
            assert_eq!(read(&sim, pulse), Signal::Bits(0, 1));
            sim.set_source(input, Signal::Bits(1, 1));
            sim.settle();
            assert_eq!(read(&sim, light), Signal::Bits(3, 2));
            assert_eq!(read(&sim, pulse), Signal::Bits(1, 1));
            sim.set_source(clock, Signal::Bits(1, 1));
            sim.settle();
            assert_eq!(read(&sim, light), Signal::Bits(1, 2));
            assert_eq!(read(&sim, pulse), Signal::Bits(0, 1));
        }
    }
    #[test]
    fn installed_decimal_counter_holds_advances_wraps_and_clears() {
        let Some(examples) = std::env::var_os("DIGITAL_EXAMPLES") else {
            return;
        };
        let circuit = load(&Path::new(&examples).join("fsm/counter10.fsm")).unwrap();
        let index = |label| {
            circuit
                .nodes
                .iter()
                .position(|node| node.label == label)
                .unwrap()
        };
        let (enable, clear, clock, count, overflow) = (
            index("en"),
            index("clr"),
            index("Clock"),
            index("D"),
            index("ov"),
        );
        let mut sim = Simulator::with_kernel(&circuit, Kernel::Dirty);
        let pulse = |sim: &mut Simulator| {
            for edge in [1, 0] {
                sim.set_source(clock, Signal::Bits(edge, 1));
                sim.settle();
            }
        };
        let count_at = |sim: &Simulator| sim.read_node(count, &circuit.nodes[count]);
        pulse(&mut sim);
        assert_eq!(count_at(&sim), Signal::Bits(0, 4));
        sim.set_source(enable, Signal::Bits(1, 1));
        sim.settle();
        for expected in 1..=9 {
            pulse(&mut sim);
            assert_eq!(count_at(&sim), Signal::Bits(expected, 4));
        }
        assert_eq!(
            sim.read_node(overflow, &circuit.nodes[overflow]),
            Signal::Bits(1, 1)
        );
        pulse(&mut sim);
        assert_eq!(count_at(&sim), Signal::Bits(0, 4));
        pulse(&mut sim);
        assert_eq!(count_at(&sim), Signal::Bits(1, 4));
        sim.set_source(clear, Signal::Bits(1, 1));
        sim.settle();
        pulse(&mut sim);
        assert_eq!(count_at(&sim), Signal::Bits(0, 4));
    }
}

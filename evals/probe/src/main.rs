//! Prints facts about a saved circuit as JSON. An evaluation grades an
//! agent's result with these facts, which come from the simulation crates
//! and not from the editor or its MCP tools.
use logicraft_analog::analog::Solver;
use logicraft_circuit::Signal;
use logicraft_circuit::circuit::{Circuit, Kind};
use logicraft_digital::sim::{Simulator, TruthTable};
use logicraft_formats::format::kind_id;
use serde_json::{Value, json};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: logicraft-probe summary FILE
       logicraft-probe truth FILE
       logicraft-probe clocked FILE CLOCK_LABEL EDGES WATCH_LABEL...
       logicraft-probe analog FILE STEPS
       logicraft-probe window FILE LABEL|X,Y START_SECONDS END_SECONDS";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let facts = match words.as_slice() {
        ["summary", file] => load(file).map(|circuit| summary(&circuit)),
        ["truth", file] => load(file).and_then(|circuit| truth(&circuit)),
        ["clocked", file, clock, edges, watch @ ..] if !watch.is_empty() => {
            load(file).and_then(|circuit| clocked(&circuit, clock, edges, watch))
        }
        ["analog", file, steps] => load(file).and_then(|circuit| analog(&circuit, steps)),
        ["window", file, target, start, end] => {
            load(file).and_then(|circuit| window(&circuit, target, start, end))
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match facts {
        Ok(facts) => {
            println!("{facts}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!("{}", json!({"error": error}));
            ExitCode::FAILURE
        }
    }
}

fn load(file: &str) -> Result<Circuit, String> {
    logicraft_formats::import::load(Path::new(file))
}

fn signal(signal: Signal) -> Value {
    match signal {
        Signal::Bits(value, _) => json!(value),
        other => json!(other.display()),
    }
}

/// The component a label names. A tunnel shares its label with the net it
/// joins, so an input, output or clock of that name is preferred over one.
fn labelled(circuit: &Circuit, label: &str) -> Result<usize, String> {
    let named: Vec<usize> = circuit
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.label.trim().eq_ignore_ascii_case(label))
        .map(|(index, _)| index)
        .collect();
    let ports: Vec<usize> = named
        .iter()
        .copied()
        .filter(|&index| circuit.nodes[index].kind != Kind::Tunnel)
        .collect();
    match (ports.as_slice(), named.as_slice()) {
        ([index], _) | ([], [index]) => Ok(*index),
        ([], []) => Err(format!("no component is labelled `{label}`")),
        _ => Err(format!("several components are labelled `{label}`")),
    }
}

fn summary(circuit: &Circuit) -> Value {
    let mut kinds = std::collections::BTreeMap::<&str, usize>::new();
    for node in &circuit.nodes {
        *kinds.entry(kind_id(node.kind)).or_default() += 1;
    }
    let mut facts = json!({
        "domain": if circuit.analog.is_some() { "analog" } else { "digital" },
        "components": circuit.nodes.len(),
        "wires": circuit.wires.len(),
        "kinds": kinds,
        "labels": circuit
            .nodes
            .iter()
            .filter(|node| !node.label.trim().is_empty())
            .map(|node| node.label.trim())
            .collect::<Vec<_>>(),
        "unsupported": circuit.unsupported(),
    });
    if circuit.analog.is_none() {
        let mut simulator = Simulator::new(circuit);
        simulator.settle();
        let view = simulator.signal_view();
        facts["conflicts"] = json!(view.conflicts());
        facts["oscillating"] = json!(view.oscillating);
    }
    facts
}

fn truth(circuit: &Circuit) -> Result<Value, String> {
    if circuit.analog.is_some() {
        return Err("a truth table needs a digital circuit".into());
    }
    let table = TruthTable::analyze(circuit)?;
    let cells = |signals: &[Signal]| signals.iter().copied().map(signal).collect::<Vec<_>>();
    Ok(json!({
        "inputs": table.inputs,
        "outputs": table.outputs,
        "rows": table
            .rows
            .iter()
            .map(|(inputs, outputs)| json!([cells(inputs), cells(outputs)]))
            .collect::<Vec<_>>(),
    }))
}

/// The watched values after each rising edge of one clock.
fn clocked(circuit: &Circuit, clock: &str, edges: &str, watch: &[&str]) -> Result<Value, String> {
    if circuit.analog.is_some() {
        return Err("clock edges need a digital circuit".into());
    }
    let edges: usize = edges
        .parse()
        .ok()
        .filter(|edges| (1..=10_000).contains(edges))
        .ok_or("EDGES is 1 to 10000")?;
    let clock = labelled(circuit, clock)?;
    if circuit.nodes[clock].kind != Kind::Clock && circuit.nodes[clock].kind != Kind::Input {
        return Err("the clock label names neither a clock nor an input".into());
    }
    let watched = watch
        .iter()
        .map(|label| labelled(circuit, label))
        .collect::<Result<Vec<_>, _>>()?;
    let mut simulator = Simulator::new(circuit);
    let read = |simulator: &Simulator| -> Vec<Value> {
        let view = simulator.signal_view();
        watched
            .iter()
            .map(|&index| signal(view.read_node(index, &circuit.nodes[index])))
            .collect()
    };
    simulator.set_source(clock, Signal::Bits(0, 1));
    simulator.settle();
    let initial = read(&simulator);
    let mut after = Vec::with_capacity(edges);
    for _ in 0..edges {
        simulator.set_source(clock, Signal::Bits(1, 1));
        simulator.settle();
        after.push(read(&simulator));
        simulator.set_source(clock, Signal::Bits(0, 1));
        simulator.settle();
    }
    Ok(json!({"watch": watch, "initial": initial, "after_rising_edges": after}))
}

/// Part readings and labelled pin voltages after `steps` solver steps.
fn analog(circuit: &Circuit, steps: &str) -> Result<Value, String> {
    let settings = circuit.analog.ok_or("this is a digital circuit")?;
    let steps: usize = steps
        .parse()
        .ok()
        .filter(|steps| (1..=10_000_000).contains(steps))
        .ok_or("STEPS is 1 to 10000000")?;
    let mut solver = Solver::new(circuit, settings);
    for _ in 0..steps {
        solver.advance();
    }
    let sample = solver.sample();
    let parts: Vec<Value> = circuit
        .nodes
        .iter()
        .enumerate()
        .filter(|(index, node)| {
            !node.label.trim().is_empty() || sample.part_reading(*index, node).is_some()
        })
        .map(|(index, node)| {
            let mut part = json!({
                "label": node.label.trim(),
                "kind": kind_id(node.kind),
                "pins": node
                    .positioned_pins()
                    .map(|(pin, at)| json!({"name": node.pin_name(&pin), "voltage": sample.voltage(at)}))
                    .collect::<Vec<_>>(),
            });
            if let Some((unit, value)) = sample.part_reading(index, node) {
                part["reading"] = json!({"unit": unit, "value": value});
            }
            part
        })
        .collect();
    Ok(json!({
        "time_s": sample.time,
        "error": sample.error,
        "floating_nodes": sample.floating,
        "parts": parts,
    }))
}

/// Statistics of one voltage between two simulated times. The target is a
/// part label, read at its first pin, or a point `X,Y`.
fn window(circuit: &Circuit, target: &str, start: &str, end: &str) -> Result<Value, String> {
    const MAX_STEPS: f64 = 20_000_000.0;
    let settings = circuit.analog.ok_or("this is a digital circuit")?;
    let seconds = |text: &str| {
        text.parse::<f64>()
            .ok()
            .filter(|time| time.is_finite() && *time >= 0.0)
    };
    let (start, end) = seconds(start)
        .zip(seconds(end))
        .filter(|(start, end)| start < end && end / settings.step() <= MAX_STEPS)
        .ok_or("START_SECONDS and END_SECONDS are times with START before END")?;
    let at = match target.split_once(',') {
        Some((x, y)) => logicraft_circuit::Point(
            x.trim().parse().map_err(|_| "X is an integer")?,
            y.trim().parse().map_err(|_| "Y is an integer")?,
        ),
        None => {
            let node = &circuit.nodes[labelled(circuit, target)?];
            node.positioned_pins()
                .next()
                .map(|(_, at)| at)
                .ok_or("the labelled part has no pin")?
        }
    };
    let mut solver = Solver::new(circuit, settings);
    let (mut count, mut sum) = (0usize, 0.0);
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    loop {
        solver.advance();
        let sample = solver.sample();
        if let Some(error) = sample.error {
            return Err(error.into());
        }
        if sample.time >= start {
            let voltage = sample.voltage(at).ok_or("the target has no voltage")?;
            count += 1;
            sum += voltage;
            min = min.min(voltage);
            max = max.max(voltage);
        }
        if sample.time >= end {
            break;
        }
    }
    Ok(json!({
        "samples": count,
        "min": min,
        "max": max,
        "mean": sum / count as f64,
        "peak_to_peak": max - min,
    }))
}

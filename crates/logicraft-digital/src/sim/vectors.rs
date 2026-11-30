//! Runs imported Digital test-case vectors (`testData`) on a digital kernel.
//!
//! A test case is the table Digital stores on a `Test` component: a header
//! naming the circuit pins, then one whitespace-separated row of values per
//! step. Each row drives the input pins, settles the circuit, and checks the
//! output pins, so sequential circuits are covered by the rows that toggle
//! their clock. A run reports the first step that disagrees.

use super::{Kernel, Simulator};
use crate::circuit::{Circuit, Kind, Signal, mask, number};
use std::collections::HashSet;

/// One parsed test-data table: a header naming the pins, then one row of
/// values per step, in Digital's table syntax.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorTable {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<u64>>,
}

/// Parses Digital's test-data table syntax: a header line naming the pins,
/// then one whitespace-separated row of values per step. Blank lines are
/// ignored. Values use the circuit number syntax (decimal, `0x`, `0b`, `0o`,
/// negative decimals as two's-complement bits).
pub fn parse_table(text: &str) -> Result<VectorTable, String> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let Some(header) = lines.next() else {
        return Err("the test data is empty".to_string());
    };
    let columns: Vec<String> = header.split_whitespace().map(str::to_string).collect();
    if columns.is_empty() {
        return Err("the test data is empty".to_string());
    }
    let mut seen = HashSet::with_capacity(columns.len());
    for column in &columns {
        if !seen.insert(column) {
            return Err(format!("column '{column}' appears twice"));
        }
    }
    let mut rows = Vec::new();
    for (index, line) in lines.enumerate() {
        let step = index + 1;
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() != columns.len() {
            return Err(format!(
                "step {step}: expected {} values, found {}",
                columns.len(),
                fields.len()
            ));
        }
        let mut row = Vec::with_capacity(fields.len());
        for (name, field) in columns.iter().zip(fields) {
            let Some(value) = number(field) else {
                return Err(format!(
                    "step {step}: '{field}' is not a number for pin '{name}'"
                ));
            };
            row.push(value);
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err("the test data has no rows".to_string());
    }
    Ok(VectorTable { columns, rows })
}

/// The first step where a run disagrees with its vectors. Steps count from 1,
/// the first data row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorFailure {
    pub step: usize,
    pub pin: String,
    pub expected: Signal,
    pub actual: Signal,
}

/// The outcome of one test case on one kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VectorOutcome {
    Passed { steps: usize },
    Failed(VectorFailure),
}

/// One test case's result on one kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseResult {
    pub label: String,
    pub outcome: VectorOutcome,
}

/// A resolved table column: a pin to drive, or a pin to check after settling.
enum Column {
    Drive {
        name: String,
        index: usize,
        bits: u8,
    },
    Check {
        name: String,
        index: usize,
        bits: u8,
    },
}

impl Column {
    fn name(&self) -> &str {
        match self {
            Column::Drive { name, .. } | Column::Check { name, .. } => name,
        }
    }

    fn bits(&self) -> u8 {
        match self {
            Column::Drive { bits, .. } | Column::Check { bits, .. } => *bits,
        }
    }
}

fn resolve_columns(circuit: &Circuit, columns: &[String]) -> Result<Vec<Column>, String> {
    columns
        .iter()
        .map(|name| {
            let drive = circuit
                .nodes
                .iter()
                .position(|node| node.label == *name && node.kind.live_source());
            let check = circuit
                .nodes
                .iter()
                .position(|node| node.label == *name && node.kind.sink());
            match (drive, check) {
                (Some(_), Some(_)) => Err(format!("pin '{name}' is both an input and an output")),
                (Some(index), None) => Ok(Column::Drive {
                    name: name.clone(),
                    index,
                    bits: circuit.nodes[index].bits,
                }),
                (None, Some(index)) => Ok(Column::Check {
                    name: name.clone(),
                    index,
                    bits: circuit.nodes[index].bits,
                }),
                (None, None) => Err(format!("pin '{name}' is not an input or output")),
            }
        })
        .collect()
}

fn run_case(
    circuit: &Circuit,
    kernel: Kernel,
    table: &VectorTable,
) -> Result<VectorOutcome, String> {
    let columns = resolve_columns(circuit, &table.columns)?;
    for (index, row) in table.rows.iter().enumerate() {
        let step = index + 1;
        for (column, &value) in columns.iter().zip(row) {
            if value & !mask(column.bits()) != 0 {
                return Err(format!(
                    "step {step}: {value} does not fit the {} bit(s) of pin '{}'",
                    column.bits(),
                    column.name()
                ));
            }
        }
    }
    let mut sim = Simulator::with_kernel(circuit, kernel);
    if sim.hierarchy_truncated {
        return Err("this circuit has too many nested parts to run".to_string());
    }
    for (index, row) in table.rows.iter().enumerate() {
        let step = index + 1;
        for (column, &value) in columns.iter().zip(row) {
            if let Column::Drive { index, bits, .. } = column {
                sim.set_source(*index, Signal::Bits(value, *bits));
            }
        }
        sim.settle();
        for (column, &value) in columns.iter().zip(row) {
            if let Column::Check { name, index, bits } = column {
                let expected = Signal::Bits(value, *bits);
                let actual = sim.read_node(*index, &circuit.nodes[*index]);
                if actual != expected {
                    return Ok(VectorOutcome::Failed(VectorFailure {
                        step,
                        pin: name.clone(),
                        expected,
                        actual,
                    }));
                }
            }
        }
    }
    Ok(VectorOutcome::Passed {
        steps: table.rows.len(),
    })
}

/// Runs every test case in `circuit` on `kernel`, in document order. The
/// requested kernel names the run; where no combinational plan builds, the
/// Planned kernel falls back to dirty scheduling, as the desktop does.
pub fn run_test_cases(circuit: &Circuit, kernel: Kernel) -> Result<Vec<CaseResult>, String> {
    if circuit.analog.is_some() {
        return Err("test vectors need a digital circuit".to_string());
    }
    if circuit.unsupported() > 0 {
        return Err("the circuit has unsupported parts".to_string());
    }
    let cases: Vec<(&str, &str)> = circuit
        .nodes
        .iter()
        .filter(|node| node.kind == Kind::Test)
        .filter_map(|node| {
            node.test_data
                .as_deref()
                .map(|data| (node.label.as_str(), data))
        })
        .collect();
    if cases.is_empty() {
        return Err("the circuit has no test vectors".to_string());
    }
    let mut results = Vec::with_capacity(cases.len());
    for (index, (name, data)) in cases.iter().enumerate() {
        let label = if name.is_empty() {
            format!("test case {}", index + 1)
        } else {
            name.to_string()
        };
        let table = parse_table(data).map_err(|error| format!("{label}: {error}"))?;
        let outcome =
            run_case(circuit, kernel, &table).map_err(|error| format!("{label}: {error}"))?;
        results.push(CaseResult { label, outcome });
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Node, Point, Wire};

    fn bit(value: u64) -> Signal {
        Signal::Bits(value, 1)
    }

    /// A D flip-flop with data and clock inputs and a Q output, plus a test
    /// case driving it. The table is the same sequential shape as the
    /// `dff-pass` fixture: rows toggle the clock and check Q after each row.
    fn dff_circuit(table: &str) -> Circuit {
        let data = Node::new(Kind::Input, Point(-60, 0), "D");
        let clock = Node::new(Kind::Clock, Point(-60, 20), "C");
        let ff = Node::new(Kind::Dff, Point(0, 0), "FF");
        let out = Node::new(Kind::Output, Point(120, 0), "Q");
        let mut test = Node::new(Kind::Test, Point(-60, 60), "D flip-flop");
        test.test_data = Some(table.into());
        Circuit {
            nodes: vec![data, clock, ff, out, test],
            wires: vec![
                Wire(Point(-60, 0), Point(0, 0)),
                Wire(Point(-60, 20), Point(0, 20)),
                Wire(Point(60, 0), Point(120, 0)),
            ],
            ..Circuit::default()
        }
    }

    const PASS_TABLE: &str =
        "D C Q\n0 0 0\n1 0 0\n1 1 1\n0 1 1\n0 0 1\n1 0 1\n1 1 1\n0 1 1\n0 0 1\n0 1 0";

    fn kernels() -> [Kernel; 3] {
        [Kernel::FullScan, Kernel::Dirty, Kernel::Planned]
    }

    #[test]
    fn parse_table_reads_the_header_and_rows() {
        let table = parse_table("A B Y\n0 0 0\n1 0 1\n").unwrap();
        assert_eq!(table.columns, ["A", "B", "Y"]);
        assert_eq!(table.rows, [[0, 0, 0], [1, 0, 1]]);
    }

    #[test]
    fn parse_table_accepts_hex_and_binary_values() {
        let table = parse_table("A Y\n0x2 0b10\n").unwrap();
        assert_eq!(table.rows, [[2, 2]]);
    }

    #[test]
    fn parse_table_rejects_a_row_with_the_wrong_field_count() {
        let error = parse_table("A B Y\n0 0\n").unwrap_err();
        assert_eq!(error, "step 1: expected 3 values, found 2");
    }

    #[test]
    fn parse_table_rejects_an_unparsable_value_with_its_step_and_pin() {
        let error = parse_table("A Y\n0 x\n").unwrap_err();
        assert_eq!(error, "step 1: 'x' is not a number for pin 'Y'");
    }

    #[test]
    fn parse_table_rejects_a_duplicate_column() {
        let error = parse_table("A A\n0 0\n").unwrap_err();
        assert_eq!(error, "column 'A' appears twice");
    }

    #[test]
    fn parse_table_rejects_an_empty_table_and_a_header_without_rows() {
        assert_eq!(parse_table("").unwrap_err(), "the test data is empty");
        assert_eq!(
            parse_table("A Y\n").unwrap_err(),
            "the test data has no rows"
        );
    }

    #[test]
    fn sequential_vectors_pass_on_every_kernel() {
        let circuit = dff_circuit(PASS_TABLE);
        for kernel in kernels() {
            assert_eq!(
                run_test_cases(&circuit, kernel).unwrap(),
                [CaseResult {
                    label: "D flip-flop".to_string(),
                    outcome: VectorOutcome::Passed { steps: 10 },
                }],
                "kernel {}",
                kernel.name()
            );
        }
    }

    #[test]
    fn a_wrong_expected_value_reports_the_first_failing_step_pin_and_values() {
        let table = PASS_TABLE.replace("1 1 1\n0 1 1", "1 1 0\n0 1 1");
        let circuit = dff_circuit(&table);
        for kernel in kernels() {
            assert_eq!(
                run_test_cases(&circuit, kernel).unwrap(),
                [CaseResult {
                    label: "D flip-flop".to_string(),
                    outcome: VectorOutcome::Failed(VectorFailure {
                        step: 3,
                        pin: "Q".to_string(),
                        expected: bit(0),
                        actual: bit(1),
                    }),
                }],
                "kernel {}",
                kernel.name()
            );
        }
    }

    #[test]
    fn a_multibit_bus_runs_and_reports_hex_values() {
        let mut input = Node::new(Kind::Input, Point(-60, 0), "A");
        input.bits = 2;
        let mut out = Node::new(Kind::Output, Point(60, 0), "Y");
        out.bits = 2;
        let mut test = Node::new(Kind::Test, Point(-60, 60), "Bus");
        test.test_data = Some("A Y\n0 0\n1 1\n2 3\n".into());
        let circuit = Circuit {
            nodes: vec![input, out, test],
            wires: vec![Wire(Point(-60, 0), Point(60, 0))],
            ..Circuit::default()
        };
        assert_eq!(
            run_test_cases(&circuit, Kernel::FullScan).unwrap(),
            [CaseResult {
                label: "Bus".to_string(),
                outcome: VectorOutcome::Failed(VectorFailure {
                    step: 3,
                    pin: "Y".to_string(),
                    expected: Signal::Bits(3, 2),
                    actual: Signal::Bits(2, 2),
                }),
            }]
        );
    }

    #[test]
    fn an_unknown_pin_is_an_error() {
        let circuit = dff_circuit("D C Z\n0 0 0\n");
        let error = run_test_cases(&circuit, Kernel::FullScan).unwrap_err();
        assert_eq!(error, "D flip-flop: pin 'Z' is not an input or output");
    }

    #[test]
    fn a_value_that_does_not_fit_its_pin_is_an_error() {
        let circuit = dff_circuit("D C Q\n2 0 0\n");
        let error = run_test_cases(&circuit, Kernel::FullScan).unwrap_err();
        assert_eq!(
            error,
            "D flip-flop: step 1: 2 does not fit the 1 bit(s) of pin 'D'"
        );
    }

    #[test]
    fn a_circuit_without_test_vectors_is_an_error() {
        let circuit = dff_circuit(PASS_TABLE);
        let mut bare = circuit.clone();
        bare.nodes.retain(|node| node.kind != Kind::Test);
        assert_eq!(
            run_test_cases(&bare, Kernel::FullScan).unwrap_err(),
            "the circuit has no test vectors"
        );
    }

    #[test]
    fn a_pin_that_is_both_input_and_output_is_an_error() {
        let mut input = Node::new(Kind::Input, Point(-60, 0), "P");
        input.bits = 1;
        let out = Node::new(Kind::Output, Point(60, 0), "P");
        let mut test = Node::new(Kind::Test, Point(-60, 60), "Clash");
        test.test_data = Some("P\n0\n".into());
        let circuit = Circuit {
            nodes: vec![input, out, test],
            wires: vec![Wire(Point(-60, 0), Point(60, 0))],
            ..Circuit::default()
        };
        let error = run_test_cases(&circuit, Kernel::FullScan).unwrap_err();
        assert_eq!(error, "Clash: pin 'P' is both an input and an output");
    }
}

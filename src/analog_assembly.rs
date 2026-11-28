//! Assemble the base circuit equations and find anchors for floating islands.
use super::{Branch, Integration, Matrix, Part, Settings, Stamp, exact, op_amp};
use crate::circuit::connections::NetGroups;

const MAX_UNKNOWNS: usize = 512;
pub(super) const FLOATING_CONDUCTANCE: f64 = 1.0 / 1e8;

pub(super) struct Assembly {
    pub(super) matrix: Matrix,
    pub(super) exact_branches: Option<Vec<usize>>,
    pub(super) nonlinear: bool,
    pub(super) floating: usize,
    pub(super) flow_shunts: Vec<(usize, usize)>,
}

impl Assembly {
    pub(super) fn new(
        branches: &[Option<Branch>],
        size: usize,
        physical_count: usize,
        flow_vertices: &[usize],
        settings: Settings,
    ) -> Result<Self, &'static str> {
        if size > MAX_UNKNOWNS {
            return Err("Analog matrix exceeds 512 unknowns.");
        }
        let mut nonlinear = false;
        let mut floating = 0;
        let mut flow_shunts = Vec::new();
        let mut connected = NetGroups::new(size + 1);
        let mut matrix = Matrix::zero(size);
        let exact_branches = (settings.integration == Integration::ExactRcRl)
            .then(|| exact::storage_branches(branches))
            .flatten();
        for (index, branch) in branches.iter().enumerate() {
            let Some(branch) = branch else { continue };
            let clamp = exact_branches
                .as_ref()
                .is_some_and(|indices| indices.binary_search(&index).is_ok());
            let mut stamp = Stamping {
                matrix: &mut matrix,
                connected: Some(&mut connected),
            };
            stamp_branch(branch, &mut stamp, settings, clamp);
            nonlinear |= branch.nonlinear();
        }
        let internal_pins = branches
            .iter()
            .flatten()
            .filter_map(|branch| branch.internal.and_then(|(pins, _)| pins[0]));
        for i in (0..physical_count).chain(internal_pins) {
            if connected.root(i + 1) == i + 1 {
                matrix.conductance([Some(i), None], FLOATING_CONDUCTANCE);
                if let Some(&point) = flow_vertices.get(i) {
                    flow_shunts.push((point, i));
                }
                floating += 1;
            }
        }
        Ok(Self {
            matrix,
            exact_branches,
            nonlinear,
            floating,
            flow_shunts,
        })
    }
}

pub(super) struct Stamping<'a> {
    matrix: &'a mut Matrix,
    connected: Option<&'a mut NetGroups>,
}

impl<'a> Stamping<'a> {
    pub(super) fn matrix_only(matrix: &'a mut Matrix) -> Self {
        Self {
            matrix,
            connected: None,
        }
    }

    // Some paths conduct only after a device changes region. Record their
    // connectivity even when their conductance is absent from the base matrix.
    pub(super) fn join(&mut self, [a, b]: [Option<usize>; 2]) {
        if let Some(groups) = &mut self.connected {
            let node_index = |pin: Option<usize>| pin.map_or(0, |i| i + 1);
            groups.join_lowest(node_index(a), node_index(b));
        }
    }
}

impl Stamp for Stamping<'_> {
    fn add(&mut self, row: Option<usize>, column: Option<usize>, value: f64) {
        self.matrix.add(row, column, value);
    }

    fn conductance(&mut self, pins: [Option<usize>; 2], g: f64) {
        self.matrix.conductance(pins, g);
        self.join(pins);
    }

    fn voltage_source(&mut self, pins: [Option<usize>; 2], source: usize) {
        self.matrix.voltage_source(pins, source);
        self.join(pins);
    }
}

fn stamp_branch(branch: &Branch, stamp: &mut Stamping<'_>, settings: Settings, clamp: bool) {
    if branch.conductance > 0.0 {
        if clamp {
            stamp.join(branch.terminals);
        } else {
            stamp.conductance(branch.terminals, branch.conductance);
        }
    }
    for (pins, g) in [branch.secondary, branch.internal].into_iter().flatten() {
        if g > 0.0 {
            stamp.conductance(pins, g);
        }
    }
    if let Some(source) = branch.source {
        stamp.voltage_source(branch.terminals, source);
        if branch.kind == Part::Battery {
            stamp.add(Some(source), Some(source), -branch.extra[0]);
        }
        if let Some(model) = branch.op_amp.filter(|model| !model.has_limits()) {
            let constraint = if branch.op_amp_drive.is_some() {
                op_amp::Constraint::TrackDrive
            } else {
                op_amp::Constraint::Gain(model.gain())
            };
            branch.stamp_op_amp(stamp, constraint);
        }
        if branch.kind == Part::Vcvs {
            let [plus, minus] = branch.controls;
            stamp.add(Some(source), plus, -branch.value);
            stamp.add(Some(source), minus, branch.value);
        }
    }
    if branch.kind == Part::Vccs {
        stamp.vccs(branch.terminals, branch.controls, branch.value);
    }
    branch.stamp_model(stamp, settings, clamp);
    if branch.kind.junction()
        || branch.kind == Part::AnalogSwitch
        || branch.kind.transistor()
        || branch.kind.semiconductor_family().is_some()
    {
        if branch.kind.bipolar() || branch.kind == Part::ConfigurableBjt {
            stamp.join([branch.controls[0], branch.terminals[0]]);
        } else if matches!(branch.kind, Part::Njfet | Part::Pjfet | Part::Triode) {
            stamp.join([branch.controls[0], branch.terminals[1]]);
        }
        stamp.join(branch.terminals);
    }
    if branch.kind == Part::AnalogSwitch && branch.extra[3] != 0.0 {
        for pin in branch.terminals {
            stamp.conductance([pin, None], branch.extra[0].recip());
        }
    }
}

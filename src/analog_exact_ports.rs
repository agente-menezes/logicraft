use super::super::{
    Branch, Integration, Lu, Matrix, Part, Settings, Stamp, difference, models, stamp_current,
};
use super::{network, storage_count};

#[derive(Clone, Copy)]
pub(super) struct Port {
    pub index: usize,
    pub capacitor: bool,
    pub winding: usize,
    pub open: bool,
    mass: f64,
    terminals: [Option<usize>; 2],
    resistance: f64,
    clamp: Option<usize>,
    direct_response: Option<DirectResponse>,
}

#[derive(Clone, Copy)]
enum DirectResponse {
    InternalVoltage(usize),
    SeriesCurrent {
        parallel: usize,
        direction: f64,
        series: usize,
    },
}

impl Port {
    pub(super) fn storage(self) -> f64 {
        self.mass
    }

    pub(super) fn drive(self, solution: &[f64], state: f64) -> f64 {
        self.clamp.map_or_else(
            || (-self.resistance).mul_add(state, difference(self.terminals, solution)),
            |current| solution[current],
        )
    }

    pub(super) fn initial(self, branch: &Branch) -> f64 {
        if branch.kind == Part::Crystal {
            return [branch.state[0], branch.state[2], branch.last_voltage][self.winding];
        }
        if branch.kind == Part::Battery {
            return branch.state[1];
        }
        match (self.capacitor, self.winding) {
            (true, _) => branch.last_voltage,
            (false, 0) => branch.last_current,
            (false, index) => branch.state[2 * (index - 1)],
        }
    }

    pub(super) fn save(self, branch: &mut Branch, state: f64, rate: f64) {
        if branch.kind == Part::Crystal {
            match self.winding {
                0 => branch.state[0] = state,
                1 => (branch.state[1], branch.state[2]) = (rate, state),
                2 => (branch.last_voltage, branch.state[3]) = (state, rate),
                _ => unreachable!(),
            }
            return;
        }
        if branch.kind == Part::Battery {
            (branch.state[1], branch.state[2]) = (state, rate);
            return;
        }
        if branch.kind == Part::Relay {
            (branch.last_voltage, branch.last_current) =
                (self.resistance.mul_add(state, rate), state);
            return;
        }
        match (self.capacitor, self.winding) {
            (true, _) => (branch.last_voltage, branch.last_current) = (state, rate),
            (false, 0) => (branch.last_voltage, branch.last_current) = (rate, state),
            (false, index) => {
                let slot = 2 * (index - 1);
                branch.state[slot] = state;
                branch.state[slot + 1] = rate;
            }
        }
    }
}

pub(super) struct Clamped {
    pub ports: Vec<Port>,
    pub members: Vec<Member>,
    pub fixed: Vec<FixedCapacitor>,
    pub output_size: usize,
    matrix: Matrix,
    factor: Lu,
    rhs: Vec<f64>,
    correction: Vec<f64>,
}

pub(super) struct Member {
    pub port: Port,
    pub state: usize,
    pub direction: f64,
    pub current_share: f64,
}

pub(super) struct FixedCapacitor {
    pub port: Port,
    pub source: usize,
    pub direction: f64,
    pub voltage: f64,
    pub current: f64,
}

impl FixedCapacitor {
    pub(super) fn source_rate(time: f64, branch: &Branch) -> f64 {
        let angle = std::f64::consts::TAU * time;
        match branch.kind {
            Part::AcVoltage | Part::AcRail => {
                let phase = (branch.frequency * time + branch.extra[1] / 360.0).rem_euclid(1.0);
                std::f64::consts::TAU
                    * branch.frequency
                    * branch.value
                    * (std::f64::consts::TAU * phase).cos()
            }
            Part::Am => {
                let (wave, slope) = (angle * branch.frequency).sin_cos();
                let (modulation, change) = (angle * branch.extra[0]).sin_cos();
                (0.5 * std::f64::consts::TAU * branch.value)
                    * (branch.extra[0] * change * wave
                        + (1.0 + modulation) * branch.frequency * slope)
            }
            _ => 0.0,
        }
    }

    pub(super) fn sample(&mut self, rate: f64, source: usize, solution: &mut [f64]) -> bool {
        self.voltage = difference(self.port.terminals, solution);
        self.current = self.direction * self.port.mass * rate;
        let current = &mut solution[source];
        *current -= self.direction * self.current;
        self.voltage.is_finite() && self.current.is_finite() && current.is_finite()
    }
}

#[derive(Clone, Copy)]
enum Binding {
    Free { state: usize, direction: f64 },
    Imposed { source: usize, direction: f64 },
}

impl Clamped {
    pub(super) fn new(
        base: &Matrix,
        branches: &[Option<Branch>],
        indices: &[usize],
        settings: Settings,
    ) -> Option<Self> {
        let mut size = base.size;
        let mut physical = Vec::new();
        for &index in indices {
            let branch = branches[index].as_ref()?;
            let crystal_node = (branch.kind == Part::Crystal).then(|| {
                let node = size;
                size += 1;
                node
            });
            let start = physical.len();
            let mut push = |winding, capacitor: bool, terminals, mass, resistance| {
                physical.push(Port {
                    index,
                    capacitor,
                    winding,
                    open: false,
                    mass,
                    terminals,
                    resistance,
                    clamp: None,
                    direct_response: None,
                });
            };
            if branch.kind == Part::Battery {
                let polarization = size;
                size += 1;
                push(0, true, [Some(polarization), None], branch.extra[2], 0.0);
                continue;
            }
            if let Some(internal) = crystal_node {
                let raw = models::crystal_storage(branch.extra);
                let [positive, negative] = branch.terminals;
                push(0, true, [Some(internal), negative], raw.series, 0.0);
                push(
                    1,
                    false,
                    [positive, Some(internal)],
                    raw.inductance,
                    branch.value,
                );
                push(2, true, branch.terminals, raw.parallel, 0.0);
                physical[start].direct_response = Some(DirectResponse::InternalVoltage(internal));
                continue;
            }
            let capacitor = branch.kind.capacitive();
            let mass = if capacitor {
                branch.value * 1e-6
            } else {
                branch.value
            };
            push(
                0,
                capacitor,
                branch.terminals,
                mass,
                if branch.kind == Part::Relay {
                    branch.extra[0]
                } else {
                    branch.series_resistance
                },
            );
            if branch.kind == Part::Transformer {
                push(
                    1,
                    false,
                    branch.controls,
                    mass * branch.extra[0].powi(2),
                    0.0,
                );
            } else if branch.kind == Part::TappedTransformer {
                let secondary = mass * (branch.extra[0] / 2.0).powi(2);
                for (winding, terminals) in branch.tapped_windings().into_iter().enumerate().skip(1)
                {
                    push(winding, false, terminals, secondary, 0.0);
                }
            }
        }
        let (mut ports, bindings, members, fixed) = reduce_capacitors(&physical, branches);
        if (physical.len() != 1 || ports.len() != 1 || network::has_held_inputs(branches))
            && !network::fits(branches, ports.len())
        {
            return None;
        }
        for port in ports.iter_mut().filter(|port| port.capacitor) {
            port.clamp = Some(size);
            size += 1;
        }
        for (index, port) in physical.iter().enumerate() {
            if port.winding == 1 && branches[port.index].as_ref()?.kind == Part::Crystal {
                let clamp = |binding| match binding {
                    Binding::Free { state, direction } => Some((ports[state].clamp?, direction)),
                    Binding::Imposed { source, direction } => {
                        Some((branches[source].as_ref()?.source?, direction))
                    }
                };
                let (parallel, direction) = clamp(bindings[index + 1])?;
                let (series, _) = clamp(bindings[index - 1])?;
                if let Binding::Free { state, .. } = bindings[index] {
                    ports[state].direct_response = Some(DirectResponse::SeriesCurrent {
                        parallel,
                        direction,
                        series,
                    });
                }
            }
        }
        let mut matrix = Matrix::zero(size);
        for (row, destination) in base
            .cells
            .chunks_exact(base.size)
            .zip(matrix.cells.chunks_exact_mut(size))
        {
            destination[..base.size].copy_from_slice(row);
        }
        for port in &ports {
            if let Some(source) = port.clamp {
                // Clamp the internal capacitor voltage behind its series resistor.
                matrix.voltage_source(port.terminals, source);
                matrix.add(Some(source), Some(source), -port.resistance);
            }
        }
        for port in &physical {
            let branch = branches[port.index].as_ref()?;
            if branch.kind == Part::Battery {
                // Terminal voltage includes polarization. The same cell
                // current flows through the internal parallel RC network.
                let polarization = port.terminals[0];
                matrix.add(branch.source, polarization, -1.0);
                matrix.add(polarization, branch.source, -1.0);
                matrix.conductance(port.terminals, branch.extra[1].recip());
            }
        }
        replace_open_winding_rows(base, &mut matrix, &mut ports, branches, settings)?;
        let factor = matrix.factor_cached()?;
        Some(Self {
            ports,
            members,
            fixed,
            output_size: base.size,
            matrix,
            factor,
            rhs: vec![0.0; size],
            correction: vec![0.0; size],
        })
    }

    pub(super) fn bias(&mut self, branches: &[Option<Branch>]) -> Option<Vec<f64>> {
        self.rhs.fill(0.0);
        for branch in branches.iter().flatten() {
            if let Some(source) = branch.source {
                self.rhs[source] = if super::held_voltage(branch) {
                    0.0
                } else if branch.kind == Part::Am {
                    if branch.frequency == branch.extra[0] {
                        branch.value * 0.25
                    } else {
                        0.0
                    }
                } else if branch.kind.periodic() {
                    branch.extra[0]
                } else {
                    branch.source_voltage(0.0)
                };
            }
            if matches!(branch.kind, Part::Current | Part::Ohmmeter) {
                stamp_current(&mut self.rhs, branch.terminals, branch.history(false));
            }
        }
        self.solve()
    }

    pub(super) fn unit(&mut self, index: usize, amplitude: f64) -> Option<Vec<f64>> {
        self.rhs.fill(0.0);
        let port = self.ports[index];
        if let Some(source) = port.clamp {
            self.rhs[source] = amplitude;
        } else if !port.open {
            stamp_current(&mut self.rhs, port.terminals, amplitude);
        }
        if let Some(response) = port.direct_response {
            let mut solution = vec![0.0; self.matrix.size];
            match response {
                // The clamped motional current disconnects this internal
                // terminal from the rest of the algebraic network.
                DirectResponse::InternalVoltage(node) => solution[node] = amplitude,
                // The motional current enters through one voltage clamp and
                // leaves through the other, with all node voltages zero.
                DirectResponse::SeriesCurrent {
                    parallel,
                    direction,
                    series,
                } => {
                    solution[parallel] = -direction * amplitude;
                    solution[series] = amplitude;
                }
            }
            if self
                .factor
                .check_residual(&self.matrix, &self.rhs, &solution, &mut self.correction)
            {
                return Some(solution);
            }
        }
        self.solve()
    }

    pub(super) fn source(&mut self, source: &Branch, gain: f64) -> Option<Vec<f64>> {
        self.rhs.fill(0.0);
        self.rhs[source.source?] = source.value * gain;
        self.solve()
    }

    pub(super) fn unit_voltage(&mut self, source: &Branch) -> Option<Vec<f64>> {
        self.rhs.fill(0.0);
        self.rhs[source.source?] = 1.0;
        self.solve()
    }

    pub(super) fn injection(&mut self, terminals: [Option<usize>; 2]) -> Option<Vec<f64>> {
        self.rhs.fill(0.0);
        stamp_current(&mut self.rhs, terminals, -1.0);
        self.solve()
    }

    pub(super) fn line_wave(&mut self, branch: &Branch, end: usize) -> Option<Vec<f64>> {
        self.rhs.fill(0.0);
        let mut wave = [0.0; 2];
        wave[end] = 1.0;
        models::Line::stamp_incident(branch, &mut self.rhs, wave);
        self.solve()
    }

    fn solve(&mut self) -> Option<Vec<f64>> {
        let mut solution = vec![0.0; self.matrix.size];
        self.factor
            .solve_checked(&self.matrix, &self.rhs, &mut solution, &mut self.correction)
            .then_some(solution)
    }
}

fn orientation(left: [Option<usize>; 2], right: [Option<usize>; 2]) -> Option<f64> {
    if left == right {
        Some(1.0)
    } else if left == [right[1], right[0]] {
        Some(-1.0)
    } else {
        None
    }
}

fn reduce_capacitors(
    physical: &[Port],
    branches: &[Option<Branch>],
) -> (Vec<Port>, Vec<Binding>, Vec<Member>, Vec<FixedCapacitor>) {
    let mut ports: Vec<Port> = Vec::new();
    let mut bindings = Vec::new();
    let mut members = Vec::new();
    let mut fixed = Vec::new();
    let drivers: Vec<_> = branches
        .iter()
        .enumerate()
        .filter_map(|(index, branch)| {
            let branch = branch.as_ref()?;
            matches!(
                branch.kind,
                Part::DcVoltage
                    | Part::DcRail
                    | Part::VariableRail
                    | Part::AcVoltage
                    | Part::AcRail
                    | Part::Am
            )
            .then_some((index, branch.terminals))
        })
        .collect();
    for &port in physical {
        if port.capacitor && port.resistance == 0.0 {
            if let Some((source, direction)) = drivers.iter().find_map(|&(source, terminals)| {
                orientation(port.terminals, terminals).map(|direction| (source, direction))
            }) {
                bindings.push(Binding::Imposed { source, direction });
                fixed.push(FixedCapacitor {
                    port,
                    source,
                    direction,
                    voltage: 0.0,
                    current: 0.0,
                });
                continue;
            }
            if let Some((state, direction)) =
                ports.iter().enumerate().find_map(|(index, existing)| {
                    if existing.capacitor && existing.resistance == 0.0 {
                        orientation(port.terminals, existing.terminals)
                            .map(|direction| (index, direction))
                    } else {
                        None
                    }
                })
            {
                ports[state].mass += port.mass;
                bindings.push(Binding::Free { state, direction });
                members.push(Member {
                    port,
                    state,
                    direction,
                    current_share: 0.0,
                });
                continue;
            }
        }
        let state = ports.len();
        ports.push(port);
        bindings.push(Binding::Free {
            state,
            direction: 1.0,
        });
        members.push(Member {
            port,
            state,
            direction: 1.0,
            current_share: 1.0,
        });
    }
    for member in &mut members {
        if member.port.capacitor {
            member.current_share = member.direction * member.port.mass / ports[member.state].mass;
        }
    }
    fixed.sort_by_key(|capacitor| capacitor.source);
    (ports, bindings, members, fixed)
}

fn replace_open_winding_rows(
    base: &Matrix,
    matrix: &mut Matrix,
    ports: &mut [Port],
    branches: &[Option<Branch>],
    settings: Settings,
) -> Option<()> {
    if !branches
        .iter()
        .flatten()
        .any(|branch| matches!(branch.kind, Part::Transformer | Part::TappedTransformer))
    {
        return Some(());
    }
    let mut terminals_used = vec![0_u8; base.size];
    for port in ports.iter() {
        for terminal in port.terminals.into_iter().flatten() {
            if let Some(used) = terminals_used.get_mut(terminal) {
                *used = used.saturating_add(1);
            }
        }
    }
    for source in branches
        .iter()
        .flatten()
        .filter(|branch| branch.kind == Part::Current)
    {
        for terminal in source.terminals.into_iter().flatten() {
            terminals_used[terminal] = u8::MAX;
        }
    }
    for index in 0..ports.len() {
        let winding = ports[index];
        let branch = branches[winding.index].as_ref()?;
        let Some(weights) = winding_rates(branch, settings) else {
            continue;
        };
        let count = storage_count(branch);
        if count < 2 {
            continue;
        }
        let free = winding.terminals.into_iter().flatten().find(|&node| {
            terminals_used[node] == 1
                && base.cells[node * base.size..(node + 1) * base.size]
                    .iter()
                    .all(|&value| value == 0.0)
        });
        if let Some(node) = free {
            // This terminal carries no current. Its voltage is therefore
            // set by the row of L⁻¹v that makes its winding current constant.
            let start = index - winding.winding;
            for (port, &weight) in ports[start..start + count]
                .iter()
                .zip(&weights[winding.winding])
            {
                let [positive, negative] = port.terminals;
                matrix.add(Some(node), positive, weight);
                matrix.add(Some(node), negative, -weight);
            }
            ports[index].open = true;
        }
    }
    Some(())
}

pub(super) fn winding_rates(branch: &Branch, settings: Settings) -> Option<[[f64; 3]; 3]> {
    // Backward-Euler's winding admittance is h times the inverse inductance
    // matrix and can be used directly as the exact integrator's derivative.
    let settings = Settings {
        integration: Integration::BackwardEuler,
        ..settings
    };
    match branch.kind {
        Part::Transformer => {
            let [a, b, d] = branch.transformer_admittance(settings);
            Some([[a, b, 0.0], [b, d, 0.0], [0.0; 3]])
        }
        Part::TappedTransformer => Some(branch.tapped_admittance(settings)),
        _ => None,
    }
}

use super::{Branch, Lu, Matrix, Stamp, check_row};

const MAX_PORTS: usize = 24;
const MIN_ELIMINATED: usize = 8;

pub(super) struct Reduction {
    ports: Vec<usize>,
    linear: Vec<usize>,
    lookup: Vec<Option<usize>>,
    base_port: Matrix,
    feedback: Vec<f64>,
    response: Vec<f64>,
    // Port rows hold only their linear columns. The full port block is
    // restamped for each Newton iteration.
    static_rows: Vec<Vec<(usize, f64)>>,
    linear_factor: Lu,
    linear_rhs: Vec<f64>,
    linear_bias: Vec<f64>,
    repair_bias: Vec<f64>,
    port_rhs: Vec<f64>,
    port_solution: Vec<f64>,
    port_correction: Vec<f64>,
}

impl Reduction {
    pub(super) fn new(matrix: &Matrix, branches: &[Option<Branch>]) -> Option<Self> {
        let mut retained = vec![false; matrix.size];
        for branch in branches
            .iter()
            .flatten()
            .filter(|branch| branch.nonlinear())
        {
            for node in branch
                .terminals
                .into_iter()
                .chain(branch.controls)
                .chain(branch.op_amp_rails)
                .chain([branch.source, branch.sense_source, branch.op_amp_drive])
                .chain(
                    [branch.secondary, branch.internal]
                        .into_iter()
                        .flatten()
                        .flat_map(|(pins, _)| pins),
                )
                .flatten()
            {
                retained[node] = true;
            }
        }
        let mut count = retained.iter().filter(|&&keep| keep).count();
        if count == 0 || count > MAX_PORTS || matrix.size - count < MIN_ELIMINATED {
            return None;
        }
        loop {
            let previous = count;
            for (index, row) in matrix.cells.chunks_exact(matrix.size).enumerate() {
                if !retained[index]
                    && !row
                        .iter()
                        .zip(&retained)
                        .any(|(&value, &keep)| value != 0.0 && !keep)
                {
                    // Keep a constraint with its port variables, for example
                    // an ideal source that directly biases a transistor pin.
                    retained[index] = true;
                    count += 1;
                    if count > MAX_PORTS {
                        return None;
                    }
                }
            }
            if count == previous {
                break;
            }
        }
        let (ports, linear): (Vec<_>, Vec<_>) =
            (0..matrix.size).partition(|&index| retained[index]);
        if linear.len() < MIN_ELIMINATED || count >= linear.len() {
            return None;
        }
        let mut lookup = vec![None; matrix.size];
        let mut linear_lookup = vec![0; matrix.size];
        for (index, &node) in ports.iter().enumerate() {
            lookup[node] = Some(index);
        }
        for (index, &node) in linear.iter().enumerate() {
            linear_lookup[node] = index;
        }
        let coefficient = |row, column| matrix.cells[row * matrix.size + column];
        let mut linear_block = Matrix::zero(linear.len());
        for (row, &full_row) in linear_block
            .cells
            .chunks_exact_mut(linear.len())
            .zip(&linear)
        {
            for (cell, &full_column) in row.iter_mut().zip(&linear) {
                *cell = coefficient(full_row, full_column);
            }
        }
        let mut linear_factor = linear_block.factor_cached()?;
        let mut linear_rhs = vec![0.0; linear.len()];
        let mut linear_bias = vec![0.0; linear.len()];
        let mut correction = vec![0.0; linear.len()];
        // Each column gives the eliminated variables produced by an imposed
        // unit port voltage/current. Its sign includes moving the port term
        // to the right of the linear equations.
        let mut response = vec![0.0; count * linear.len()];
        for (index, &port) in ports.iter().enumerate() {
            for (entry, &node) in linear_rhs.iter_mut().zip(&linear) {
                *entry = -coefficient(node, port);
            }
            if !linear_factor.solve_checked(
                &linear_block,
                &linear_rhs,
                &mut linear_bias,
                &mut correction,
            ) {
                return None;
            }
            for (row, &value) in response.chunks_exact_mut(count).zip(&linear_bias) {
                row[index] = value;
            }
        }
        let static_rows: Vec<Vec<_>> = matrix
            .cells
            .chunks_exact(matrix.size)
            .enumerate()
            .map(|(row, entries)| {
                entries
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|&(column, value)| value != 0.0 && !(retained[row] && retained[column]))
                    .collect()
            })
            .collect();
        let mut base_port = Matrix::zero(count);
        let mut feedback = vec![0.0; count * count];
        for (index, &row) in ports.iter().enumerate() {
            for (local, &column) in ports.iter().enumerate() {
                base_port.cells[index * count + local] = coefficient(row, column);
                feedback[index * count + local] =
                    static_rows[row].iter().fold(0.0, |sum, &(linear, cell)| {
                        cell.mul_add(response[linear_lookup[linear] * count + local], sum)
                    });
            }
        }
        Some(Self {
            ports,
            linear,
            lookup,
            base_port,
            feedback,
            response,
            static_rows,
            linear_factor,
            linear_rhs,
            linear_bias,
            repair_bias: correction,
            port_rhs: vec![0.0; count],
            port_solution: vec![0.0; count],
            port_correction: vec![0.0; count],
        })
    }

    pub(super) fn prepare(&mut self, rhs: &[f64]) -> bool {
        for (value, &index) in self.linear_rhs.iter_mut().zip(&self.linear) {
            *value = rhs[index];
        }
        self.linear_bias.copy_from_slice(&self.linear_rhs);
        self.linear_factor.kernel.solve(&mut self.linear_bias)
    }

    pub(super) fn stamp(&self) -> PortStamp<'_> {
        PortStamp {
            lookup: &self.lookup,
            block: self.base_port.clone(),
            complete: true,
        }
    }

    pub(super) fn solve(
        &mut self,
        port: &Matrix,
        rhs: &[f64],
        solution: &mut [f64],
        residual: &mut [f64],
    ) -> bool {
        if self
            .linear
            .iter()
            .zip(&self.linear_rhs)
            .any(|(&index, &value)| rhs[index] != value)
        {
            return false;
        }
        let mut reduced = port.clone();
        for (value, &feedback) in reduced.cells.iter_mut().zip(&self.feedback) {
            *value += feedback;
        }
        let Some(mut factor) = reduced.factor() else {
            return false;
        };
        if !self.recover(&reduced, &mut factor, rhs, solution) {
            return false;
        }
        let mut delta = Vec::new();
        for attempt in 0..=2 {
            if self.check(port, rhs, solution, residual) {
                return true;
            }
            if attempt == 2 {
                return false;
            }
            // Refine the full stamped equations using the same elimination.
            // Preserve the step's cached linear RHS for the next Newton iteration.
            delta.resize(rhs.len(), 0.0);
            std::mem::swap(&mut self.linear_bias, &mut self.repair_bias);
            for (value, &node) in self.linear_bias.iter_mut().zip(&self.linear) {
                *value = residual[node];
            }
            let repaired = self.linear_factor.kernel.solve(&mut self.linear_bias)
                && self.recover(&reduced, &mut factor, residual, &mut delta);
            std::mem::swap(&mut self.linear_bias, &mut self.repair_bias);
            if !repaired {
                return false;
            }
            for (value, &change) in solution.iter_mut().zip(&delta) {
                *value += change;
            }
        }
        false
    }

    fn recover(
        &mut self,
        reduced: &Matrix,
        factor: &mut Lu,
        rhs: &[f64],
        solution: &mut [f64],
    ) -> bool {
        for (&node, &bias) in self.linear.iter().zip(&self.linear_bias) {
            solution[node] = bias;
        }
        for (entry, &node) in self.port_rhs.iter_mut().zip(&self.ports) {
            *entry = self.static_rows[node]
                .iter()
                .fold(rhs[node], |sum, &(column, cell)| {
                    (-cell).mul_add(solution[column], sum)
                });
        }
        if !factor.solve_checked(
            reduced,
            &self.port_rhs,
            &mut self.port_solution,
            &mut self.port_correction,
        ) {
            return false;
        }
        for (&node, &value) in self.ports.iter().zip(&self.port_solution) {
            solution[node] = value;
        }
        for (&node, row) in self
            .linear
            .iter()
            .zip(self.response.chunks_exact(self.ports.len()))
        {
            solution[node] = row
                .iter()
                .zip(&self.port_solution)
                .fold(solution[node], |sum, (&a, &b)| a.mul_add(b, sum));
        }
        true
    }

    fn check(&self, port: &Matrix, rhs: &[f64], solution: &[f64], residual: &mut [f64]) -> bool {
        let mut accurate = true;
        for (index, output) in residual.iter_mut().enumerate() {
            let entries = self.static_rows[index].iter().copied();
            accurate &= if let Some(local) = self.lookup[index] {
                let added = self
                    .ports
                    .iter()
                    .copied()
                    .zip(
                        port.cells[local * port.size..(local + 1) * port.size]
                            .iter()
                            .copied(),
                    )
                    .filter(|&(_, value)| value != 0.0);
                check_row(rhs[index], solution, entries.chain(added), output)
            } else {
                check_row(rhs[index], solution, entries, output)
            };
        }
        accurate
    }
}

pub(super) struct PortStamp<'a> {
    lookup: &'a [Option<usize>],
    block: Matrix,
    complete: bool,
}

impl PortStamp<'_> {
    pub(super) fn finish(self) -> Option<Matrix> {
        self.complete.then_some(self.block)
    }
}

impl Stamp for PortStamp<'_> {
    fn add(&mut self, row: Option<usize>, column: Option<usize>, value: f64) {
        if let (Some(row), Some(column)) = (row, column) {
            if let (Some(row), Some(column)) = (self.lookup[row], self.lookup[column]) {
                self.block.add(Some(row), Some(column), value);
            } else if value != 0.0 {
                self.complete = false;
            }
        }
    }
}

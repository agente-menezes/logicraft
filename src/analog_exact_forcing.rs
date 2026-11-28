use super::Piecewise;
use super::{Exponential, MAX_STATES, dot, exponential, product};
use crate::analog::waveform::Segment;

const MAX_PHASE_CLASSES: u32 = 16;

pub(super) struct Periodic {
    shape: Piecewise,
    segments: Vec<Segment>,
    generator: Vec<f64>,
    width: usize,
    full_step: Vec<f64>,
    cycles: Vec<Cycle>,
    frequency: f64,
    step_cycles: f64,
    phase_offset: f64,
    start_phase: f64,
    grid: Option<(u32, u32)>,
    fractional: Option<Fractional>,
    cached: Vec<PhaseStep>,
}

struct Cycle {
    flow: Vec<f64>,
    kick: Vec<f64>,
}

struct PhaseStep {
    kick: [f64; MAX_STATES],
    sample: f64,
}

struct Fractional {
    blocks: Vec<Vec<f64>>,
    resolution: f64,
}

pub(super) struct AdaptivePeriodic {
    shape: Piecewise,
    segments: Vec<Segment>,
    frequency: f64,
    phase_offset: f64,
    step_cycles: f64,
    start_phase: f64,
    width: usize,
    generator: Vec<f64>,
    exponential: Exponential,
    flow_duration: Option<f64>,
    cycle_flow: Vec<f64>,
    squared_flow: Vec<f64>,
}

#[derive(Clone, Copy)]
struct FrozenDynamics<'a> {
    rows: &'a [f64],
    width: usize,
    drive: &'a [f64],
}

impl AdaptivePeriodic {
    pub(super) fn new(
        shape: Piecewise,
        count: usize,
        frequency: f64,
        phase_offset: f64,
        step: f64,
    ) -> Option<Self> {
        let step_cycles = frequency * step;
        if !(0.0 < step_cycles && step_cycles < u64::MAX as f64) {
            return None;
        }
        let width = count + 2;
        let cycle_cells = if step_cycles >= 1.0 { count * count } else { 0 };
        Some(Self {
            shape,
            segments: shape.segments(),
            frequency,
            phase_offset,
            step_cycles,
            start_phase: 0.0,
            width,
            generator: vec![0.0; width * width],
            exponential: Exponential::new(width),
            flow_duration: None,
            cycle_flow: vec![0.0; cycle_cells],
            squared_flow: vec![0.0; cycle_cells],
        })
    }

    pub(super) fn advance(
        &mut self,
        origin: f64,
        index: u64,
        dynamics: &[f64],
        dynamics_width: usize,
        drive: &[f64],
        forcing: &mut [f64],
    ) -> Option<f64> {
        if index == 0 {
            self.start_phase = (self.frequency * origin + self.phase_offset)
                .rem_euclid(1.0)
                .min(1.0_f64.next_down());
        }
        let phase_at =
            |index| (self.start_phase + (index as f64 * self.step_cycles.fract()).fract()).fract();
        let phase = phase_at(index);
        let endpoint = phase_at(index + 1);
        let count = forcing.len();
        if count == 0 {
            return Some(self.shape.value(endpoint));
        }
        // Equal-length segments share the same transition for these frozen
        // dynamics, even when the voltage and slope differ.
        self.flow_duration = None;
        let mut kick = [0.0; MAX_STATES];
        let mut next = [0.0; MAX_STATES];
        let model = FrozenDynamics {
            rows: dynamics,
            width: dynamics_width,
            drive,
        };
        let leading = if phase == 0.0 && self.step_cycles > 1.0 {
            0.0
        } else {
            self.step_cycles.min(1.0 - phase)
        };
        self.integrate(
            phase,
            leading,
            model,
            &mut kick[..count],
            &mut next[..count],
        )?;
        let remaining = self.step_cycles - leading;
        if remaining >= 1.0 {
            self.complete_cycles(
                remaining.floor() as u64,
                model,
                &mut kick[..count],
                &mut next[..count],
            )?;
        }
        let tail = remaining.fract();
        if tail > 0.0 {
            self.integrate(0.0, tail, model, &mut kick[..count], &mut next[..count])?;
        }
        for (value, added) in forcing.iter_mut().zip(kick) {
            *value += added;
            if !value.is_finite() {
                return None;
            }
        }
        Some(self.shape.value(endpoint))
    }

    fn integrate(
        &mut self,
        mut phase: f64,
        mut remaining: f64,
        model: FrozenDynamics<'_>,
        kick: &mut [f64],
        next: &mut [f64],
    ) -> Option<()> {
        let count = kick.len();
        let mut start = 0.0;
        for index in 0..self.segments.len() {
            if remaining <= 0.0 {
                break;
            }
            let Segment { end, value, slope } = self.segments[index];
            if phase < end {
                let available = end - phase;
                self.flow(remaining.min(available), model)?;
                let value = slope.mul_add(phase - start, value);
                let slope = slope * self.step_cycles;
                for (output, row) in next
                    .iter_mut()
                    .zip(self.exponential.flow.chunks_exact(self.width))
                {
                    *output = row[count + 1]
                        .mul_add(slope, row[count].mul_add(value, dot(&row[..count], kick)));
                }
                kick.copy_from_slice(next);
                phase = end;
                remaining -= available;
            }
            start = end;
        }
        Some(())
    }

    fn flow(&mut self, duration: f64, model: FrozenDynamics<'_>) -> Option<()> {
        if self.flow_duration == Some(duration) {
            return Some(());
        }
        let count = self.width - 2;
        let fraction = duration / self.step_cycles;
        for ((row, dynamics), &gain) in self
            .generator
            .chunks_exact_mut(self.width)
            .zip(model.rows.chunks_exact(model.width))
            .zip(model.drive)
        {
            for (entry, &coefficient) in row[..count].iter_mut().zip(dynamics) {
                *entry = coefficient * fraction;
            }
            row[count] = gain * fraction;
        }
        self.generator[count * self.width + count + 1] = fraction;
        self.exponential.compute(&self.generator, self.width)?;
        self.flow_duration = Some(duration);
        Some(())
    }

    fn complete_cycles(
        &mut self,
        mut periods: u64,
        model: FrozenDynamics<'_>,
        kick: &mut [f64],
        next: &mut [f64],
    ) -> Option<()> {
        let count = kick.len();
        let mut offset = [0.0; MAX_STATES];
        self.integrate(0.0, 1.0, model, &mut offset[..count], next)?;
        self.flow(1.0, model)?;
        for (output, row) in self
            .cycle_flow
            .chunks_exact_mut(count)
            .zip(self.exponential.flow.chunks_exact(self.width))
        {
            output.copy_from_slice(&row[..count]);
        }
        // Square the affine cycle map so long steps cost logarithmically many
        // compositions. Dynamics are frozen for the whole timestep.
        loop {
            if periods & 1 != 0 {
                for ((value, row), &shift) in next
                    .iter_mut()
                    .zip(self.cycle_flow.chunks_exact(count))
                    .zip(&offset)
                {
                    *value = dot(row, kick) + shift;
                }
                kick.copy_from_slice(next);
            }
            periods >>= 1;
            if periods == 0 {
                break;
            }
            for ((value, row), &shift) in next
                .iter_mut()
                .zip(self.cycle_flow.chunks_exact(count))
                .zip(&offset)
            {
                *value = dot(row, &offset[..count]) + shift;
            }
            offset[..count].copy_from_slice(next);
            product(
                &self.cycle_flow,
                &self.cycle_flow,
                &mut self.squared_flow,
                count,
            );
            std::mem::swap(&mut self.cycle_flow, &mut self.squared_flow);
        }
        Some(())
    }
}

impl Periodic {
    pub(super) fn new(
        shape: Piecewise,
        dynamics: &[f64],
        drive: &[f64],
        frequency: f64,
        phase_offset: f64,
        step: f64,
    ) -> Option<Self> {
        let count = drive.len();
        let width = count + 2;
        let step_cycles = frequency * step;
        if !step_cycles.is_finite() || step_cycles <= 0.0 {
            return None;
        }
        let mut generator = vec![0.0; width * width];
        // Augment the storage ODE with a source value and its constant
        // derivative. The top two extra columns integrate a level and a ramp.
        for (index, row) in dynamics.chunks_exact(count).enumerate() {
            let start = index * width;
            generator[start..start + count].copy_from_slice(row);
            generator[start + count] = drive[index];
        }
        generator[count * width + count + 1] = 1.0;
        let full_step = exponential(generator.clone(), width)?.0;
        let grid = (1..=MAX_PHASE_CLASSES).find_map(|classes| {
            let numerator = (step_cycles * f64::from(classes)).round();
            (numerator / f64::from(classes) == step_cycles)
                .then_some((classes, numerator as u32 % classes))
        });
        let fractional = if grid.is_none() {
            Some(Fractional::new(&generator, width)?)
        } else {
            None
        };
        let mut source = Self {
            shape,
            segments: shape.segments(),
            generator,
            width,
            full_step,
            cycles: Vec::new(),
            frequency,
            step_cycles,
            phase_offset,
            start_phase: 0.0,
            grid,
            fractional,
            cached: Vec::new(),
        };
        if step_cycles >= 1.0 {
            let block = source.flow(1.0)?;
            let flow: Vec<_> = block
                .chunks_exact(width)
                .take(count)
                .flat_map(|row| row[..count].iter().copied())
                .collect();
            let mut kick = vec![0.0; count];
            let mut scratch = vec![0.0; count];
            source.integrate(0.0, 1.0, &mut kick, &mut scratch)?;
            source.cycles.push(Cycle { flow, kick });
            let mut periods = (step_cycles as u64) >> 1;
            while periods != 0 {
                let previous = source.cycles.last()?;
                let mut flow = vec![0.0; count * count];
                product(&previous.flow, &previous.flow, &mut flow, count);
                let kick = previous
                    .flow
                    .chunks_exact(count)
                    .zip(&previous.kick)
                    .map(|(row, &kick)| dot(row, &previous.kick) + kick)
                    .collect();
                source.cycles.push(Cycle { flow, kick });
                periods >>= 1;
            }
        }
        Some(source)
    }

    pub(super) fn advance(&mut self, origin: f64, index: u64, forcing: &mut [f64]) -> Option<f64> {
        if index == 0 {
            self.cached.clear();
            self.start_phase = (self.frequency * origin + self.phase_offset)
                .rem_euclid(1.0)
                .min(1.0_f64.next_down());
            // A commensurate waveform returns to the same set of phase
            // classes. Prepare their integrals once per topology segment.
            if let Some((classes, increment)) = self.grid {
                let phase_at = |index| {
                    (self.start_phase
                        + f64::from((index * increment) % classes) / f64::from(classes))
                    .fract()
                };
                for index in 0..classes {
                    self.cached
                        .push(self.phase_step(phase_at(index), phase_at(index + 1))?);
                }
            }
        }
        let computed;
        let step = if self.cached.is_empty() {
            computed = self.phase_step(self.phase_at(index), self.phase_at(index + 1))?;
            &computed
        } else {
            &self.cached[(index % self.cached.len() as u64) as usize]
        };
        for (total, kick) in forcing.iter_mut().zip(&step.kick) {
            *total += kick;
        }
        Some(step.sample)
    }

    fn phase_at(&self, index: u64) -> f64 {
        (self.start_phase + (index as f64 * self.step_cycles.fract()).fract()).fract()
    }

    fn phase_step(&self, phase: f64, endpoint: f64) -> Option<PhaseStep> {
        let count = self.width - 2;
        let mut kick = [0.0; MAX_STATES];
        let mut scratch = [0.0; MAX_STATES];
        let before_wrap = 1.0 - phase;
        if self.step_cycles <= before_wrap {
            self.integrate(
                phase,
                self.step_cycles,
                &mut kick[..count],
                &mut scratch[..count],
            )?;
        } else {
            self.integrate(
                phase,
                before_wrap,
                &mut kick[..count],
                &mut scratch[..count],
            )?;
            let left = self.step_cycles - before_wrap;
            let periods = left.floor() as u64;
            for (bit, cycle) in self.cycles.iter().enumerate() {
                if periods & (1 << bit) != 0 {
                    for ((next, row), &added) in scratch
                        .iter_mut()
                        .zip(cycle.flow.chunks_exact(count))
                        .zip(&cycle.kick)
                    {
                        *next = dot(row, &kick[..count]) + added;
                    }
                    std::mem::swap(&mut kick, &mut scratch);
                }
            }
            self.integrate(0.0, left.fract(), &mut kick[..count], &mut scratch[..count])?;
        }
        kick.iter()
            .all(|value| value.is_finite())
            .then_some(PhaseStep {
                kick,
                sample: self.shape.value(endpoint),
            })
    }

    fn integrate(
        &self,
        mut phase: f64,
        mut duration: f64,
        kick: &mut [f64],
        scratch: &mut [f64],
    ) -> Option<()> {
        let count = kick.len();
        let mut start = 0.0;
        for segment in &self.segments {
            if duration <= 0.0 {
                break;
            }
            if phase < segment.end {
                let available = segment.end - phase;
                let span = duration.min(available);
                let fraction = span / self.step_cycles;
                let value = segment.slope.mul_add(phase - start, segment.value);
                let slope = segment.slope * self.step_cycles;
                if let Some(fractional) = self.fractional.as_ref().filter(|_| fraction < 1.0) {
                    fractional.apply(&self.generator, fraction, value, slope, kick);
                } else {
                    let generated;
                    let flow = if fraction >= 1.0 {
                        &self.full_step
                    } else {
                        generated = self.flow(span)?;
                        &generated
                    };
                    for (output, row) in scratch.iter_mut().zip(flow.chunks_exact(self.width)) {
                        *output = row[count + 1]
                            .mul_add(slope, row[count].mul_add(value, dot(&row[..count], kick)));
                    }
                    kick.copy_from_slice(scratch);
                }
                phase = segment.end;
                duration -= available;
            }
            start = segment.end;
        }
        Some(())
    }

    fn flow(&self, duration: f64) -> Option<Vec<f64>> {
        let fraction = duration / self.step_cycles;
        exponential(
            self.generator
                .iter()
                .map(|value| value * fraction)
                .collect(),
            self.width,
        )
        .map(|(flow, _)| flow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_pulse_composes_complete_cycles_with_current_dynamics() {
        let waveform = Piecewise::Pulse {
            duty: 0.35,
            edge: 0.0,
            bipolar: true,
        };
        let periods = 10_000;
        let duration = f64::from(periods) + 0.25;
        let mut source = AdaptivePeriodic::new(waveform, 1, 1.0, 0.6, duration).unwrap();
        // The first step starts at 0.6 and ends at 0.85. The second wraps
        // to 0.1 and uses a different frozen rate and drive.
        for (index, (decay, drive, leading, complete, tail, sample)) in [
            (0.75_f64, 2.0, 0.4, periods - 1, 0.85_f64, -1.0),
            (1.25, 3.0, 0.15, periods, 0.1, 1.0),
        ]
        .into_iter()
        .enumerate()
        {
            let propagate = |state, span, level| {
                let exponent: f64 = -decay * span / duration;
                exponent
                    .exp()
                    .mul_add(state, -exponent.exp_m1() * drive * level / decay)
            };
            let mut expected = propagate(0.0, leading, -1.0);
            for _ in 0..complete {
                expected = propagate(propagate(expected, 0.35, 1.0), 0.65, -1.0);
            }
            expected = propagate(expected, tail.min(0.35), 1.0);
            expected = propagate(expected, (tail - 0.35).max(0.0), -1.0);
            let mut forcing = [0.0];
            let actual = source
                .advance(0.0, index as u64, &[-decay], 1, &[drive], &mut forcing)
                .unwrap();
            assert_eq!(actual, sample);
            assert!(
                (forcing[0] - expected).abs() < 2e-11,
                "{} vs {expected}",
                forcing[0]
            );
        }
    }

    #[test]
    fn adaptive_pulse_integrates_across_edges_and_period_wrap() {
        let shape = Piecewise::Pulse {
            duty: 0.35,
            edge: 0.0,
            bipolar: true,
        };
        let mut source = AdaptivePeriodic::new(shape, 1, 1.0, 0.2, 0.7).unwrap();
        let response = |intervals: &[(f64, f64)]| {
            intervals
                .iter()
                .fold(0.0_f64, |initial, &(duration, level)| {
                    level + (initial - level) * (-duration / 0.7).exp()
                })
        };
        for (index, (intervals, endpoint)) in [
            (&[(0.15, 1.0), (0.55, -1.0)][..], -1.0),
            (&[(0.1, -1.0), (0.35, 1.0), (0.25, -1.0)][..], -1.0),
        ]
        .into_iter()
        .enumerate()
        {
            let mut forcing = [0.0];
            let sample = source
                .advance(0.0, index as u64, &[-1.0], 1, &[1.0], &mut forcing)
                .unwrap();
            assert_eq!(sample, endpoint);
            assert!((forcing[0] - response(intervals)).abs() < 1e-14);
        }
    }

    #[test]
    fn coupled_period_map_accumulates_ten_thousand_complete_cycles() {
        let duty = 0.25;
        let cycles = 10_000.0;
        let pulse = Piecewise::Pulse {
            duty,
            edge: 0.0,
            bipolar: false,
        };
        let mut forcing =
            Periodic::new(pulse, &[0.0, 1.0, 0.0, 0.0], &[0.0, 1.0], 1e6, 0.0, 0.01).unwrap();
        let mut integrated = [0.0; 2];
        assert_eq!(forcing.advance(0.0, 0, &mut integrated), Some(1.0));
        // The second coordinate integrates the pulse. The first integrates
        // its cumulative area and therefore distinguishes pulse placement.
        let twice = duty * (0.5 + 0.5 * (1.0 - duty) / cycles);
        assert!((integrated[0] - twice).abs() < 1e-13);
        assert!((integrated[1] - duty).abs() < 1e-13);
    }
}

impl Fractional {
    fn new(generator: &[f64], width: usize) -> Option<Self> {
        let norm = generator
            .chunks_exact(width)
            .map(|row| row.iter().map(|value| value.abs()).sum::<f64>())
            .fold(1.0_f64, f64::max);
        let levels = (256.0 * norm).log2().ceil() as i32;
        let resolution = 2.0_f64.powi(levels);
        let blocks = (1..=levels)
            .rev()
            .map(|power| {
                let scale = 2.0_f64.powi(-power);
                exponential(generator.iter().map(|value| value * scale).collect(), width)
                    .map(|(flow, _)| flow)
            })
            .collect::<Option<_>>()?;
        Some(Self { blocks, resolution })
    }

    fn apply(&self, generator: &[f64], fraction: f64, value: f64, slope: f64, kick: &mut [f64]) {
        let count = kick.len();
        let width = count + 2;
        let mut state = [0.0; MAX_STATES + 2];
        let mut scratch = [0.0; MAX_STATES + 2];
        state[..count].copy_from_slice(kick);
        state[count] = value;
        state[count + 1] = slope;
        // Apply the precomputed binary fractions, then finish the tiny
        // remainder with a vector Taylor series. No matrices are built here.
        let parts = fraction * self.resolution;
        let mask = parts as u32;
        for (bit, flow) in self.blocks.iter().enumerate().rev() {
            if mask & (1 << bit) == 0 {
                continue;
            }
            for (output, row) in scratch.iter_mut().zip(flow.chunks_exact(width)) {
                *output = dot(row, &state[..width]);
            }
            std::mem::swap(&mut scratch, &mut state);
        }
        let tail = parts.fract() / self.resolution;
        if tail != 0.0 {
            let mut term = state;
            // The operator norm of this remainder is at most 1/256.
            for degree in 1..=6 {
                let scale = tail / f64::from(degree);
                for (output, row) in scratch.iter_mut().zip(generator.chunks_exact(width)) {
                    *output = dot(row, &term[..width]) * scale;
                }
                for (value, &correction) in state[..count].iter_mut().zip(&scratch) {
                    *value += correction;
                }
                std::mem::swap(&mut scratch, &mut term);
            }
        }
        kick.copy_from_slice(&state[..count]);
    }
}

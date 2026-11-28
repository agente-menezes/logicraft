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
        if !(0.0 < step_cycles && step_cycles <= 1.0) {
            return None;
        }
        let width = count + 2;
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
        let mut phase = phase_at(index);
        let endpoint = phase_at(index + 1);
        let count = forcing.len();
        let mut remaining = self.step_cycles;
        let mut kick = [0.0; MAX_STATES];
        let mut next = [0.0; MAX_STATES];
        for _ in 0..2 {
            let mut start = 0.0;
            for segment in &self.segments {
                if remaining <= 0.0 {
                    break;
                }
                if phase < segment.end {
                    let available = segment.end - phase;
                    let fraction = remaining.min(available) / self.step_cycles;
                    for ((row, dynamics), &gain) in self
                        .generator
                        .chunks_exact_mut(self.width)
                        .zip(dynamics.chunks_exact(dynamics_width))
                        .zip(drive)
                    {
                        for (entry, &coefficient) in row[..count].iter_mut().zip(dynamics) {
                            *entry = coefficient * fraction;
                        }
                        row[count] = gain * fraction;
                    }
                    self.generator[count * self.width + count + 1] = fraction;
                    self.exponential.compute(&self.generator, self.width)?;
                    let value = segment.slope.mul_add(phase - start, segment.value);
                    let slope = segment.slope * self.step_cycles;
                    for (output, row) in next[..count]
                        .iter_mut()
                        .zip(self.exponential.flow.chunks_exact(self.width))
                    {
                        *output = row[count + 1].mul_add(
                            slope,
                            row[count].mul_add(value, dot(&row[..count], &kick[..count])),
                        );
                    }
                    std::mem::swap(&mut kick, &mut next);
                    phase = segment.end;
                    remaining -= available;
                }
                start = segment.end;
            }
            phase = 0.0;
        }
        for (value, added) in forcing.iter_mut().zip(kick) {
            *value += added;
            if !value.is_finite() {
                return None;
            }
        }
        Some(self.shape.value(endpoint))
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

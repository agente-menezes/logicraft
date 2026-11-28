use super::super::waveform::Piecewise;

pub(super) struct Periodic {
    shape: Piecewise,
    intervals: Vec<Interval>,
    decay_per_cycle: f64,
    cycle_loss: f64,
    cycle_integral: f64,
    whole_steps: bool,
    phase: Option<Start>,
}

struct Start {
    phase: f64,
    waveform: f64,
    integral_at_wrap: f64,
    cycle_integral: f64,
}

struct Interval {
    start: f64,
    end: f64,
    value: f64,
    slope: f64,
    prefix: f64,
}

impl Periodic {
    pub(super) fn new(shape: Piecewise, decay_per_cycle: f64, whole_steps: bool) -> Option<Self> {
        if !decay_per_cycle.is_finite() {
            return None;
        }
        let mut start = 0.0;
        let mut integral = 0.0;
        let intervals = shape
            .segments()
            .into_iter()
            .map(|segment| {
                let interval = Interval {
                    start,
                    end: segment.end,
                    value: segment.value,
                    slope: segment.slope,
                    prefix: integral,
                };
                integral =
                    interval.integrate(start, segment.end - start, decay_per_cycle, integral);
                start = segment.end;
                interval
            })
            .collect();
        let mut periodic = Self {
            shape,
            intervals,
            decay_per_cycle,
            cycle_loss: -(-decay_per_cycle).exp_m1(),
            cycle_integral: integral,
            whole_steps,
            phase: None,
        };
        if decay_per_cycle < 0.01 {
            periodic.cycle_integral = periodic.weakly_damped_cycle(0.0);
        }
        periodic.cycle_integral.is_finite().then_some(periodic)
    }

    pub(super) fn restart(&mut self) {
        self.phase = None;
    }

    /// Return the instantaneous waveform and its exponentially weighted
    /// integral from the beginning of the trajectory, in units of cycles.
    pub(super) fn sample(
        &mut self,
        start_phase: impl FnOnce() -> f64,
        elapsed: f64,
        decay_lost: f64,
    ) -> (f64, f64) {
        if self.phase.is_none() {
            let start_phase = start_phase();
            // rem_euclid can round a tiny negative phase to one.
            let start_phase = start_phase.min(1.0_f64.next_down());
            let integral_at_wrap = self.partial(start_phase, 1.0 - start_phase);
            let cycle_integral = if self.whole_steps {
                if self.decay_per_cycle < 0.01 {
                    self.weakly_damped_cycle(start_phase)
                } else {
                    (-self.decay_per_cycle * start_phase)
                        .exp()
                        .mul_add(integral_at_wrap, self.prefix(start_phase))
                }
            } else {
                0.0
            };
            self.phase = Some(Start {
                phase: start_phase,
                waveform: self.shape.value(start_phase),
                integral_at_wrap,
                cycle_integral,
            });
        }
        let start = self.phase.as_ref().unwrap();
        if self.whole_steps {
            let sum = if self.cycle_loss == 0.0 {
                elapsed
            } else {
                decay_lost / self.cycle_loss
            };
            return (start.waveform, start.cycle_integral * sum);
        }
        let mut wraps = elapsed.floor();
        let mut phase = start.phase + elapsed.fract();
        if phase >= 1.0 {
            phase -= 1.0;
            wraps += 1.0;
        }
        let integral = if wraps == 0.0 {
            self.partial(start.phase, elapsed)
        } else {
            // Compose all complete periods as one affine map.
            let cycles = wraps - 1.0;
            let (cycle_decay, sum) = if cycles == 0.0 || self.cycle_loss == 0.0 {
                (1.0, cycles)
            } else {
                let exponent = self.decay_per_cycle * cycles;
                let (decay, loss) = decay_and_loss(exponent);
                (decay, loss / self.cycle_loss)
            };
            let prior = self
                .cycle_integral
                .mul_add(sum, cycle_decay * start.integral_at_wrap);
            (-self.decay_per_cycle * phase)
                .exp()
                .mul_add(prior, self.prefix(phase))
        };
        (self.shape.value(phase), integral)
    }

    // Compute the small change from the analytic mean. Summing the weighted
    // segments directly could introduce a spurious DC input near zero damping.
    fn weakly_damped_cycle(&self, phase: f64) -> f64 {
        let mut correction = 0.0;
        for interval in &self.intervals {
            let first_start = interval.start.max(phase);
            let last_end = interval.end.min(phase);
            for (start, end, lag) in [
                (first_start, interval.end, 1.0 + phase - interval.end),
                (interval.start, last_end, phase - last_end),
            ] {
                if end > start {
                    let duration = end - start;
                    let (constant_loss, ramp_loss) =
                        weight_adjustments(self.decay_per_cycle * duration);
                    let lag_delta = (-self.decay_per_cycle * lag).exp_m1();
                    let value = interval
                        .slope
                        .mul_add(start - interval.start, interval.value);
                    let ramp = interval.slope * duration;
                    let local = ramp.mul_add(ramp_loss, value * constant_loss);
                    let difference =
                        (1.0 + lag_delta).mul_add(local, lag_delta * (value + 0.5 * ramp));
                    correction = duration.mul_add(difference, correction);
                }
            }
        }
        self.shape.mean() + correction
    }

    fn partial(&self, mut phase: f64, mut duration: f64) -> f64 {
        let mut integral = 0.0;
        for interval in &self.intervals {
            if duration <= 0.0 {
                break;
            }
            if phase >= interval.end {
                continue;
            }
            let available = interval.end - phase;
            integral = interval.integrate(
                phase,
                duration.min(available),
                self.decay_per_cycle,
                integral,
            );
            duration -= available;
            phase = interval.end;
        }
        integral
    }

    fn prefix(&self, phase: f64) -> f64 {
        let interval = self
            .intervals
            .iter()
            .find(|interval| phase < interval.end)
            .unwrap();
        interval.integrate(
            interval.start,
            phase - interval.start,
            self.decay_per_cycle,
            interval.prefix,
        )
    }
}

impl Interval {
    fn integrate(&self, start: f64, duration: f64, decay: f64, initial: f64) -> f64 {
        if duration == 0.0 {
            return initial;
        }
        let exponent = decay * duration;
        let (fraction, loss) = decay_and_loss(exponent);
        // Integrate the constant and ramp terms using their limiting series
        // for small steps, where subtraction would lose the ramp term.
        let (constant, ramp) = if exponent < 0.01 {
            let (constant_loss, ramp_loss) = weight_adjustments(exponent);
            (1.0 + constant_loss, 0.5 + ramp_loss)
        } else {
            let constant = loss / exponent;
            (constant, (1.0 - constant) / exponent)
        };
        let value = self.slope.mul_add(start - self.start, self.value);
        let area = (self.slope * duration).mul_add(ramp, value * constant);
        fraction.mul_add(initial, duration * area)
    }
}

fn decay_and_loss(exponent: f64) -> (f64, f64) {
    if exponent < 0.5 {
        let loss = -(-exponent).exp_m1();
        (1.0 - loss, loss)
    } else {
        let decay = (-exponent).exp();
        (decay, 1.0 - decay)
    }
}

fn weight_adjustments(z: f64) -> (f64, f64) {
    (
        -z * (0.5
            - z * (1.0 / 6.0
                - z * (1.0 / 24.0 - z * (1.0 / 120.0 - z * (1.0 / 720.0 - z / 5040.0))))),
        -z * (1.0 / 6.0
            - z * (1.0 / 24.0
                - z * (1.0 / 120.0 - z * (1.0 / 720.0 - z * (1.0 / 5040.0 - z / 40320.0))))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_decay_does_not_create_a_dc_offset_in_a_zero_mean_waveform() {
        let damping = 1e-16_f64;
        let elapsed = 1e12_f64;
        let loss = -(-damping * elapsed).exp_m1();
        let mut periodic = Periodic::new(Piecewise::Saw, damping, true).unwrap();
        let (voltage, integral) = periodic.sample(|| 0.0, elapsed, loss);
        assert_eq!(voltage, -1.0);
        // The sawtooth's mean is zero and its first weighted moment is 1/6.
        assert!((integral - loss / 6.0).abs() <= loss * f64::EPSILON);
    }

    #[test]
    fn phase_rounded_up_to_one_keeps_the_left_limit_at_a_wrap() {
        let shape = Piecewise::Pulse {
            duty: 0.5,
            edge: 0.0,
            bipolar: true,
        };
        let mut periodic = Periodic::new(shape, 0.0, true).unwrap();
        let (voltage, integral) =
            periodic.sample(|| (-f64::MIN_POSITIVE).rem_euclid(1.0), 2.0, 0.0);
        assert_eq!((voltage, integral), (-1.0, 0.0));
    }
}

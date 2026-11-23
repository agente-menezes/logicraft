use crate::circuit::{DEFAULT_SPEAKER_BUFFER_MS, Signal};
use crate::sim::Simulator;
use std::sync::atomic::{AtomicBool, AtomicI16, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const SAMPLE_RATE: f64 = 48_000.0;
const SAMPLE_PERIOD: f64 = 1.0 / SAMPLE_RATE;
const OUTPUT_GAIN: f32 = 0.20;
const HISTORY_FRAMES: usize = 30 * SAMPLE_RATE as usize;
const HISTORY_MARGIN: usize = 4_096;
const HISTORY_WRITE_BATCH: usize = 256;
pub const REFILL_INTERVAL: Duration = Duration::from_millis(4);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum AudioStatus {
    #[default]
    Idle,
    Playing,
    Unavailable,
}

struct PcmHistory {
    samples: Box<[AtomicI16]>,
    written: AtomicUsize,
}

impl Default for PcmHistory {
    fn default() -> Self {
        Self {
            samples: (0..HISTORY_FRAMES + HISTORY_MARGIN)
                .map(|_| AtomicI16::new(0))
                .collect(),
            written: AtomicUsize::new(0),
        }
    }
}

impl PcmHistory {
    fn extend(&self, data: &[f32]) {
        let mut start = self.written.load(Ordering::Relaxed);
        for block in data.chunks(HISTORY_WRITE_BATCH) {
            for (index, &sample) in block.iter().enumerate() {
                let pcm = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
                self.samples[(start + index) % self.samples.len()].store(pcm, Ordering::Relaxed);
            }
            start += block.len();
            self.written.store(start, Ordering::Release);
        }
    }

    fn snapshot(&self) -> Vec<i16> {
        for _ in 0..3 {
            let end = self.written.load(Ordering::Acquire);
            let start = end.saturating_sub(HISTORY_FRAMES);
            let samples = (start..end)
                .map(|i| self.samples[i % self.samples.len()].load(Ordering::Relaxed))
                .collect();
            if self.written.load(Ordering::Acquire) - start + HISTORY_WRITE_BATCH
                < self.samples.len()
            {
                return samples;
            }
        }
        Vec::new()
    }
}

#[derive(Default)]
pub struct AudioMonitor {
    generated: OnceLock<PcmHistory>,
    delivered: OnceLock<PcmHistory>,
    uses_device: AtomicBool,
    underflows: AtomicUsize,
    dropped: AtomicUsize,
}

impl AudioMonitor {
    pub fn has_audio(&self) -> bool {
        self.generated
            .get()
            .is_some_and(|history| history.written.load(Ordering::Acquire) > 0)
    }

    pub fn recent_wav(&self) -> Option<Vec<u8>> {
        let history = if self.uses_device.load(Ordering::Acquire) {
            self.delivered.get()
        } else {
            self.generated.get()
        }?;
        let samples = history.snapshot();
        (!samples.is_empty()).then(|| wav(&samples))
    }

    #[cfg(test)]
    pub fn capture_diagnostics(&self, folder: &std::path::Path) {
        for (name, history) in [
            ("generated.wav", &self.generated),
            ("played.wav", &self.delivered),
        ] {
            let samples = history.get().unwrap().snapshot();
            assert!(!samples.is_empty());
            std::fs::write(folder.join(name), wav(&samples)).unwrap();
        }
        eprintln!(
            "device={} underruns={} discarded_samples={}",
            self.uses_device.load(Ordering::Acquire),
            self.underflows.load(Ordering::Relaxed),
            self.dropped.load(Ordering::Relaxed)
        );
    }
}

fn wav(samples: &[i16]) -> Vec<u8> {
    let size = (samples.len() * 2) as u32;
    let mut file = Vec::with_capacity(size as usize + 44);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(size + 36).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes()); // PCM
    file.extend_from_slice(&1u16.to_le_bytes()); // Mono
    file.extend_from_slice(&(SAMPLE_RATE as u32).to_le_bytes());
    file.extend_from_slice(&(SAMPLE_RATE as u32 * 2).to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&size.to_le_bytes());
    for &sample in samples {
        file.extend_from_slice(&sample.to_le_bytes());
    }
    file
}

#[derive(Default)]
struct PwmDac {
    time: f64,
    next_sample: f64,
    level: f32,
    integral: f64,
    low_a: f32,
    low_b: f32,
    dc: f32,
}

impl PwmDac {
    fn reset(&mut self, time: f64, level: f32) {
        *self = Self {
            time,
            next_sample: time + SAMPLE_PERIOD,
            level,
            low_a: level,
            low_b: level,
            dc: level,
            ..Self::default()
        };
    }

    fn render_to(&mut self, end: f64, output: &mut Vec<f32>) {
        if end <= self.time {
            return;
        }
        if end - self.time > 0.1 {
            // After a stall, resume at the current level instead of queuing stale sound.
            output.clear();
            self.reset(end, self.level);
            return;
        }
        while self.next_sample <= end {
            self.integral += (self.next_sample - self.time) * f64::from(self.level);
            // Integrate the fraction of the sample occupied by each logic level.
            // The two low-pass stages suppress the PWM carrier. AC coupling
            // prevents a constant high or low from producing a steady output.
            let amplitude = (self.integral / SAMPLE_PERIOD) as f32;
            self.low_a += 0.48 * (amplitude - self.low_a);
            self.low_b += 0.48 * (self.low_a - self.low_b);
            self.dc += 0.0026 * (self.low_b - self.dc);
            output.push(((self.low_b - self.dc) * OUTPUT_GAIN).clamp(-OUTPUT_GAIN, OUTPUT_GAIN));
            self.integral = 0.0;
            self.time = self.next_sample;
            self.next_sample += SAMPLE_PERIOD;
        }
        self.integral += (end - self.time) * f64::from(self.level);
        self.time = end;
    }
}

// Only the simulator produces samples. Only the audio callback advances the read cursor.
const PLAYBACK_CAPACITY: usize = 16_384;

struct PlaybackBuffer {
    queue: Box<[AtomicU32]>,
    head: AtomicUsize,
    tail: AtomicUsize,
    reset_to: AtomicUsize,
    generation: AtomicUsize,
    target: AtomicUsize,
}

impl Default for PlaybackBuffer {
    fn default() -> Self {
        Self {
            queue: (0..PLAYBACK_CAPACITY).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            reset_to: AtomicUsize::new(0),
            generation: AtomicUsize::new(0),
            target: AtomicUsize::new(0),
        }
    }
}

#[cfg(any(test, target_os = "macos"))]
#[derive(Default)]
struct PlaybackCursor {
    ready: bool,
    last: f32,
    generation: usize,
}

impl PlaybackBuffer {
    fn reset(&self, target: usize) {
        self.target.store(target, Ordering::Relaxed);
        self.reset_to
            .store(self.tail.load(Ordering::Relaxed), Ordering::Release);
        self.generation.fetch_add(1, Ordering::Release);
    }

    fn push(&self, pending: &[f32]) -> usize {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        let keep = pending.len().min(PLAYBACK_CAPACITY - (tail - head));
        for (index, sample) in pending[..keep].iter().enumerate() {
            self.queue[(tail + index) % PLAYBACK_CAPACITY]
                .store(sample.to_bits(), Ordering::Relaxed);
        }
        self.tail.store(tail + keep, Ordering::Release);
        pending.len() - keep
    }

    #[cfg(any(test, target_os = "macos"))]
    fn read(&self, output: &mut [f32], reader: &mut PlaybackCursor) -> bool {
        let mut head = self.head.load(Ordering::Relaxed);
        let generation = self.generation.load(Ordering::Acquire);
        if generation != reader.generation {
            head = head.max(self.reset_to.load(Ordering::Acquire));
            reader.generation = generation;
            reader.ready = false;
        }
        let available = self.tail.load(Ordering::Acquire) - head;
        let underflow = reader.ready && available < output.len();
        if underflow {
            reader.ready = false;
        }
        let starting = !reader.ready;
        if available >= self.target.load(Ordering::Relaxed).max(output.len()) {
            reader.ready = true;
        }
        if reader.ready {
            for (index, slot) in output.iter_mut().enumerate() {
                let sample = f32::from_bits(
                    self.queue[(head + index) % PLAYBACK_CAPACITY].load(Ordering::Relaxed),
                );
                *slot = if starting {
                    sample * ((index + 1) as f32 / 64.0).min(1.0)
                } else {
                    sample
                };
            }
            head += output.len();
        } else {
            fade_to_silence(output, reader.last);
        }
        self.head.store(head, Ordering::Release);
        reader.last = output.last().copied().unwrap_or_default();
        underflow
    }
}

#[cfg(any(test, target_os = "macos"))]
fn fade_to_silence(output: &mut [f32], last: f32) {
    for (index, slot) in output.iter_mut().enumerate() {
        *slot = last * (1.0 - (index as f32 / 64.0).min(1.0));
    }
}

type Samples = Arc<PlaybackBuffer>;

#[derive(Default)]
pub struct SpeakerOutput {
    taps: Vec<(usize, f32, u16)>,
    dac: PwmDac,
    pending: Vec<f32>,
    samples: Samples,
    device: Option<Result<host::Output, ()>>,
    monitor: Arc<AudioMonitor>,
}

impl SpeakerOutput {
    pub fn with_monitor(monitor: Arc<AudioMonitor>) -> Self {
        Self {
            monitor,
            ..Self::default()
        }
    }

    pub fn configure(&mut self, sim: &Simulator, now: f64) {
        self.taps = sim.speaker_taps();
        if self.taps.is_empty() {
            self.device = None;
        } else if self.device.is_none() {
            self.monitor.generated.get_or_init(PcmHistory::default);
            self.monitor.delivered.get_or_init(PcmHistory::default);
            self.device = Some(host::Output::open(
                Arc::clone(&self.samples),
                Arc::clone(&self.monitor),
            ));
            if self.available() {
                self.monitor.uses_device.store(true, Ordering::Release);
            }
        }
        self.restart(sim, now);
    }

    pub fn status(&self, running: bool) -> AudioStatus {
        match self.device {
            Some(Err(())) => AudioStatus::Unavailable,
            Some(Ok(_)) if running => AudioStatus::Playing,
            _ => AudioStatus::Idle,
        }
    }

    pub fn available(&self) -> bool {
        matches!(self.device, Some(Ok(_)))
    }

    pub fn producing(&self) -> bool {
        !self.taps.is_empty()
    }

    pub fn restart(&mut self, sim: &Simulator, now: f64) {
        self.pending.clear();
        let buffer_ms = self
            .taps
            .iter()
            .map(|&(_, _, ms)| ms)
            .max()
            .unwrap_or(DEFAULT_SPEAKER_BUFFER_MS);
        self.samples.reset(usize::from(buffer_ms) * 48);
        self.dac.reset(now, self.level(sim));
    }

    pub fn render_to(&mut self, now: f64) {
        if self.dac.time < now && self.producing() {
            self.dac.render_to(now, &mut self.pending);
        }
    }

    pub fn update_level(&mut self, sim: &Simulator) {
        self.dac.level = self.level(sim);
    }

    pub fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        if let Some(history) = self.monitor.generated.get() {
            history.extend(&self.pending);
        }
        if self.available() {
            let dropped = self.samples.push(&self.pending);
            self.monitor.dropped.fetch_add(dropped, Ordering::Relaxed);
        }
        self.pending.clear();
    }

    fn level(&self, sim: &Simulator) -> f32 {
        let level: f32 = self
            .taps
            .iter()
            .map(|&(net, gain, _)| match sim.speaker_signal(net) {
                Signal::Bits(1, 1) => gain,
                Signal::Bits(0, 1) => -gain,
                _ => 0.0,
            })
            .sum();
        level / self.taps.len().max(1) as f32
    }
}

#[cfg(target_os = "macos")]
mod host {
    use super::{AudioMonitor, PlaybackCursor, SAMPLE_RATE, Samples};
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    const BYTES_PER_BUFFER: u32 = 256 * size_of::<f32>() as u32;

    type Queue = *mut c_void;
    type Status = i32;
    #[repr(C)]
    struct Format {
        rate: f64,
        id: u32,
        flags: u32,
        bytes_per_packet: u32,
        frames_per_packet: u32,
        bytes_per_frame: u32,
        channels: u32,
        bits_per_channel: u32,
        reserved: u32,
    }

    #[repr(C)]
    struct Buffer {
        capacity: u32,
        data: *mut c_void,
        size: u32,
        user_data: *mut c_void,
        packet_capacity: u32,
        packets: *mut c_void,
        packet_count: u32,
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn AudioQueueNewOutput(
            format: *const Format,
            callback: unsafe extern "C" fn(*mut c_void, Queue, *mut Buffer),
            user_data: *mut c_void,
            run_loop: *const c_void,
            run_loop_mode: *const c_void,
            flags: u32,
            queue: *mut Queue,
        ) -> Status;
        fn AudioQueueAllocateBuffer(queue: Queue, size: u32, buffer: *mut *mut Buffer) -> Status;
        fn AudioQueueEnqueueBuffer(
            queue: Queue,
            buffer: *mut Buffer,
            count: u32,
            packets: *const c_void,
        ) -> Status;
        fn AudioQueueStart(queue: Queue, start: *const c_void) -> Status;
        fn AudioQueueDispose(queue: Queue, immediate: u8) -> Status;
    }

    struct CallbackState {
        samples: Samples,
        monitor: Arc<AudioMonitor>,
        cursor: Mutex<PlaybackCursor>,
        #[cfg(test)]
        played: std::sync::atomic::AtomicUsize,
    }

    pub struct Output {
        queue: Queue,
        state: *mut CallbackState,
    }

    impl Output {
        pub fn open(samples: Samples, monitor: Arc<AudioMonitor>) -> Result<Self, ()> {
            let format = Format {
                rate: SAMPLE_RATE,
                id: u32::from_be_bytes(*b"lpcm"),
                flags: (1 << 0) | (1 << 3), // Native-endian packed floating point
                bytes_per_packet: 4,
                frames_per_packet: 1,
                bytes_per_frame: 4,
                channels: 1,
                bits_per_channel: 32,
                reserved: 0,
            };
            let mut queue = null_mut();
            let state = Box::into_raw(Box::new(CallbackState {
                samples,
                monitor,
                cursor: Mutex::default(),
                #[cfg(test)]
                played: std::sync::atomic::AtomicUsize::new(0),
            }));
            // A null run loop lets AudioQueue invoke the callback on its own thread.
            if unsafe {
                AudioQueueNewOutput(&format, refill, state.cast(), null(), null(), 0, &mut queue)
            } != 0
            {
                unsafe { drop(Box::from_raw(state)) };
                return Err(());
            }
            let stream = Self { queue, state };
            for _ in 0..3 {
                let mut buffer = null_mut();
                if unsafe { AudioQueueAllocateBuffer(queue, BYTES_PER_BUFFER, &mut buffer) } != 0
                    || unsafe { fill(state, queue, buffer) } != 0
                {
                    return Err(());
                }
            }
            if unsafe { AudioQueueStart(queue, null()) } != 0 {
                return Err(());
            }
            Ok(stream)
        }
    }

    impl Drop for Output {
        fn drop(&mut self) {
            // Synchronous disposal outlives any callbacks using the boxed state.
            if unsafe { AudioQueueDispose(self.queue, 1) } == 0 {
                unsafe { drop(Box::from_raw(self.state)) };
            }
        }
    }

    unsafe extern "C" fn refill(context: *mut c_void, queue: Queue, buffer: *mut Buffer) {
        unsafe { fill(context.cast(), queue, buffer) };
    }

    unsafe fn fill(state: *mut CallbackState, queue: Queue, buffer: *mut Buffer) -> Status {
        // AudioQueue owns both the buffer and its aligned storage until we reenqueue it.
        let buffer_ref = unsafe { &mut *buffer };
        let frames = buffer_ref.capacity as usize / size_of::<f32>();
        let data = unsafe { std::slice::from_raw_parts_mut(buffer_ref.data.cast::<f32>(), frames) };
        let state = unsafe { &*state };
        // This cursor is used only by the host callback. The simulation worker never
        // acquires its lock, and publishes audio with a separate single-producer ring.
        {
            let mut cursor = state.cursor.lock().unwrap();
            if state.samples.read(data, &mut cursor) {
                state.monitor.underflows.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(history) = state.monitor.delivered.get() {
                history.extend(data);
            }
            #[cfg(test)]
            if cursor.ready {
                state.played.fetch_add(1, Ordering::Relaxed);
            }
        }
        buffer_ref.size = (frames * size_of::<f32>()) as u32;
        unsafe { AudioQueueEnqueueBuffer(queue, buffer, 0, null()) }
    }

    #[test]
    fn host_audio_queue_consumes_samples_on_the_default_output() {
        if std::env::var_os("LOGICRAFT_AUDIO_DEVICE_CHECK").is_none() {
            return;
        }
        let samples = Samples::default();
        let output =
            Output::open(samples.clone(), Arc::default()).expect("open default audio output");
        samples.push(&[0.0; 2_048]);
        let start = std::time::Instant::now();
        while unsafe {
            (*output.state)
                .played
                .load(std::sync::atomic::Ordering::Relaxed)
        } == 0
        {
            assert!(
                start.elapsed().as_secs_f64() < 2.0,
                "audio callback did not consume PCM"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod host {
    pub struct Output;

    impl Output {
        pub fn open(_: super::Samples, _: std::sync::Arc<super::AudioMonitor>) -> Result<Self, ()> {
            Err(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waveform(hz: f64, duty: f64) -> Vec<f32> {
        let mut dac = PwmDac::default();
        dac.reset(0.0, -1.0);
        let mut result = Vec::new();
        for cycle in 0..(hz / 4.0) as usize {
            dac.render_to((cycle as f64 + 1.0 - duty) / hz, &mut result);
            dac.level = 1.0;
            dac.render_to((cycle as f64 + 1.0) / hz, &mut result);
            dac.level = -1.0;
        }
        result
    }

    #[test]
    fn playback_reset_discards_old_audio_and_reprimes_with_new_samples() {
        let buffer = PlaybackBuffer::default();
        let mut cursor = PlaybackCursor::default();
        let mut output = [0.0; 256];
        assert_eq!(buffer.push(&[0.1; 4_096]), 0);
        assert!(!buffer.read(&mut output, &mut cursor));
        assert_eq!(output[100], 0.1);

        buffer.reset(512);
        assert_eq!(buffer.push(&[0.2; 256]), 0);
        assert!(!buffer.read(&mut output, &mut cursor));
        assert!(!cursor.ready);
        assert_eq!(output[100], 0.0);
        assert_eq!(buffer.push(&[0.2; 256]), 0);
        assert!(!buffer.read(&mut output, &mut cursor));
        assert_eq!(output[100], 0.2);
    }

    #[test]
    fn telephone_pwm_reconstructs_both_dtmf_frequencies_through_the_speaker_dac() {
        let mut tone = crate::keypad::Tone::default();
        tone.select(Some(11), 0.0);
        let mut dac = PwmDac::default();
        dac.reset(0.0, -1.0);
        let mut samples = Vec::new();
        while let Some(edge) = tone.deadline().filter(|&edge| edge < 0.16) {
            dac.render_to(edge, &mut samples);
            dac.level = if tone.tick(edge) { 1.0 } else { -1.0 };
        }
        let signal = &samples[2_400..];
        let power_at = |frequency: f64| {
            let (sine, cosine) =
                signal
                    .iter()
                    .enumerate()
                    .fold((0.0, 0.0), |(sine, cosine), (i, &sample)| {
                        let phase = std::f64::consts::TAU * i as f64 * frequency / SAMPLE_RATE;
                        let (sin, cos) = phase.sin_cos();
                        (
                            sine + f64::from(sample) * sin,
                            cosine + f64::from(sample) * cos,
                        )
                    });
            sine * sine + cosine * cosine
        };
        let interference = power_at(770.0).max(power_at(1336.0));
        for frequency in [941.0, 1477.0] {
            let power = power_at(frequency);
            assert!(power > 100.0 && power > interference * 20.0);
        }
    }

    #[test]
    fn buffered_556_hz_audio_tolerates_bursty_production_and_reprimes_after_underflow() {
        let tone = waveform(556.0, 0.5);
        let buffer = PlaybackBuffer::default();
        buffer.reset(2_880);
        let mut reader = PlaybackCursor::default();
        let mut output = [0.0; 256];
        let mut produced = 0;
        let mut started = false;
        for cursor in (0..tone.len()).step_by(256) {
            if cursor % 1_024 == 0 {
                assert_eq!(buffer.push(&tone[produced..cursor]), 0);
                produced = cursor;
            }
            buffer.read(&mut output, &mut reader);
            if started {
                assert!(reader.ready);
                assert!(output.iter().any(|sample| sample.abs() > 0.01));
            }
            started |= reader.ready;
        }
        assert!(started);
        while reader.ready {
            reader.last = 0.1;
            buffer.read(&mut output, &mut reader);
        }
        assert_eq!(output[0], 0.1);
        assert_eq!(output[64], 0.0);
        assert_eq!(buffer.push(&[0.1; 2_880]), 0);
        buffer.read(&mut output, &mut reader);
        assert!(reader.ready);
        assert!(output[0] < output[64]);
    }

    #[test]
    fn dac_keeps_audible_pitch_and_filters_dc_and_high_carriers() {
        let audio = waveform(440.0, 0.25);
        assert!((audio.len() as isize - 12_000).abs() <= 1);
        let audible = &audio[2400..];
        let crossings = audible
            .windows(2)
            .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
            .count();
        assert!((86..=89).contains(&crossings));
        assert!(audio.iter().any(|&sample| sample.abs() > 0.05));
        assert!(audio.iter().all(|&sample| sample.abs() <= OUTPUT_GAIN));

        let mut dc = PwmDac::default();
        dc.reset(0.0, 1.0);
        let mut constant = Vec::new();
        dc.render_to(0.05, &mut constant);
        assert!(constant.iter().all(|sample| sample.abs() < 1e-6));
        let carrier = waveform(24_000.0, 0.25);
        let power = |samples: &[f32]| {
            samples.iter().map(|value| value * value).sum::<f32>() / samples.len() as f32
        };
        assert!(power(&carrier[2400..]) < power(audible) * 0.1);
    }
}

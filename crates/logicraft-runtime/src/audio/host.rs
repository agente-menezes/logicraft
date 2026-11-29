use super::{AudioMonitor, PcmHistory, PlaybackCursor, PlaybackMode, SAMPLE_RATE, Samples};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const BLOCK_FRAMES: usize = 256;

pub(super) struct Output {
    _stream: cpal::Stream,
    failed: Arc<AtomicBool>,
}

impl Output {
    pub(super) fn open(samples: Samples, monitor: Arc<AudioMonitor>) -> Result<Self, ()> {
        let device = cpal::default_host().default_output_device().ok_or(())?;
        let supported = device.default_output_config().map_err(|_| ())?;
        let config = supported.config();
        if config.channels == 0 || config.sample_rate == 0 {
            return Err(());
        }
        let delivered = Arc::new(PcmHistory::new(config.sample_rate));
        let failed = Arc::new(AtomicBool::new(false));
        let mut renderer = Renderer::new(samples, config.sample_rate);
        let channels = usize::from(config.channels);
        macro_rules! stream {
            ($sample:ty) => {{
                let delivered = Arc::clone(&delivered);
                let callback_monitor = Arc::clone(&monitor);
                let failed = Arc::clone(&failed);
                let error_monitor = Arc::clone(&monitor);
                device.build_output_stream(
                    config,
                    move |data: &mut [$sample], _| {
                        renderer.fill(data, channels, &callback_monitor, &delivered);
                    },
                    move |error| match error.kind() {
                        ErrorKind::Xrun => {
                            error_monitor.underflows.fetch_add(1, Ordering::Relaxed);
                        }
                        ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
                        _ => failed.store(true, Ordering::Relaxed),
                    },
                    None,
                )
            }};
        }
        let stream = match supported.sample_format() {
            SampleFormat::F32 => stream!(f32),
            SampleFormat::F64 => stream!(f64),
            SampleFormat::I8 => stream!(i8),
            SampleFormat::I16 => stream!(i16),
            SampleFormat::I24 => stream!(cpal::I24),
            SampleFormat::I32 => stream!(i32),
            SampleFormat::I64 => stream!(i64),
            SampleFormat::U8 => stream!(u8),
            SampleFormat::U16 => stream!(u16),
            SampleFormat::U24 => stream!(cpal::U24),
            SampleFormat::U32 => stream!(u32),
            SampleFormat::U64 => stream!(u64),
            _ => return Err(()),
        }
        .map_err(|_| ())?;
        stream.play().map_err(|_| ())?;
        *monitor.delivered.lock().unwrap() = Some(delivered);
        Ok(Self {
            _stream: stream,
            failed,
        })
    }

    pub(super) fn available(&self) -> bool {
        !self.failed.load(Ordering::Relaxed)
    }
}

struct Renderer {
    samples: Samples,
    cursor: PlaybackCursor,
    converter: Option<RateConverter>,
}

impl Renderer {
    fn new(samples: Samples, rate: u32) -> Self {
        Self {
            samples,
            cursor: PlaybackCursor::default(),
            converter: (rate != SAMPLE_RATE).then(|| RateConverter::new(rate)),
        }
    }

    fn fill<T: SizedSample + FromSample<f32>>(
        &mut self,
        output: &mut [T],
        channels: usize,
        monitor: &AudioMonitor,
        delivered: &PcmHistory,
    ) where
        f32: FromSample<T>,
    {
        let mut mono = [0.0; BLOCK_FRAMES];
        for block in output.chunks_mut(BLOCK_FRAMES * channels) {
            let mono = &mut mono[..block.len() / channels];
            if mono.is_empty() {
                block.fill(T::EQUILIBRIUM);
                continue;
            }
            let mut read = |source: &mut [f32]| {
                if self.samples.read(source, &mut self.cursor) {
                    monitor.underflows.fetch_add(1, Ordering::Relaxed);
                }
                if matches!(self.cursor.mode, PlaybackMode::Oscillator(_)) {
                    monitor
                        .oscillator_frames
                        .fetch_add(source.len(), Ordering::Release);
                }
            };
            if let Some(converter) = &mut self.converter {
                converter.render(mono, read);
            } else {
                read(mono);
            }
            let mut frames = block.chunks_exact_mut(channels);
            for (frame, sample) in frames.by_ref().zip(mono.iter_mut()) {
                let encoded = T::from_sample(*sample);
                frame.fill(encoded);
                *sample = f32::from_sample(encoded);
            }
            frames.into_remainder().fill(T::EQUILIBRIUM);
            delivered.extend(mono);
        }
    }
}

/// Interpolate at the device rate with one source frame of delay. Integer
/// phase keeps the sample count consistent across arbitrary callback sizes.
struct RateConverter {
    rate: usize,
    phase: usize,
    advance: usize,
    previous: f32,
    current: f32,
    source: Vec<f32>,
}

impl RateConverter {
    fn new(rate: u32) -> Self {
        let rate = rate as usize;
        Self {
            rate,
            phase: 0,
            advance: 1,
            previous: 0.0,
            current: 0.0,
            source: vec![0.0; 1 + (BLOCK_FRAMES * SAMPLE_RATE as usize).div_ceil(rate)],
        }
    }

    fn render(&mut self, output: &mut [f32], read: impl FnOnce(&mut [f32])) {
        let needed =
            self.advance + (self.phase + (output.len() - 1) * SAMPLE_RATE as usize) / self.rate;
        let source = &mut self.source[..needed];
        if !source.is_empty() {
            read(source);
        }
        let mut next = 0;
        for sample in output {
            for &value in &source[next..next + self.advance] {
                self.previous = self.current;
                self.current = value;
            }
            next += self.advance;
            let fraction = self.phase as f32 / self.rate as f32;
            *sample = self.previous + (self.current - self.previous) * fraction;
            self.phase += SAMPLE_RATE as usize;
            self.advance = self.phase / self.rate;
            self.phase %= self.rate;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_conversion_preserves_time_across_callback_boundaries() {
        for rate in [8_000, 44_100, 96_000, 192_000] {
            let mut converter = RateConverter::new(rate);
            let mut source_index = 0;
            let mut output = vec![0.0; 1000];
            for block in output.chunks_mut(37) {
                converter.render(block, |source| {
                    for value in source {
                        *value = source_index as f32;
                        source_index += 1;
                    }
                });
            }
            for (index, sample) in output.into_iter().enumerate() {
                let expected = (index as f32 * SAMPLE_RATE as f32 / rate as f32 - 1.0).max(0.0);
                assert!((sample - expected).abs() < 0.001);
            }
            assert_eq!(source_index, 1 + 999 * SAMPLE_RATE as usize / rate as usize);
        }
    }

    #[test]
    fn renderer_delivers_pcm_to_both_channels_and_captures_it_at_the_device_rate() {
        let rate = 44_100;
        let monitor = AudioMonitor::default();
        let delivered = Arc::new(PcmHistory::new(rate));
        *monitor.delivered.lock().unwrap() = Some(Arc::clone(&delivered));
        let samples = Samples::default();
        samples.push(&[0.25; 512]);

        let mut renderer = Renderer::new(samples, rate);
        let mut output = [0_i16; 600];
        renderer.fill(&mut output, 2, &monitor, &delivered);
        assert!(
            output
                .as_chunks::<2>()
                .0
                .iter()
                .all(|[left, right]| left == right)
        );
        assert_eq!(output[599], i16::from_sample(0.25_f32));
        assert_eq!(delivered.snapshot().len(), 300);
        let wav = monitor.recent_wav().unwrap();
        assert_eq!(&wav[24..28], &rate.to_le_bytes());
    }

    #[test]
    fn host_stream_consumes_samples_on_the_default_output() {
        if std::env::var_os("LOGICRAFT_AUDIO_DEVICE_CHECK").is_none() {
            return;
        }
        let samples = Samples::default();
        let monitor = Arc::new(AudioMonitor::default());
        let output = Output::open(Arc::clone(&samples), Arc::clone(&monitor))
            .expect("open default audio output");
        samples.push(&[0.125; 2048]);
        let history = monitor.delivered.lock().unwrap().clone().unwrap();
        let start = std::time::Instant::now();
        while !history.snapshot().iter().any(|&sample| sample > 1000) {
            assert!(output.available());
            assert!(
                start.elapsed().as_secs_f64() < 2.0,
                "audio callback did not consume PCM"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

//! Por dónde suena. En Linux, la herramienta de sonido del sistema (PipeWire, PulseAudio o ALSA); en
//! Windows y macOS, la salida predeterminada con `cpal`. Adaptado de `iuredesk-audio`.

/// Salida abierta. Quien escribe lleva el ritmo: nunca se adelanta más de una fracción de segundo.
pub(crate) trait Sink {
    /// `false` si dejó de funcionar.
    fn write(&mut self, samples: &[i16]) -> bool;
    /// Tira lo que aún no suena, si se puede.
    fn quiet(&mut self);
}

#[cfg(target_os = "linux")]
pub(crate) use process::open;

#[cfg(not(target_os = "linux"))]
pub(crate) use device::open;

#[cfg(target_os = "linux")]
mod process {
    use std::io::Write;
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::time::Duration;

    use super::Sink;

    /// Si la herramienta muere en este tiempo (sin servidor de sonido), se prueba la siguiente.
    const SETTLE: Duration = Duration::from_millis(120);

    fn candidates(rate: u32, channels: u16) -> [(&'static str, Vec<String>); 3] {
        let (r, c) = (rate.to_string(), channels.to_string());
        let v = |a: &[&str]| a.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        [
            (
                "pw-cat",
                v(&[
                    "--playback",
                    "--raw",
                    "--latency",
                    "60ms",
                    "--format",
                    "s16",
                    "--rate",
                    &r,
                    "--channels",
                    &c,
                    "-",
                ]),
            ),
            (
                "pacat",
                v(&[
                    "--playback",
                    "--format=s16le",
                    "--latency-msec=60",
                    "--client-name=IureFiles",
                    &format!("--rate={r}"),
                    &format!("--channels={c}"),
                ]),
            ),
            ("aplay", v(&["-q", "-t", "raw", "-f", "S16_LE", "-r", &r, "-c", &c, "-"])),
        ]
    }

    struct Tool {
        child: Child,
        stdin: ChildStdin,
    }

    pub(crate) fn open(rate: u32, channels: u16) -> Option<Box<dyn Sink>> {
        for (program, args) in candidates(rate, channels) {
            let spawned = Command::new(program)
                .args(&args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            let Ok(mut child) = spawned else { continue };
            std::thread::sleep(SETTLE);
            match (child.try_wait(), child.stdin.take()) {
                (Ok(None), Some(stdin)) => return Some(Box::new(Tool { child, stdin })),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
        None
    }

    impl Sink for Tool {
        fn write(&mut self, samples: &[i16]) -> bool {
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            self.stdin.write_all(&bytes).is_ok()
        }

        fn quiet(&mut self) {}
    }

    impl Drop for Tool {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod device {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, PoisonError};

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};

    use super::Sink;
    use crate::resample::Resampler;

    type Queue = Arc<Mutex<VecDeque<f32>>>;

    struct Card {
        _stream: cpal::Stream,
        queue: Queue,
        resampler: Resampler,
    }

    pub(crate) fn open(rate: u32, channels: u16) -> Option<Box<dyn Sink>> {
        let device = cpal::default_host().default_output_device()?;
        let supported = device.default_output_config().ok()?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.config();
        let queue = Queue::default();
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, &config, &queue),
            SampleFormat::I16 => build::<i16>(&device, &config, &queue),
            SampleFormat::U16 => build::<u16>(&device, &config, &queue),
            SampleFormat::I32 => build::<i32>(&device, &config, &queue),
            _ => None,
        }?;
        stream.play().ok()?;
        let resampler = Resampler::new(rate, channels, config.sample_rate, config.channels);
        Some(Box::new(Card { _stream: stream, queue, resampler }))
    }

    fn build<T: SizedSample + FromSample<f32>>(
        device: &cpal::Device,
        config: &StreamConfig,
        queue: &Queue,
    ) -> Option<cpal::Stream> {
        let q = Arc::clone(queue);
        let fill = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            // Nunca se detiene el hilo de la tarjeta: si la cola está ocupada, silencio.
            let mut guard = q.try_lock().ok();
            for s in data.iter_mut() {
                *s = T::from_sample(guard.as_mut().and_then(|g| g.pop_front()).unwrap_or(0.0));
            }
        };
        device.build_output_stream::<T, _, _>(*config, fill, |_| {}, None).ok()
    }

    impl Sink for Card {
        fn write(&mut self, samples: &[i16]) -> bool {
            let out = self.resampler.process(samples);
            self.queue.lock().unwrap_or_else(PoisonError::into_inner).extend(out);
            true
        }

        fn quiet(&mut self) {
            self.queue.lock().unwrap_or_else(PoisonError::into_inner).clear();
        }
    }
}

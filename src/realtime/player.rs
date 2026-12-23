//! Output for server PCM16 mono at 24 kHz. Only start CPAL on the first
//! audio packet. A missing packet yields silence, never repeated audio.
use super::*;
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    SampleFormat, StreamConfig,
};
use std::{collections::VecDeque, sync::Mutex, thread, time::Instant};
const RATE: usize = 24000;
#[derive(Default)]
struct Queue {
    samples: VecDeque<i16>,
    phase: usize,
    end: bool,
    drained: bool,
}
impl Queue {
    fn render<T: cpal::Sample + cpal::FromSample<f32> + Copy>(
        &mut self,
        out: &mut [T],
        channels: usize,
        rate: usize,
        volume: f32,
    ) {
        for frame in out.chunks_exact_mut(channels) {
            if let Some(&sample) = self.samples.front() {
                frame.fill(T::from_sample(f32::from(sample) * volume));
                self.phase += RATE;
                while self.phase >= rate {
                    self.samples.pop_front();
                    self.phase -= rate;
                }
            } else {
                frame.fill(T::from_sample(0.0));
                self.drained = self.end;
            }
        }
    }
}

pub(super) struct Player {
    queue: Arc<Mutex<Queue>>,
    worker: tokio::task::JoinHandle<Result<()>>,
    stop: Arc<AtomicBool>,
}
impl Player {
    pub fn start(stop: Arc<AtomicBool>, volume: u16) -> Self {
        let queue = Arc::new(Mutex::new(Queue::default()));
        let worker = tokio::task::spawn_blocking({
            let stop = stop.clone();
            let queue = queue.clone();
            move || output(queue, stop, f32::from(volume.min(100)) / (100. * 32768.))
        });
        Self {
            queue,
            worker,
            stop,
        }
    }
    pub fn append(&mut self, data: &str) -> Result<()> {
        let bytes = STANDARD.decode(data).context("Повреждён звук Live")?;
        let (samples, extra) = bytes.as_chunks::<2>();
        ensure!(extra.is_empty(), "Неполный звуковой отсчёт");
        let mut queue = self.queue.lock().unwrap();
        ensure!(
            queue.samples.len() + samples.len() <= RATE * 45,
            "Очередь звука Live переполнена"
        );
        queue
            .samples
            .extend(samples.iter().copied().map(i16::from_le_bytes));
        Ok(())
    }
    pub async fn finish(mut self) -> Result<()> {
        self.queue.lock().unwrap().end = true;
        (&mut self.worker).await?
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}

fn output(queue: Arc<Mutex<Queue>>, stop: Arc<AtomicBool>, volume: f32) -> Result<()> {
    let dev = cpal::default_host()
        .default_output_device()
        .context("Нет устройства вывода звука")?;
    let format = dev.default_output_config()?;
    let cfg = format.config();
    let failed = Arc::new(AtomicBool::new(false));
    macro_rules! play {
        ($t:ty) => {
            build::<$t>(
                &dev,
                &cfg,
                queue.clone(),
                failed.clone(),
                stop.clone(),
                volume,
            )?
        };
    }
    let stream = match format.sample_format() {
        SampleFormat::F32 => play!(f32),
        SampleFormat::I16 => play!(i16),
        SampleFormat::I32 => play!(i32),
        SampleFormat::U16 => play!(u16),
        _ => bail!("Неподдерживаемый формат вывода Live"),
    };
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    stream.play()?;
    let start = Instant::now();
    while !stop.load(Ordering::Acquire) {
        ensure!(
            !failed.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(120),
            "Сбой вывода Live"
        );
        if queue.lock().unwrap().drained {
            thread::sleep(Duration::from_millis(75));
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn build<T: cpal::SizedSample + cpal::FromSample<f32> + Copy>(
    device: &cpal::Device,
    cfg: &StreamConfig,
    queue: Arc<Mutex<Queue>>,
    failed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    volume: f32,
) -> Result<cpal::Stream> {
    let channels = usize::from(cfg.channels);
    let rate = cfg.sample_rate.0 as usize;
    ensure!(channels != 0 && rate != 0, "Некорректный формат вывода");
    Ok(device.build_output_stream(
        cfg,
        move |out: &mut [T], _| {
            if !stop.load(Ordering::Acquire) {
                if let Ok(mut q) = queue.try_lock() {
                    q.render(out, channels, rate, volume);
                    return;
                }
            }
            out.fill(T::from_sample(0.0));
        },
        move |_| failed.store(true, Ordering::Release),
        None,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_buffer_stays_silent_on_underflow_and_drains_once() {
        let mut q = Queue::default();
        q.samples.extend([100, -100]);
        let mut out = [1.0f32; 10];
        q.render(&mut out, 2, 48000, 0.01);
        assert_eq!(out, [1., 1., 1., 1., -1., -1., -1., -1., 0., 0.]);
        assert!(!q.drained);
        q.end = true;
        q.render(&mut out, 2, 48000, 0.01);
        assert!(q.drained && out == [0.; 10]);
    }
}

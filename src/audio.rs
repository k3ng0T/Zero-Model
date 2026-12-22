use anyhow::{bail, ensure, Context, Result};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, SampleFormat, StreamConfig,
};
use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{sync_channel, RecvTimeoutError},
        Arc,
    },
    time::{Duration, Instant},
};

pub const RATE: usize = 16000;
const BLOCK: usize = RATE / 50;
pub const LIMIT: usize = RATE * 90;
pub const DICTATION_LIMIT: usize = RATE * 600;
mod activation;
mod echo;
pub use activation::Keyphrase;
pub use echo::Echo;

#[derive(Default)]
pub struct Recording {
    pub direct: Option<crate::realtime::Mic>,
    pub diagnostic: bool,
    pub live: bool,
    pub dictate: bool,
    pub noisy: bool,
    pub partials: bool,
    pub game: bool,
    pub pause_ms: u16,
    pub echo: Option<Echo>,
    pub mute_input: Arc<AtomicBool>,
}

pub fn devices() -> Result<Vec<String>> {
    Ok(cpal::default_host()
        .input_devices()?
        .filter_map(|d| d.name().ok())
        .collect())
}

pub fn wav(samples: &[i16], pad_edges: bool) -> Result<Vec<u8>> {
    ensure!(
        !samples.is_empty() && samples.len() <= LIMIT,
        "Нужна запись от 1 до 90 секунд"
    );
    // Short unpadded clips can lose the initial consonant on Gemma audio.
    // Pad only the transmitted WAV, never the VAD input, recording or retry PCM.
    let (start, end) = if pad_edges {
        (RATE * 280 / 1000, RATE / 10)
    } else {
        (0, 0)
    };
    let mut buffer = Cursor::new(Vec::with_capacity(44 + (samples.len() + start + end) * 2));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut buffer, spec)?;
    for sample in std::iter::repeat_n(0i16, start)
        .chain(samples.iter().copied())
        .chain(std::iter::repeat_n(0i16, end))
    {
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    Ok(buffer.into_inner())
}

pub fn import_wav(path: &std::path::Path) -> Result<Vec<i16>> {
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("wav")),
        "Перетащите один WAV-файл"
    );
    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= 128 * 1024 * 1024,
        "Нужен файл WAV до 128 МиБ"
    );
    let mut reader = hound::WavReader::new(std::io::BufReader::new(file))?;
    let spec = reader.spec();
    ensure!(
        matches!(spec.channels, 1 | 2)
            && (8000..=96000).contains(&spec.sample_rate)
            && spec.sample_format == hound::SampleFormat::Int
            && spec.bits_per_sample == 16,
        "Поддерживается WAV PCM16, моно или стерео, 8–96 кГц"
    );
    ensure!(
        reader.duration() <= spec.sample_rate * 600,
        "Допустимо до 10 минут"
    );
    let mut c = Converter {
        rate: spec.sample_rate,
        used: 0,
        sum: 0.,
    };
    let mut out = vec![];
    let mut samples = reader.samples::<i16>();
    while let Some(x) = samples.next() {
        let mut mono = x? as f32;
        if spec.channels == 2 {
            mono = (mono + samples.next().context("Неполная стереопара")?? as f32) * 0.5;
        }
        c.sample(mono / 32768., &mut out);
    }
    ensure!(
        !out.is_empty() && out.len() <= DICTATION_LIMIT,
        "Недопустимая длительность WAV"
    );
    Ok(out)
}
pub fn play_test(pcm: Arc<Vec<i16>>, cancelled: impl Fn() -> bool) -> Result<()> {
    play_pcm(pcm, None, cancelled)
}

pub fn play_pcm(
    pcm: Arc<Vec<i16>>,
    echo: Option<&Echo>,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    let device = cpal::default_host()
        .default_output_device()
        .context("Нет устройства воспроизведения")?;
    let format = device.default_output_config()?;
    let cfg = format.config();
    let done = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let cursor = Arc::new(AtomicUsize::new(0));
    let build = |kind: SampleFormat| match kind {
        SampleFormat::F32 => playback::<f32>(
            &device,
            &cfg,
            pcm.clone(),
            done.clone(),
            failed.clone(),
            cursor.clone(),
        ),
        SampleFormat::I16 => playback::<i16>(
            &device,
            &cfg,
            pcm.clone(),
            done.clone(),
            failed.clone(),
            cursor.clone(),
        ),
        SampleFormat::U16 => playback::<u16>(
            &device,
            &cfg,
            pcm.clone(),
            done.clone(),
            failed.clone(),
            cursor.clone(),
        ),
        SampleFormat::I32 => playback::<i32>(
            &device,
            &cfg,
            pcm.clone(),
            done.clone(),
            failed.clone(),
            cursor.clone(),
        ),
        other => bail!("Неподдерживаемый аудиовыход {other}"),
    };
    let stream = build(format.sample_format())?;
    if cancelled() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(3 + (pcm.len() / RATE) as u64);
    if let Some(bus) = echo {
        bus.begin(pcm, cursor.clone());
    }
    let result = (|| -> Result<()> {
        stream.play()?;
        while !cancelled() && !done.load(Ordering::Acquire) {
            ensure!(
                Instant::now() < deadline && !failed.load(Ordering::Acquire),
                "Воспроизведение прервано"
            );
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    })();
    drop(stream);
    if let Some(bus) = echo {
        bus.end(&cursor);
    }
    result
}

fn playback<T: cpal::SizedSample + cpal::FromSample<f32> + Copy>(
    device: &Device,
    cfg: &StreamConfig,
    pcm: Arc<Vec<i16>>,
    done: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    cursor: Arc<AtomicUsize>,
) -> Result<cpal::Stream> {
    let mut index = 0u64;
    let rate = cfg.sample_rate.0 as u64;
    let channels = cfg.channels as usize;
    Ok(device.build_output_stream(
        cfg,
        move |data: &mut [T], _| {
            for frame in data.chunks_exact_mut(channels) {
                let pos = (index / rate) as usize;
                let x = pcm.get(pos).copied().unwrap_or(0) as f32 / 32768.;
                frame.fill(T::from_sample(x));
                index += RATE as u64;
            }
            cursor.store((index / rate) as usize, Ordering::Relaxed);
            if index / rate > (pcm.len() + RATE / 5) as u64 {
                done.store(true, Ordering::Release);
            }
        },
        move |_| failed.store(true, Ordering::Release),
        None,
    )?)
}

fn level(samples: &[i16]) -> f32 {
    let power =
        samples.iter().map(|v| (*v as f32).powi(2)).sum::<f32>() / samples.len().max(1) as f32;
    10. * (power.max(1.) / (32768. * 32768.)).log10()
}
pub fn voiced(samples: &[i16]) -> bool {
    samples
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .filter(|s| level(s.as_slice()) > -52.)
        .take(3)
        .count()
        == 3
}

// Continuous 20 ms windows. Retain a short lead-in without retaining the entire session.
struct Detector {
    silence_blocks: u32,
    noisy: bool,
    pre: std::collections::VecDeque<i16>,
    speech: Vec<i16>,
    floor: f32,
    attack: u32,
    quiet: u32,
    peak: f32,
    steady: u32,
    last: f32,
    flat: u32,
}
impl Default for Detector {
    fn default() -> Self {
        Self {
            pre: std::collections::VecDeque::with_capacity(RATE * 3 / 10 + BLOCK),
            silence_blocks: 25,
            flat: 0,
            noisy: false,
            speech: vec![],
            floor: -64.,
            attack: 0,
            quiet: 0,
            peak: -96.,
            steady: 0,
            last: -96.,
        }
    }
}
impl Detector {
    fn push(&mut self, x: &[i16]) -> Option<Vec<i16>> {
        let db = level(x);
        let talking = db > (self.floor + 11.).max(if self.noisy { -38. } else { -48. });
        if self.speech.is_empty() {
            self.pre.extend(x);
            self.pre
                .drain(..self.pre.len().saturating_sub(RATE * 3 / 10));
            if !talking {
                self.attack = 0;
                self.floor = self.floor * 0.95 + db * 0.05;
                return None;
            }
            self.attack += 1;
            if self.attack >= if self.noisy { 7 } else { 4 } {
                self.speech.extend(self.pre.drain(..));
                self.peak = db;
            }
            return None;
        }
        self.speech.extend(x);
        self.peak = self.peak.max(db);
        self.quiet = if talking { 0 } else { self.quiet + 1 };
        self.steady = if db < self.peak - 10. && (db - self.last).abs() < 3. && talking {
            self.steady + 1
        } else {
            0
        };
        self.flat = if talking && (db - self.last).abs() < 0.75 {
            self.flat + 1
        } else {
            0
        };
        self.last = db;
        if self.quiet >= self.silence_blocks
            || self.steady >= self.silence_blocks.max(40)
            || self.flat >= 100
        {
            let audio = std::mem::take(&mut self.speech);
            if self.quiet < self.silence_blocks {
                self.floor = db.min(-32.);
            }
            self.steady = 0;
            self.flat = 0;
            self.attack = 0;
            self.peak = -96.;
            self.quiet = 0;
            return Some(audio);
        }
        None
    }
}

// Downmix first; integrate each source interval into its corresponding 16 kHz bins.
struct Converter {
    rate: u32,
    used: u32,
    sum: f64,
}
impl Converter {
    fn sample(&mut self, v: f32, out: &mut Vec<i16>) {
        let mut left = RATE as u32;
        while left > 0 {
            let n = left.min(self.rate - self.used);
            self.sum += v as f64 * n as f64;
            self.used += n;
            left -= n;
            if self.used == self.rate {
                out.push((self.sum * 32767. / self.rate as f64).round() as i16);
                self.used = 0;
                self.sum = 0.;
            }
        }
    }
}
fn check_start(stop: &AtomicBool) -> Result<()> {
    // A normal key release still needs a terminal event even if the stream never started.
    ensure!(
        !stop.load(Ordering::Acquire),
        "Запись завершена до запуска микрофона. Удерживайте клавишу дольше."
    );
    Ok(())
}

pub fn record(
    name: &str,
    mut opts: Recording,
    stop: Arc<AtomicBool>,
    mut on_start: impl FnMut(),
    mut on_audio: impl FnMut(Vec<i16>),
    mut meter: impl FnMut(f32),
    mut partial: impl FnMut(Vec<i16>),
) -> Result<()> {
    let live = opts.live;
    check_start(&stop)?;
    let host = cpal::default_host();
    let device = if name.is_empty() {
        host.default_input_device()
    } else {
        host.input_devices()?
            .find(|d| d.name().ok().as_deref() == Some(name))
    }
    .context("Микрофон недоступен. Проверьте устройство в настройках.")?;
    let format = device.default_input_config()?;
    let cfg = format.config();
    let (tx, rx) = sync_channel(48);
    let lost = Arc::new(AtomicBool::new(false));
    let stream = match format.sample_format() {
        SampleFormat::F32 => stream::<f32>(&device, &cfg, tx, lost.clone())?,
        SampleFormat::I16 => stream::<i16>(&device, &cfg, tx, lost.clone())?,
        SampleFormat::U16 => stream::<u16>(&device, &cfg, tx, lost.clone())?,
        SampleFormat::I32 => stream::<i32>(&device, &cfg, tx, lost.clone())?,
        other => bail!("Формат микрофона {other} не поддерживается"),
    };
    check_start(&stop)?;
    stream.play()?;
    let mut resample = Converter {
        rate: cfg.sample_rate.0,
        used: 0,
        sum: 0.,
    };
    let mut audio = vec![];
    let mut vad = Detector {
        noisy: opts.noisy,
        silence_blocks: if opts.pause_ms == 0 {
            25
        } else {
            u32::from(opts.pause_ms.clamp(300, 1500)).div_ceil(20)
        },
        ..Default::default()
    };
    let mut last_partial = 0;
    let mut muted_until = Instant::now();
    let mut dc = 0.0;
    let mut last = Instant::now();
    let mut tick = last;
    let mut last_meter = 0f32;
    let meter_interval = Duration::from_millis(if opts.game { 250 } else { 100 });
    while !stop.load(Ordering::Acquire) {
        ensure!(
            !lost.load(Ordering::Relaxed),
            "Сбой или переполнение аудиопотока, запись остановлена"
        );
        let samples = match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(s) => s,
            Err(RecvTimeoutError::Timeout) if last.elapsed() < Duration::from_secs(2) => continue,
            _ => bail!("Нет данных от микрофона"),
        };
        last = Instant::now();
        if live && opts.mute_input.load(Ordering::Acquire) {
            muted_until = last + Duration::from_millis(380);
        }
        if live && last < muted_until {
            audio.clear();
            if !vad.speech.is_empty() || !vad.pre.is_empty() {
                vad = Detector {
                    noisy: opts.noisy,
                    silence_blocks: vad.silence_blocks,
                    ..Default::default()
                };
            }
            last_partial = 0;
            continue;
        }
        let from = audio.len();
        for &s in &samples.pcm[..samples.used] {
            if opts.noisy {
                // Attenuate low-frequency rumble before downsampling.
                dc += (s - dc) * (450.0 / resample.rate as f32).min(1.);
                resample.sample(s - dc, &mut audio);
            } else {
                resample.sample(s, &mut audio)
            }
        }
        if tick.elapsed() >= meter_interval {
            let value = ((level(&audio[from..]) + 60.) / 60.).clamp(0., 1.);
            if !opts.game || (value - last_meter).abs() >= 0.06 || (value == 0. && last_meter > 0.)
            {
                meter(value);
                last_meter = value;
            }
            tick = last;
        }
        if opts.diagnostic && audio.len() >= RATE * 5 {
            audio.truncate(RATE * 5);
            break;
        }
        if live {
            let end = audio.len() / BLOCK * BLOCK;
            for chunk in audio[..end].as_chunks_mut::<BLOCK>().0 {
                if let Some(echo) = &opts.echo {
                    echo.clean(chunk);
                }
                let waiting = vad.speech.is_empty();
                if let Some(utterance) = vad.push(chunk) {
                    last_partial = 0;
                    let valid = activation::speech_like(&utterance, opts.noisy);
                    if let Some(mic) = &mut opts.direct {
                        mic.finish(&utterance, valid)?;
                    } else if valid {
                        on_audio(utterance)
                    } else {
                        // End the UI turn without calling a recognizer.
                        on_audio(Vec::new())
                    }
                } else if !vad.speech.is_empty() {
                    if waiting {
                        on_start()
                    }
                    if let Some(mic) = &mut opts.direct {
                        mic.push(&vad.speech)?;
                    }
                }
            }
            audio.drain(..end);
            ensure!(
                vad.speech.len() < LIMIT,
                "Более 90 с без паузы. Проверьте фоновый шум."
            );
        } else if opts.dictate && audio.len() >= DICTATION_LIMIT {
            audio.truncate(DICTATION_LIMIT);
            break;
        } else if !opts.dictate && audio.len() >= LIMIT {
            bail!("Лимит записи 90 секунд. Разделите длинную запись.")
        }
        if opts.partials {
            let pcm = if live { &vad.speech } else { &audio };
            let interval = if opts.game { RATE * 4 } else { RATE * 2 };
            if pcm.len() >= last_partial + interval {
                last_partial = pcm.len();
                let tail = &pcm[pcm
                    .len()
                    .saturating_sub(RATE * if opts.game { 4 } else { 8 })..];
                if voiced(tail) {
                    partial(tail.to_vec());
                }
            }
        }
    }
    drop(stream);
    if !live {
        ensure!(
            !lost.load(Ordering::Relaxed) && (opts.diagnostic || voiced(&audio)),
            "Не удалось получить речь. Проверьте уровень микрофона."
        );
        on_audio(audio);
    }
    Ok(())
}
// Fixed storage for the real-time CPAL callback. No per-packet heap allocation.
struct Packet {
    pcm: [f32; 1024],
    used: usize,
}
fn stream<T: cpal::SizedSample + Copy>(
    d: &Device,
    cfg: &StreamConfig,
    tx: std::sync::mpsc::SyncSender<Packet>,
    lost: Arc<AtomicBool>,
) -> Result<cpal::Stream>
where
    f32: cpal::FromSample<T>,
{
    let channels = cfg.channels as usize;
    let fail = lost.clone();
    Ok(d.build_input_stream(
        cfg,
        move |data: &[T], _| {
            for part in data.chunks(1024 * channels) {
                let mut packet = Packet {
                    pcm: [0.; 1024],
                    used: part.len() / channels,
                };
                for (out, frame) in packet.pcm.iter_mut().zip(part.chunks_exact(channels)) {
                    *out = frame
                        .iter()
                        .map(|s| cpal::Sample::to_sample::<f32>(*s))
                        .sum::<f32>()
                        / channels as f32;
                }
                if tx.try_send(packet).is_err() {
                    lost.store(true, Ordering::Relaxed);
                    break;
                }
            }
        },
        move |_| fail.store(true, Ordering::Relaxed),
        None,
    )?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wav_in_memory() {
        let bytes = wav(&[123; RATE], false).unwrap();
        let r = hound::WavReader::new(Cursor::new(bytes)).unwrap();
        assert_eq!(r.duration(), 16000);
        assert_eq!(r.spec().channels, 1);
    }
    #[test]
    fn ollama_edges_keep_original_pcm() {
        let original = [-311, 500, -1, 32767];
        let wav = wav(&original, true).unwrap();
        let samples = hound::WavReader::new(Cursor::new(wav))
            .unwrap()
            .into_samples::<i16>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(samples.len(), 4480 + original.len() + 1600);
        assert!(samples[..4480].iter().all(|&v| v == 0));
        assert_eq!(&samples[4480..4480 + original.len()], &original);
        assert!(samples[4480 + original.len()..].iter().all(|&v| v == 0));
    }
    #[test]
    fn rates() {
        for rate in [8000, 16000, 44100, 48000] {
            let mut c = Converter {
                rate,
                used: 0,
                sum: 0.,
            };
            let mut out = vec![];
            for _ in 0..rate {
                c.sample(0.5, &mut out)
            }
            assert_eq!(out.len(), RATE);
            assert!(out.iter().all(|x| *x == 16384));
        }
    }
    #[test]
    fn noisy_room_rejects_short_and_soft_bursts() {
        let mut vad = Detector {
            noisy: true,
            ..Default::default()
        };
        for _ in 0..30 {
            vad.push(&[260; BLOCK]);
        }
        for _ in 0..5 {
            vad.push(&[2600; BLOCK]);
        }
        assert!(vad.speech.is_empty());
        for _ in 0..4 {
            vad.push(&[2600; BLOCK]);
        }
        assert!(!vad.speech.is_empty());
    }
    #[test]
    fn ten_minutes_of_idle_audio_stay_bounded() {
        let mut detector = Detector::default();
        let start = Instant::now();
        let block = std::hint::black_box([0i16; BLOCK]);
        let capacity = detector.pre.capacity();
        for _ in 0..(600 * RATE / BLOCK) {
            assert!(detector.push(std::hint::black_box(&block)).is_none());
        }
        assert!(detector.speech.is_empty());
        assert_eq!(detector.pre.len(), RATE * 3 / 10);
        assert_eq!(detector.pre.capacity(), capacity);
        eprintln!(
            "VAD only · 600 s synthetic silence · {:?} · retained {} samples",
            start.elapsed(),
            detector.pre.len()
        );
    }
    #[test]
    fn custom_pause_and_steady_noise_reset() {
        let mut vad = Detector {
            silence_blocks: 15,
            ..Default::default()
        };
        for _ in 0..10 {
            vad.push(&[3200; BLOCK]);
        }
        for _ in 0..14 {
            assert!(vad.push(&[0; BLOCK]).is_none());
        }
        assert!(vad.push(&[0; BLOCK]).is_some());
        let mut count = 0;
        for _ in 0..120 {
            if let Some(pcm) = vad.push(&[600; BLOCK]) {
                assert!(!activation::speech_like(&pcm, false));
                count += 1;
            }
        }
        assert_eq!(count, 1);
    }
    #[test]
    fn pauses() {
        let mut v = Detector::default();
        let silent = [0; BLOCK];
        let loud = [2000; BLOCK];
        assert!(!voiced(&silent));
        for _ in 0..80 {
            assert!(v.push(&silent).is_none())
        }
        for _ in 0..8 {
            v.push(&loud);
        }
        for _ in 0..22 {
            assert!(v.push(&silent).is_none())
        }
        v.push(&loud);
        for _ in 0..24 {
            assert!(v.push(&silent).is_none())
        }
        assert!(voiced(&v.push(&silent).unwrap()));
        assert!(v.push(&silent).is_none());
    }
}

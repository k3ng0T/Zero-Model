//! Local, session-only template matching. No speech service or stored recordings.
use super::{level, BLOCK, RATE};
use anyhow::{ensure, Context, Result};

const FEATURES: usize = 12;
type Frame = [f32; FEATURES];

pub struct Keyphrase {
    examples: [Vec<Frame>; 2],
    pitch: f32,
}

fn energy(block: &[i16]) -> f32 {
    block.iter().map(|&v| (v as f32).powi(2)).sum()
}

fn correlation(block: &[i16], lag: usize) -> f32 {
    let a = &block[..block.len() - lag];
    let b = &block[lag..];
    let dot: f32 = a.iter().zip(b).map(|(&x, &y)| x as f32 * y as f32).sum();
    dot / (energy(a) * energy(b)).sqrt().max(1.)
}

fn active(pcm: &[i16]) -> Option<&[i16]> {
    let blocks = pcm.as_chunks::<BLOCK>().0;
    let peak = blocks.iter().map(|b| level(b)).fold(-100f32, f32::max);
    let threshold = (peak - 23.).max(-51.);
    let first = blocks.iter().position(|b| level(b) >= threshold)?;
    let last = blocks.iter().rposition(|b| level(b) >= threshold)?;
    Some(&pcm[first * BLOCK..(last + 1) * BLOCK])
}

// Estimate a pitch range only from periodic frames. Limit work even for long commands.
fn pitch(pcm: &[i16]) -> Option<(f32, f32, f32)> {
    let mut values = Vec::with_capacity(32);
    let stride = (pcm.len() / BLOCK).div_ceil(32).max(1);
    for frame in pcm.chunks_exact(BLOCK).step_by(stride) {
        if level(frame) < -50. {
            continue;
        }
        let mut best = 0.5;
        let mut period = 0;
        for lag in (40..=200).step_by(2) {
            let score = correlation(frame, lag);
            // Prefer the first strong peak over its multiples.
            if score > best {
                period = lag;
                best = score + 0.045;
            }
        }
        if period != 0 {
            values.push(RATE as f32 / period as f32);
        }
    }
    if values.len() < 3 {
        return None;
    }
    values.sort_by(f32::total_cmp);
    let n = values.len();
    Some((values[n / 5], values[n / 2], values[n - 1 - n / 5]))
}

fn pattern(pcm: &[i16]) -> Option<Vec<Frame>> {
    let pcm = active(pcm)?;
    if !(RATE / 5..=RATE * 2).contains(&pcm.len()) {
        return None;
    }
    let lags = [1, 2, 3, 4, 5, 6, 8, 10, 13, 17, 22, 28];
    let frames: Vec<Frame> = pcm
        .chunks_exact(BLOCK)
        .map(|b| lags.map(|lag| correlation(b, lag)))
        .collect();
    // Reject steady fans, test tones and a stuck microphone during calibration.
    let change = frames
        .windows(2)
        .map(|p| distance(&p[0], &p[1]))
        .sum::<f32>();
    (change / frames.len() as f32 > 0.002).then_some(frames)
}

fn distance(a: &Frame, b: &Frame) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>() / FEATURES as f32
}

// Banded dynamic time warping, two bounded rows, no audio retained.
fn cost(a: &[Frame], b: &[Frame]) -> f32 {
    if a.len().max(b.len()) * 2 > a.len().min(b.len()) * 3 {
        return f32::INFINITY;
    }
    let mut prev = [f32::INFINITY; 101];
    prev[0] = 0.;
    for (i, x) in a.iter().enumerate() {
        let mut row = [f32::INFINITY; 101];
        let middle = i * b.len() / a.len();
        for j in middle.saturating_sub(8)..(middle + 9).min(b.len()) {
            row[j + 1] = distance(x, &b[j]) + prev[j].min(prev[j + 1].min(row[j]) + 0.01);
        }
        prev = row;
    }
    prev[b.len()] / a.len().max(b.len()) as f32
}

impl Keyphrase {
    pub fn learn(sample: &[i16]) -> Result<Self> {
        let mut ranges = Vec::new();
        let mut begin = None;
        let mut end = 0;
        for (i, frame) in sample.chunks_exact(BLOCK).enumerate() {
            if level(frame) > -43. {
                begin.get_or_insert(i);
                end = i + 1;
            } else if i + 1 - end >= 17 {
                if let Some(start) = begin.take() {
                    if end - start >= 10 {
                        ranges.push(start * BLOCK..end * BLOCK);
                    }
                }
            }
        }
        if let Some(start) = begin {
            if end - start >= 10 {
                ranges.push(start * BLOCK..end * BLOCK);
            }
        }
        let help = "Нужны два одинаковых обращения по 0,2–2 с с паузой от полусекунды. Повторите пробу в тишине.";
        ensure!(ranges.len() == 2, help);
        let a = &sample[ranges[0].clone()];
        let b = &sample[ranges[1].clone()];
        let examples = [pattern(a).context(help)?, pattern(b).context(help)?];
        let (_, pa, _) = pitch(a).context(help)?;
        let (_, pb, _) = pitch(b).context(help)?;
        ensure!(
            (0.75..=1.33).contains(&(pa / pb)) && cost(&examples[0], &examples[1]) < 0.105,
            help
        );
        Ok(Self {
            examples,
            pitch: (pa + pb) / 2.,
        })
    }
    pub fn matches(&self, pcm: &[i16]) -> bool {
        if pcm.len() > 3 * RATE {
            return false;
        }
        let Some(query) = pattern(pcm) else {
            return false;
        };
        self.examples
            .iter()
            .all(|template| cost(&query, template) < 0.095)
            && self.similar_voice(pcm)
    }
    pub fn similar_voice(&self, pcm: &[i16]) -> bool {
        active(pcm).and_then(pitch).is_some_and(|(low, mid, high)| {
            (0.64..=1.55).contains(&(mid / self.pitch)) && high < low * 1.8
        })
    }
}

// Suppress short clicks and continuous, nearly constant sounds before live STT.
// Never use this filter for hold-to-talk dictation or imported WAV.
pub(super) fn speech_like(pcm: &[i16], noisy: bool) -> bool {
    let Some(samples) = active(pcm) else {
        return false;
    };
    let frames = samples.chunks_exact(BLOCK);
    let mut count = 0;
    let mut min = 0f32;
    let mut max = -100f32;
    for frame in frames {
        let db = level(frame);
        if db > -50. {
            count += 1;
        }
        min = min.min(db);
        max = max.max(db);
    }
    count >= if noisy { 10 } else { 6 } && max - min > if noisy { 4. } else { 1.5 }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(period: usize) -> Vec<i16> {
        (0..BLOCK * 32)
            .map(|i| {
                let t = std::f32::consts::TAU * i as f32 / period as f32;
                let harmonic = [3., 6., 2., 8.][i / BLOCK / 8];
                (2000. * t.sin() + 1500. * (t * harmonic).sin()) as i16
            })
            .collect()
    }
    #[test]
    fn local_keyword_needs_two_matching_examples_and_similar_voice() {
        let one = word(100);
        assert!(Keyphrase::learn(&one).is_err());
        let sample = [one.clone(), vec![0; RATE / 2], one.clone()].concat();
        let key = Keyphrase::learn(&sample).unwrap();
        let quiet: Vec<i16> = one.iter().map(|s| s / 2).collect();
        assert!(key.matches(&[vec![0; BLOCK * 10], quiet, vec![0; BLOCK * 25]].concat()));
        assert!(!key.matches(&word(52)));
        assert!(!key.similar_voice(&word(52)));
        assert!(!key.similar_voice(&[one.clone(), word(52)].concat()));
        assert!(!key.matches(&vec![0; RATE]));
        assert!(!key.matches(&vec![4500; RATE]));
        assert!(!key.matches(&[one.clone(), one].concat()));
    }
    #[test]
    #[ignore = "Offline Piper WAV fixture in target/ru-test.wav. No microphone or network."]
    fn local_piper_keyword_fixture() {
        let pcm = crate::audio::import_wav(std::path::Path::new("target/ru-test.wav")).unwrap();
        assert_eq!(pcm.len(), 189290);
        let keyword = &pcm[..RATE];
        let sample = [keyword, &[0; RATE / 2], keyword].concat();
        let key = Keyphrase::learn(&sample).unwrap();
        let softer: Vec<i16> = keyword
            .iter()
            .enumerate()
            .map(|(i, x)| x / 3 + (i % 50) as i16 - 25)
            .collect();
        assert!(speech_like(&softer, false));
        assert!(key.matches(&softer));
        let mut matches = 0;
        for start in [13, 27, 39, 60, 70, 82, 93, 104] {
            let offset = RATE * start / 10;
            let clip = &pcm[offset..offset + RATE];
            if key.matches(clip) {
                matches += 1;
            }
            if let Some(f) = pattern(clip) {
                eprintln!(
                    "Piper {start} · cost {:.4} · match {}",
                    cost(&key.examples[0], &f),
                    key.matches(clip)
                );
            }
        }
        assert_eq!(matches, 0);
    }
    #[test]
    fn live_noise_filter_rejects_clicks_and_steady_sound() {
        assert!(!speech_like(&[2000; BLOCK * 20], false));
        assert!(!speech_like(&[2000; BLOCK * 2], false));
        assert!(speech_like(
            &[vec![2000; BLOCK * 9], vec![700; BLOCK * 8]].concat(),
            true
        ));
    }
}

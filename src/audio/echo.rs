//! Estimate the acoustic path from our own PCM only. No desktop loopback.
use super::{BLOCK, RATE};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct Echo(Arc<Mutex<Option<Reference>>>);

struct Reference {
    pcm: Arc<Vec<i16>>,
    cursor: Arc<AtomicUsize>,
    tail: Option<Instant>,
}
impl Echo {
    pub(super) fn begin(&self, pcm: Arc<Vec<i16>>, cursor: Arc<AtomicUsize>) {
        *self.0.lock().unwrap() = Some(Reference {
            pcm,
            cursor,
            tail: None,
        });
    }
    pub(super) fn end(&self, cursor: &Arc<AtomicUsize>) {
        let mut guard = self.0.lock().unwrap();
        if let Some(r) = guard.as_mut().filter(|r| Arc::ptr_eq(&r.cursor, cursor)) {
            r.tail = Some(Instant::now() + Duration::from_millis(380));
        }
    }
    pub(super) fn clean(&self, mic: &mut [i16]) {
        let (pcm, position) = {
            let mut guard = self.0.lock().unwrap();
            let Some(reference) = guard.as_ref() else {
                return;
            };
            if reference.tail.is_some_and(|t| Instant::now() >= t) {
                *guard = None;
                return;
            }
            (
                reference.pcm.clone(),
                reference.cursor.load(Ordering::Relaxed),
            )
        };
        let end = position.min(pcm.len());
        let mut reference = &pcm[end.saturating_sub(RATE * 4 / 10)..end];
        if reference.len() < BLOCK || mic.len() != BLOCK {
            return;
        }
        // Fit up to three delayed reflections. Re-estimate from each 20 ms
        // block so changes in render delay and device clocks do not accumulate.
        for _ in 0..3 {
            let Some((offset, gain, explained)) = strongest(mic, reference) else {
                break;
            };
            if explained > 0.97 {
                mic.fill(0);
                return;
            }
            if explained < 0.12 {
                break;
            }
            for (v, &x) in mic.iter_mut().zip(&reference[offset..]) {
                *v = (*v as f32 - gain * x as f32) as i16;
            }
            // Secondary reflections must be near the dominant path. Another
            // piece of the answer far away in time can resemble a second voice.
            let radius = RATE / 40;
            reference = &reference
                [offset.saturating_sub(radius)..(offset + BLOCK + radius).min(reference.len())];
        }
    }
}

fn strongest(mic: &[i16], reference: &[i16]) -> Option<(usize, f32, f32)> {
    let power: f32 = mic.iter().map(|&v| (v as f32).powi(2)).sum();
    if power < BLOCK as f32 * 20. * 20. {
        return None;
    }
    let last = reference.len() - BLOCK;
    let mut best = (0, 0f32);
    // Coarse search uses a quarter of the samples, refine candidates at full rate.
    for start in 0..=last {
        let mut xy = 0.;
        let mut xx = 1.;
        let samples = &reference[start..start + BLOCK];
        for i in (0..BLOCK).step_by(4) {
            let x = samples[i] as f32;
            xy += mic[i] as f32 * x;
            xx += x * x;
        }
        let score = xy * xy / xx;
        if score > best.1 {
            best = (start, score);
        }
    }
    let mut result = None;
    let mut max = 0.;
    for start in best.0.saturating_sub(2)..=(best.0 + 2).min(last) {
        let mut xy = 0.;
        let mut xx = 1.;
        for (&y, &x) in mic.iter().zip(&reference[start..]) {
            xy += x as f32 * y as f32;
            xx += (x as f32).powi(2);
        }
        let explained = xy * xy / (xx * power);
        if explained > max && xx > BLOCK as f32 * 100. {
            max = explained;
            result = Some((start, xy / xx, explained));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_playback_is_removed_but_double_talk_survives() {
        let mut seed = 18u32;
        let pcm = Arc::new(
            (0..RATE / 5)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 18) as i16 - 8192
                })
                .collect::<Vec<_>>(),
        );
        let echo = Echo::default();
        let cursor = Arc::new(AtomicUsize::new(pcm.len()));
        echo.begin(pcm.clone(), cursor.clone());
        let mut mic: Vec<i16> = pcm[121..121 + BLOCK].iter().map(|s| s * 3 / 4).collect();
        let voice = &pcm[1500..1500 + BLOCK];
        let mut mixed: Vec<i16> = mic.iter().zip(voice).map(|(x, y)| x + y / 2).collect();
        echo.clean(&mut mic);
        assert!(mic.iter().all(|&x| x == 0));
        let mut independent = (0..BLOCK)
            .map(|i| (2300.0 * (i as f32 * 0.09).sin()) as i16)
            .collect::<Vec<_>>();
        let unchanged = independent.clone();
        echo.clean(&mut independent);
        assert_eq!(independent, unchanged);
        echo.clean(&mut mixed);
        assert!(
            mixed
                .iter()
                .zip(voice)
                .map(|(x, y)| (*x as f32 - *y as f32 / 2.).abs())
                .sum::<f32>()
                / (BLOCK as f32)
                < 350.
        );
        echo.end(&Arc::new(AtomicUsize::new(0)));
        assert!(echo.0.lock().unwrap().as_ref().unwrap().tail.is_none());
        echo.end(&cursor);
        echo.0.lock().unwrap().as_mut().unwrap().tail = Some(Instant::now());
        let copy = mixed.clone();
        echo.clean(&mut mixed);
        assert_eq!(copy, mixed);
        assert!(echo.0.lock().unwrap().is_none());
    }
}

//! Optional, explicitly armed updates for one user goal. No background chat loop.
use super::*;

const GRID: usize = 48;
const WAIT: Duration = Duration::from_secs(8);

struct Scene {
    region: capture::Region,
    samples: Vec<[u8; 3]>,
}
impl Scene {
    fn new(frame: &Frame) -> Self {
        let [w, h] = frame.preview.size;
        let mut samples = Vec::with_capacity(GRID * GRID);
        for y in 0..GRID {
            for x in 0..GRID {
                let col = (2 * x + 1) * w / (2 * GRID);
                let row = (2 * y + 1) * h / (2 * GRID);
                let [r, g, b, _] = frame.preview.pixels[row * w + col].to_array();
                samples.push([r, g, b]);
            }
        }
        Self {
            region: frame.region,
            samples,
        }
    }
    fn changed(&self, next: &Self) -> bool {
        self.region != next.region
            || self
                .samples
                .iter()
                .zip(&next.samples)
                .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 24))
                .count()
                * 100
                >= GRID * GRID * 4
    }
}

pub struct Follow {
    pub remaining: u8,
    pub deadline: Instant,
    pub ready: Instant,
    sent: Option<Scene>,
    candidate: bool,
}
impl Follow {
    pub fn new(now: Instant) -> Self {
        Self {
            remaining: 6,
            deadline: now + Duration::from_secs(120),
            ready: now + WAIT,
            sent: None,
            candidate: false,
        }
    }
    pub fn sent(&mut self, frame: &Frame, now: Instant) {
        self.sent = Some(Scene::new(frame));
        self.ready = now + WAIT;
        self.candidate = false;
    }
    pub fn changed(&mut self, frame: &Frame) {
        self.candidate = self
            .sent
            .as_ref()
            .is_some_and(|last| last.changed(&Scene::new(frame)));
    }
    pub fn due(&mut self, now: Instant) -> bool {
        if !self.candidate || now < self.ready || now >= self.deadline || self.remaining == 0 {
            return false;
        }
        self.candidate = false;
        self.remaining -= 1;
        self.ready = now + WAIT;
        true
    }
    pub fn waiting(&self) -> bool {
        self.candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_or_low_contrast_changes_do_not_trigger_analysis() {
        let original = Scene::new(&capture::fixture(1));
        let mut updated = Scene::new(&capture::fixture(1));
        for rgb in &mut updated.samples {
            rgb[1] += 24;
        }
        assert!(!original.changed(&updated));
        let below = GRID * GRID * 4 / 100;
        for rgb in &mut updated.samples[..below] {
            rgb[1] += 1;
        }
        assert!(!original.changed(&updated));
        updated.samples[below][1] += 1;
        assert!(original.changed(&updated));
    }

    #[test]
    fn changes_have_a_cooldown_limit_and_expiry() {
        let now = Instant::now();
        let mut f = Follow::new(now);
        f.sent(&capture::fixture(1), now);
        f.changed(&capture::fixture(1));
        assert!(!f.due(now + WAIT));
        f.changed(&capture::fixture(2));
        assert!(!f.due(now + WAIT - Duration::from_millis(1)));
        f.changed(&capture::fixture(1));
        assert!(!f.due(now + WAIT));
        for i in 1..=6 {
            f.changed(&capture::fixture(2));
            assert!(f.due(now + WAIT * i));
        }
        f.changed(&capture::fixture(2));
        assert!(!f.due(now + WAIT * 7));
        f.remaining = 1;
        assert!(!f.due(f.deadline));
    }
}

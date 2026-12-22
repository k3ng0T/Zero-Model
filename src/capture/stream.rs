//! One producer and one replaceable frame. Repaint requests carry no pixels.
use super::*;
use eframe::egui::Context as UiContext;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

#[derive(Default)]
struct Slot {
    frame: Option<Arc<Frame>>,
    changed: bool,
    ended: Option<String>,
    samples: u64,
    changes: u64,
    fallback: bool,
    muted: bool,
}
impl Slot {
    fn publish(&mut self, frame: Arc<Frame>) -> bool {
        self.samples += 1;
        if let Some(old) = self.frame.as_ref().filter(|old| {
            old.region == frame.region
                && old.caption == frame.caption
                && old.preview == frame.preview
        }) {
            // Keep the actual capture time for a question on a still scene.
            // Sharing the pixels avoids a second texture upload and a repaint.
            if frame.time > old.time {
                self.frame = Some(Arc::new(Frame {
                    jpeg: Vec::new(),
                    preview: old.preview.clone(),
                    time: frame.time,
                    caption: old.caption.clone(),
                    region: old.region,
                }));
            }
            return false;
        }
        self.frame = Some(frame);
        self.changes += 1;
        self.changed = true;
        true
    }
}

pub struct Stream {
    slot: Arc<Mutex<Slot>>,
    stop: Arc<AtomicBool>,
    worker: thread::Thread,
    pub game: bool,
}
impl Stream {
    #[cfg(test)]
    pub fn simulated() -> (Self, impl Fn(Option<Arc<Frame>>)) {
        // Drive the real single-frame slot without opening a capture device.
        let slot = Arc::new(Mutex::new(Slot::default()));
        let input = slot.clone();
        let feed = move |frame| {
            let mut state = input.lock().unwrap();
            if let Some(image) = frame {
                state.publish(image);
            } else {
                state.frame = None;
                state.ended = Some("Источник закрыт".into());
            }
        };
        (
            Self {
                slot,
                stop: Arc::new(AtomicBool::new(false)),
                worker: thread::current(),
                game: true,
            },
            feed,
        )
    }
    pub fn start(source: Source, area: Option<Region>, game: bool, ctx: UiContext) -> Result<Self> {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let shared = slot.clone();
        let cancelled = stop.clone();
        let worker = thread::Builder::new()
            .name("screen".into())
            .spawn(move || {
                let result = observe(source, area, game, &ctx, &shared, &cancelled);
                if !cancelled.load(Ordering::Acquire) {
                    let mut state = shared.lock().unwrap();
                    state.frame = None;
                    state.ended = Some(
                        result
                            .err()
                            .map(|e| e.to_string())
                            .unwrap_or_else(|| "Окно закрыто".into()),
                    );
                    drop(state);
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            slot,
            stop,
            worker: worker.thread().clone(),
            game,
        })
    }
    pub fn poll(&self, mute: bool) -> Result<Option<Arc<Frame>>> {
        let mut slot = self.slot.lock().unwrap();
        slot.muted = mute;
        if let Some(err) = &slot.ended {
            anyhow::bail!("{err}")
        }
        Ok(if std::mem::take(&mut slot.changed) {
            slot.frame.clone()
        } else {
            None
        })
    }
    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.slot.lock().unwrap().frame.clone()
    }
    pub fn limit(&self) -> usize {
        if self.game {
            960
        } else {
            1440
        }
    }
    pub fn summary(&self) -> String {
        let state = self.slot.lock().unwrap();
        let rate = if state.fallback {
            "до 1 кадра/с"
        } else if self.game {
            "до 2 кадров/с"
        } else {
            "до 5 кадров/с"
        };
        format!(
            "Локальный поток · {rate} · получено {} · изменений {}",
            state.samples, state.changes
        )
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.worker.unpark();
    }
}

fn observe(
    source: Source,
    area: Option<Region>,
    game: bool,
    ctx: &UiContext,
    slot: &Mutex<Slot>,
    stop: &AtomicBool,
) -> Result<()> {
    use windows::Foundation::TypedEventHandler;
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    let mut camera = Camera::new(&source)?;
    let closed = Arc::new(AtomicBool::new(false));
    let signal = closed.clone();
    let thread = thread::current();
    let _token = camera.item.Closed(&TypedEventHandler::new(move |_, _| {
        signal.store(true, Ordering::Release);
        thread.unpark();
        Ok(())
    }))?;
    let interval = Duration::from_millis(if game { 500 } else { 200 });
    let side = if game { 960 } else { 1440 };
    while !stop.load(Ordering::Acquire) && !closed.load(Ordering::Acquire) {
        let start = Instant::now();
        if let Some(frame) = camera.read(&source, area, Some(interval), side, stop)? {
            if stop.load(Ordering::Acquire) || closed.load(Ordering::Acquire) {
                break;
            }
            let mut state = slot.lock().unwrap();
            state.fallback = !camera.limited;
            let notify = state.publish(frame) && !state.muted;
            drop(state);
            if notify {
                ctx.request_repaint()
            }
        }
        let gap = if camera.limited {
            interval
        } else {
            Duration::from_secs(1)
        };
        while !stop.load(Ordering::Acquire)
            && !closed.load(Ordering::Acquire)
            && start.elapsed() < gap
        {
            thread::park_timeout(gap.saturating_sub(start.elapsed()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latest_frame_replaces_backlog_and_ignores_duplicates() {
        let mut slot = Slot::default();
        let first = fixture(1);
        let old = Arc::downgrade(&first);
        assert!(slot.publish(first));
        let original = slot.frame.as_ref().unwrap().preview.clone();
        let mut duplicate = fixture(1);
        let time = slot.frame.as_ref().unwrap().time + Duration::from_secs(2);
        Arc::get_mut(&mut duplicate).unwrap().time = time;
        slot.changed = false;
        assert!(!slot.publish(duplicate));
        assert!(!slot.changed);
        let latest = slot.frame.as_ref().unwrap();
        assert_eq!(latest.time, time);
        assert!(Arc::ptr_eq(&original, &latest.preview));
        assert!(slot.publish(fixture(2)));
        assert!(old.upgrade().is_none());
        assert_eq!((slot.samples, slot.changes), (3, 2));
        assert_eq!(slot.frame.unwrap().jpeg, fixture(2).jpeg);
    }
}

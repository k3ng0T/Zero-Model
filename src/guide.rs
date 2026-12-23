//! Read-only guide. The marker lives on the UI thread and never takes input.
use crate::{
    capture::{Region, Source},
    controls,
};
use anyhow::Result;
use eframe::egui::Context;
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

type Point = (u16, u16);

fn desktop_rect(bounds: RECT, region: Region) -> Option<RECT> {
    let [x, y, r, b] = region.edges;
    let [w, h] = region.size;
    if w != bounds.right.abs_diff(bounds.left) || h != bounds.bottom.abs_diff(bounds.top) {
        return None;
    }
    Some(RECT {
        left: bounds.left + x as i32,
        top: bounds.top + y as i32,
        right: bounds.left + r as i32,
        bottom: bounds.top + b as i32,
    })
}
fn normalize(rect: RECT, el: RECT) -> Option<Point> {
    if el.left < rect.left
        || el.top < rect.top
        || el.right > rect.right
        || el.bottom > rect.bottom
        || el.right <= el.left
        || el.bottom <= el.top
    {
        return None;
    }
    let center = |a, b, lo, hi| ((a + b - 2 * lo) * 500 / (hi - lo)) as u16;
    Some((
        center(el.left, el.right, rect.left, rect.right),
        center(el.top, el.bottom, rect.top, rect.bottom),
    ))
}
fn physical(rect: RECT, (x, y): Point) -> POINT {
    let position = |a: i32, b: i32, k: u16| a + ((b - a) * i32::from(k) / 1000).min(b - a - 1);
    POINT {
        x: position(rect.left, rect.right, x),
        y: position(rect.top, rect.bottom, y),
    }
}

struct Layer(HWND);
impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
impl Layer {
    fn ring(size: i32, stroke: i32, white: bool) -> Result<Self> {
        unsafe {
            let window = Self(CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WINDOW_STYLE(if white { 6 } else { 4 }),
                0,
                0,
                size,
                size,
                None,
                None,
                None,
                None,
            )?);
            SetLayeredWindowAttributes(window.0, COLORREF(0), 255, LWA_ALPHA)?;
            SetWindowDisplayAffinity(window.0, WDA_EXCLUDEFROMCAPTURE)?;
            let outer = CreateEllipticRgn(0, 0, size, size);
            let inner = CreateEllipticRgn(stroke, stroke, size - stroke, size - stroke);
            let valid = !outer.is_invalid()
                && !inner.is_invalid()
                && CombineRgn(outer, outer, inner, RGN_DIFF).0 != 0;
            let _ = DeleteObject(inner);
            if !valid || SetWindowRgn(window.0, outer, false) == 0 {
                let _ = DeleteObject(outer);
                anyhow::bail!("Не удалось нарисовать метку")
            }
            Ok(window)
        }
    }
    fn move_to(&self, pt: POINT, radius: i32) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.0,
                HWND_TOPMOST,
                pt.x - radius,
                pt.y - radius,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(())
    }
}
struct Ring {
    dark: Layer,
    light: Layer,
    radius: i32,
    center: Option<POINT>,
}
impl Ring {
    fn at(slot: &mut Option<Self>, pt: POINT, r: i32) -> Result<()> {
        if slot.as_ref().is_none_or(|s| s.radius != r) {
            *slot = Some(Self {
                dark: Layer::ring(2 * r, 7, false)?,
                light: Layer::ring(2 * r - 4, 3, true)?,
                radius: r,
                center: None,
            });
        }
        let ring = slot.as_mut().unwrap();
        if ring.center != Some(pt) {
            ring.dark.move_to(pt, r)?;
            ring.light.move_to(pt, r - 2)?;
            ring.center = Some(pt)
        }
        Ok(())
    }
}

type Hit = Result<(RECT, i32)>;
struct Lookup {
    tx: SyncSender<()>,
    rx: Receiver<Hit>,
    role: Option<i32>,
    pending: bool,
    last: Option<Instant>,
    bounds: Option<RECT>,
    requested_in: Option<RECT>,
}
impl Lookup {
    fn new(source: Source, name: String, ctx: Context) -> Self {
        let (tx, work) = mpsc::sync_channel(1);
        let (reply, rx) = mpsc::sync_channel(1);
        // A stalled application must never block the UI or accumulate a queue.
        std::thread::spawn(move || {
            while work.recv().is_ok() {
                if reply.send(controls::marker(&source, &name)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            tx,
            rx,
            role: None,
            pending: false,
            last: None,
            bounds: None,
            requested_in: None,
        }
    }
    fn poll(&mut self, rect: RECT, now: Instant) -> Option<Point> {
        // Check the previous request before a retry resets its timestamp.
        // Discard delayed replies even if the window moved away and back.
        if self.requested_in != Some(rect)
            || self
                .last
                .is_some_and(|t| now.duration_since(t) > Duration::from_secs(1))
        {
            self.bounds = None;
            self.requested_in = None;
        }
        if let Ok(hit) = self.rx.try_recv() {
            self.pending = false;
            self.bounds = hit
                .ok()
                .filter(|_| self.requested_in == Some(rect))
                .and_then(|(el, role)| (*self.role.get_or_insert(role) == role).then_some(el));
        }
        if !self.pending
            && (self.requested_in.is_none()
                || self
                    .last
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(650)))
        {
            self.pending = self.tx.try_send(()).is_ok();
            self.requested_in = Some(rect);
            self.last = Some(now);
        }
        normalize(rect, self.bounds?)
    }
}

pub struct Guide {
    lookup: Option<Lookup>,
    point: Option<Point>,
    until: Instant,
    ring: Option<Ring>,
    next: Instant,
    pub note: Option<&'static str>,
}
impl Guide {
    pub fn new(source: Source, name: Option<String>, point: Option<Point>, ctx: &Context) -> Self {
        let now = Instant::now();
        Self {
            lookup: name.map(|n| Lookup::new(source, n, ctx.clone())),
            point,
            until: now + Duration::from_secs(30),
            ring: None,
            next: now,
            note: None,
        }
    }
    pub fn changed(&mut self) -> bool {
        // A named element is revalidated independently of the image rate.
        // A model coordinate has no such identity and expires with its frame.
        self.lookup.is_some() && Instant::now() < self.until
    }
    pub fn tick(&mut self, source: &Source, region: Region, ctx: &Context) -> Option<Point> {
        let now = Instant::now();
        if now >= self.until {
            self.ring = None;
            self.note = Some("Метка истекла. Задайте новый вопрос.");
            return None;
        }
        ctx.request_repaint_after(Duration::from_millis(200));
        if now < self.next {
            return self.point;
        }
        self.next = now + Duration::from_millis(180);
        self.note = None;
        let Some(rect) = source
            .bounds()
            .ok()
            .and_then(|r| desktop_rect(r, region))
            .filter(|_| source.validate().is_ok())
        else {
            self.ring = None;
            self.point = None;
            self.note = Some("Границы изменились. Нужен свежий кадр.");
            return None;
        };
        if let Some(lookup) = self.lookup.as_mut() {
            self.point = lookup.poll(rect, now)
        }
        let Some(point) = self.point else {
            self.ring = None;
            self.note = Some(
                "Ищу единственный доступный элемент. Если метка не появилась, уточните название.",
            );
            return None;
        };
        let pt = physical(rect, point);
        unsafe {
            let top = GetForegroundWindow();
            if let Source::Window { handle, .. } = source {
                if top.0 as isize != *handle || GetAncestor(WindowFromPoint(pt), GA_ROOT) != top {
                    self.ring = None;
                    self.note = Some("Для метки поверх окна вернитесь в него.");
                    return Some(point);
                }
            }
            let radius = (GetDpiForWindow(top).max(96) * 16 / 96).clamp(16, 60) as i32;
            if Ring::at(&mut self.ring, pt, radius).is_err() {
                self.ring = None;
                self.note = Some("Метка доступна только на предпросмотре.");
            }
        }
        Some(point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_lookup_cannot_restore_a_stale_marker() {
        // Simulate an unresponsive UI Automation provider using bounded channels.
        let (tx, requests) = mpsc::sync_channel(1);
        let (replies, rx) = mpsc::sync_channel(1);
        let mut lookup = Lookup {
            tx,
            rx,
            role: None,
            pending: false,
            last: None,
            bounds: None,
            requested_in: None,
        };
        let window = RECT {
            left: 0,
            top: 0,
            right: 400,
            bottom: 200,
        };
        let button = RECT {
            left: 80,
            top: 30,
            right: 120,
            bottom: 70,
        };
        let t = Instant::now();
        assert_eq!(lookup.poll(window, t), None);
        requests.try_recv().unwrap();
        assert_eq!(lookup.poll(window, t + Duration::from_millis(1100)), None);
        assert!(
            requests.try_recv().is_err(),
            "No backlog while the provider is busy"
        );
        replies.send(Ok((button, 1))).unwrap();
        let retry = t + Duration::from_millis(1200);
        assert_eq!(
            lookup.poll(window, retry),
            None,
            "Stale result must stay hidden"
        );
        assert!(lookup.role.is_none(), "A stale hit must not pin the role");
        requests.try_recv().unwrap();
        replies.send(Ok((button, 2))).unwrap();
        assert_eq!(
            lookup.poll(window, retry + Duration::from_millis(10)),
            Some((250, 250))
        );

        let next = retry + Duration::from_millis(700);
        lookup.poll(window, next);
        requests.try_recv().unwrap();
        let moved = RECT {
            left: 10,
            right: 410,
            ..window
        };
        assert_eq!(lookup.poll(moved, next + Duration::from_millis(10)), None);
        replies.send(Ok((button, 2))).unwrap();
        assert_eq!(lookup.poll(moved, next + Duration::from_millis(20)), None);
        requests.try_recv().unwrap();
        replies.send(Ok((button, 3))).unwrap();
        assert_eq!(lookup.poll(moved, next + Duration::from_millis(30)), None);
    }

    #[test]
    fn marker_obeys_crop_and_negative_monitor_origin() {
        let area = Region {
            size: [2560, 1440],
            edges: [200, 100, 2200, 1300],
        };
        let monitor = RECT {
            left: -2560,
            top: -180,
            right: 0,
            bottom: 1260,
        };
        let rect = desktop_rect(monitor, area).unwrap();
        let el = RECT {
            left: -1380,
            top: 510,
            right: -1340,
            bottom: 530,
        };
        let pt = normalize(rect, el).unwrap();
        assert_eq!(pt, (500, 500));
        assert_eq!(physical(rect, pt), POINT { x: -1360, y: 520 });
        assert_eq!(normalize(rect, monitor), None);
        assert!(desktop_rect(el, area).is_none());
    }
}

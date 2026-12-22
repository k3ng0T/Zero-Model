//! Windows Graphics Capture for single images and rate-limited observation. D3D11 readback adapted from Freefall
//! clients/windows/src/win/capture.rs (MIT, see docs/FREEFALL-LICENSE.txt).
use anyhow::{ensure, Context, Result};
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{factory, Interface},
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::*,
        Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*, Dxgi::IDXGIDevice, Gdi::*},
        System::{
            Threading::*,
            WinRT::{
                Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop, RoInitialize,
                RoUninitialize, RO_INIT_MULTITHREADED,
            },
        },
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Window {
        handle: isize,
        pid: u32,
        created: u64,
        title: String,
    },
    Monitor {
        handle: isize,
        bounds: RECT,
        name: String,
    },
}
impl Source {
    pub fn label(&self) -> &str {
        match self {
            Self::Window { title, .. } => title,
            Self::Monitor { name, .. } => name,
        }
    }
    pub fn bounds(&self) -> Result<RECT> {
        use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
        match self {
            Self::Monitor { bounds, .. } => Ok(*bounds),
            Self::Window { handle, .. } => {
                let mut rect = RECT::default();
                let hwnd = HWND(*handle as _);
                unsafe {
                    if DwmGetWindowAttribute(
                        hwnd,
                        DWMWA_EXTENDED_FRAME_BOUNDS,
                        (&mut rect as *mut RECT).cast(),
                        size_of::<RECT>() as u32,
                    )
                    .is_err()
                    {
                        GetWindowRect(hwnd, &mut rect)?;
                    }
                }
                ensure!(
                    rect.left < rect.right && rect.top < rect.bottom,
                    "Нет границ окна"
                );
                Ok(rect)
            }
        }
    }
    pub fn size_matches(&self, size: [u32; 2]) -> bool {
        self.bounds()
            .is_ok_and(|r| [r.right.abs_diff(r.left), r.bottom.abs_diff(r.top)] == size)
    }
    pub fn is_window(&self) -> bool {
        matches!(self, Self::Window { .. })
    }
    pub fn caption(&self) -> Result<Option<String>> {
        let Self::Window { handle, .. } = self else {
            return Ok(None);
        };
        let mut buf = [0u16; 1024];
        let len = unsafe { GetWindowTextW(HWND(*handle as _), &mut buf) } as usize;
        ensure!(
            len > 0 && len < buf.len() - 1,
            "Не удалось проверить заголовок окна"
        );
        Ok(Some(String::from_utf16_lossy(&buf[..len])))
    }
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Window {
                handle,
                pid,
                created,
                ..
            } => {
                let hwnd = HWND(*handle as _);
                ensure!(
                    usable(hwnd) && identity(hwnd)? == (*pid, *created),
                    "Окно закрыто, свёрнуто или изменилось. Выберите его заново."
                );
            }
            Self::Monitor { handle, bounds, .. } => ensure!(
                monitor(HMONITOR(*handle as _)).as_ref() == Some(bounds),
                "Конфигурация мониторов изменилась. Обновите список."
            ),
        }
        Ok(())
    }
}
fn usable(window: HWND) -> bool {
    unsafe {
        IsWindowVisible(window).as_bool()
            && !IsIconic(window).as_bool()
            && GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
    }
}
pub(crate) fn identity(hwnd: HWND) -> Result<(u32, u64)> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        ensure!(
            pid != 0 && pid != std::process::id(),
            "Не удалось определить внешнее окно"
        );
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
        let created = created_at(handle);
        let _ = CloseHandle(handle);
        Ok((pid, created?))
    }
}
pub(crate) fn created_at(handle: HANDLE) -> Result<u64> {
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            handle,
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )?
    }
    Ok(((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64)
}
fn monitor(handle: HMONITOR) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(handle, &mut info) }
        .as_bool()
        .then_some(info.rcMonitor)
}
pub fn sources() -> Result<Vec<Source>> {
    // Both Windows enumerators invoke these callbacks synchronously.
    unsafe extern "system" fn window(w: HWND, p: LPARAM) -> BOOL {
        if usable(w) {
            let mut title = [0; 256];
            let len = GetWindowTextW(w, &mut title);
            if len > 0 {
                if let Ok((pid, created)) = identity(w) {
                    let title = String::from_utf16_lossy(&title[..len as usize]);
                    let out = &mut *(p.0 as *mut Vec<Source>);
                    out.push(Source::Window {
                        handle: w.0 as isize,
                        pid,
                        created,
                        title,
                    });
                }
            }
        }
        BOOL(1)
    }
    unsafe extern "system" fn display(m: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> BOOL {
        if let Some(bounds) = monitor(m) {
            let out = &mut *(p.0 as *mut Vec<Source>);
            let name = format!(
                "Монитор {} · {} × {} · весь экран",
                out.len() + 1,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top
            );
            out.push(Source::Monitor {
                handle: m.0 as isize,
                bounds,
                name,
            });
        }
        BOOL(1)
    }
    let mut out = Vec::<Source>::new();
    let ptr = LPARAM((&mut out as *mut Vec<Source>) as isize);
    unsafe {
        EnumDisplayMonitors(None, None, Some(display), ptr).ok()?;
        EnumWindows(Some(window), ptr)?;
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub size: [u32; 2],
    // Half-open pixel bounds in the original capture, never in UI points.
    pub edges: [u32; 4],
}
impl Region {
    pub fn full(size: [u32; 2]) -> Self {
        Self {
            size,
            edges: [0, 0, size[0], size[1]],
        }
    }
    pub fn cut(self, from: [f32; 2], to: [f32; 2]) -> Result<Self> {
        let [x, y, r, b] = self.edges;
        let coord = |a: u32, z: u32, k: f32| a + ((z - a) as f32 * k.clamp(0., 1.)).round() as u32;
        let [x1, y1] = [coord(x, r, from[0]), coord(y, b, from[1])];
        let [x2, y2] = [coord(x, r, to[0]), coord(y, b, to[1])];
        let cut = Self {
            size: self.size,
            edges: [x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)],
        };
        cut.validate(self.size)?;
        ensure!(
            x1.abs_diff(x2) >= 16 && y1.abs_diff(y2) >= 16,
            "Выделите область хотя бы 16 × 16 пикселей"
        );
        Ok(cut)
    }
    fn validate(self, size: [u32; 2]) -> Result<()> {
        let [x, y, r, b] = self.edges;
        ensure!(
            self.size == size && x < r && y < b && r <= size[0] && b <= size[1],
            "Размер источника изменился. Выберите область заново."
        );
        Ok(())
    }
}

pub struct Frame {
    pub jpeg: Vec<u8>,
    pub preview: Arc<eframe::egui::ColorImage>,
    pub time: Instant,
    pub caption: Option<String>,
    pub region: Region,
}
impl Frame {
    // The continuous path keeps pixels only. JPEG work is reserved for inference.
    pub fn encoded(self: &Arc<Self>) -> Result<Arc<Self>> {
        if !self.jpeg.is_empty() {
            return Ok(self.clone());
        }
        let [w, h] = self.preview.size;
        let mut rgb = Vec::with_capacity(w * h * 3);
        for px in &self.preview.pixels {
            rgb.extend_from_slice(&px.to_array()[..3]);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 87).encode(
            &rgb,
            w as u32,
            h as u32,
            image::ExtendedColorType::Rgb8,
        )?;
        Ok(Arc::new(Frame {
            jpeg,
            preview: self.preview.clone(),
            time: self.time,
            caption: self.caption.clone(),
            region: self.region,
        }))
    }
}

fn pixels(
    raw: &[u8],
    pitch: usize,
    w: usize,
    h: usize,
    limit: usize,
) -> Result<eframe::egui::ColorImage> {
    ensure!(
        w > 0
            && h > 0
            && w <= 16384
            && h <= 16384
            && pitch >= w * 4
            && raw.len() >= (h - 1) * pitch + w * 4,
        "Неверный размер видеокадра"
    );
    let side = w.max(h).max(limit);
    let width = (w * limit / side).max(1);
    let height = (h * limit / side).max(1);
    let mut image = eframe::egui::ColorImage::new([width, height], eframe::egui::Color32::BLACK);
    let mut lit = false;
    for (row, line) in image.pixels.chunks_exact_mut(width).enumerate() {
        let start = (row * h / height) * pitch;
        for (col, px) in line.iter_mut().enumerate() {
            let i = start + (col * w / width) * 4;
            lit |= raw[i].max(raw[i + 1]).max(raw[i + 2]) > 4;
            *px = eframe::egui::Color32::from_rgb(raw[i + 2], raw[i + 1], raw[i]);
        }
    }
    ensure!(
        lit,
        "Кадр чёрный. Проверьте, доступно ли содержимое для захвата."
    );
    Ok(image)
}

#[cfg(test)]
fn encode(raw: &[u8], pitch: usize, w: usize, h: usize) -> Result<Frame> {
    let p = Arc::new(Frame {
        jpeg: vec![],
        preview: Arc::new(pixels(raw, pitch, w, h, 1600)?),
        time: Instant::now(),
        caption: None,
        region: Region::full([w as u32, h as u32]),
    });
    Arc::try_unwrap(p.encoded()?).map_err(|_| anyhow::anyhow!("Shared test frame"))
}

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
struct Session(GraphicsCaptureSession, Direct3D11CaptureFramePool);
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.Close();
        let _ = self.1.Close();
    }
}
// Bind the capture item and D3D device to one worker. Close the session
// before releasing the native device and uninitializing the WinRT apartment.
struct Camera {
    session: Option<Session>,
    staging: Option<(u32, u32, ID3D11Texture2D)>,
    item: GraphicsCaptureItem,
    native: IDirect3DDevice,
    dev: ID3D11Device,
    context: ID3D11DeviceContext,
    size: [u32; 2],
    limited: bool,
    dirty: bool,
    last_read: Instant,
    _runtime: Runtime,
}
fn dimensions(item: &GraphicsCaptureItem) -> Result<[u32; 2]> {
    let size = item.Size()?;
    ensure!(
        size.Width > 0
            && size.Height > 0
            && size.Width <= 16384
            && size.Height <= 16384
            && i64::from(size.Width) * i64::from(size.Height) <= 36_000_000,
        "Размер изображения вне допустимого диапазона"
    );
    Ok([size.Width as u32, size.Height as u32])
}

impl Camera {
    fn new(source: &Source) -> Result<Self> {
        source.validate()?;
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        let _runtime = Runtime;
        ensure!(
            GraphicsCaptureSession::IsSupported()?,
            "Захват Windows недоступен на этом устройстве"
        );
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe {
            match source {
                Source::Window { handle, .. } => interop.CreateForWindow(HWND(*handle as _))?,
                Source::Monitor { handle, .. } => {
                    interop.CreateForMonitor(HMONITOR(*handle as _))?
                }
            }
        };
        source.validate()?;

        let mut dev = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut context),
            )?;
        }
        let dev = dev.context("Нет устройства D3D11")?;
        let context = context.context("Нет контекста D3D11")?;
        let lock: ID3D11Multithread = context.cast()?;
        let _ = unsafe { lock.SetMultithreadProtected(true) };
        let native: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)? }.cast()?;

        Ok(Self {
            session: None,
            staging: None,
            item,
            native,
            dev,
            context,
            size: [0, 0],
            limited: false,
            dirty: false,
            last_read: Instant::now(),
            _runtime,
        })
    }
    fn read(
        &mut self,
        source: &Source,
        area: Option<Region>,
        interval: Option<Duration>,
        limit: usize,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<Arc<Frame>>> {
        use std::sync::atomic::Ordering;
        source.validate()?;
        let caption = source.caption()?;
        let size = dimensions(&self.item)?;
        let region = area.unwrap_or_else(|| Region::full(size));
        region.validate(size)?;
        let fresh = self.session.is_none() || self.size != size;
        if fresh {
            self.session = None;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &self.native,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                1,
                windows::Graphics::SizeInt32 {
                    Width: size[0] as i32,
                    Height: size[1] as i32,
                },
            )?;
            let active = Session(pool.CreateCaptureSession(&self.item)?, pool);
            let _ = active.0.SetIsCursorCaptureEnabled(false);
            self.limited = interval.is_some_and(|dt| {
                active
                    .0
                    .SetMinUpdateInterval(windows::Foundation::TimeSpan {
                        Duration: (dt.as_micros() * 10) as i64,
                    })
                    .is_ok()
            });
            ensure!(!stop.load(Ordering::Acquire), "Захват остановлен");
            self.dirty = self.limited
                && area.is_some()
                && active
                    .0
                    .SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly)
                    .is_ok();
            active.0.StartCapture()?;
            self.size = size;
            self.session = Some(active);
        }
        let active = self.session.as_ref().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let frame = loop {
            ensure!(!stop.load(Ordering::Acquire), "Захват остановлен");
            match active.1.TryGetNextFrame() {
                Ok(f) => break f,
                // No new content on a static window. Do not map a texture or wake egui.
                Err(e) if e.code() != windows::core::Error::empty().code() => return Err(e.into()),
                Err(_) if !fresh => return Ok(None),
                Err(_) => {}
            }
            ensure!(
                Instant::now() < deadline,
                "Windows не вернула кадр. Проверьте доступ к окну."
            );
            thread::sleep(Duration::from_millis(12));
        };
        let captured_at = timestamp(&frame);
        let content = frame.ContentSize()?;
        if content.Width as u32 != size[0] || content.Height as u32 != size[1] {
            frame.Close()?;
            self.session = None;
            ensure!(
                interval.is_some() && area.is_none(),
                "Размер окна изменился. Повторите захват."
            );
            return Ok(None);
        }
        if self.dirty
            && !fresh
            && self.last_read.elapsed() < Duration::from_secs(2)
            && crop_unchanged(&frame, region)
        {
            frame.Close()?;
            return Ok(None);
        }
        self.last_read = Instant::now();
        let surface: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { surface.GetInterface()? };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        let [x, y, r, b] = region.edges;
        let (w, h) = (r - x, b - y);
        ensure!(desc.Width >= r && desc.Height >= b, "Неполный кадр");
        if !self
            .staging
            .as_ref()
            .is_some_and(|(a, b, _)| (*a, *b) == (w, h))
        {
            desc.Width = w;
            desc.Height = h;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            let mut copy = None;
            unsafe { self.dev.CreateTexture2D(&desc, None, Some(&mut copy))? };
            self.staging = Some((w, h, copy.context("Не удалось подготовить изображение")?));
        }
        let copy = &self.staging.as_ref().unwrap().2;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        let rect = D3D11_BOX {
            left: x,
            top: y,
            right: r,
            bottom: b,
            front: 0,
            back: 1,
        };
        unsafe {
            self.context
                .CopySubresourceRegion(copy, 0, 0, 0, 0, &texture, 0, Some(&rect));
            self.context
                .Map(copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        }
        let pitch = map.RowPitch as usize;
        let (w, h) = (w as usize, h as usize);
        let result = if !map.pData.is_null() && pitch >= w * 4 {
            // No trailing padding is guaranteed after the last pixel.
            let bytes = unsafe {
                std::slice::from_raw_parts(map.pData.cast::<u8>(), (h - 1) * pitch + w * 4)
            };
            pixels(bytes, pitch, w, h, limit)
        } else {
            Err(anyhow::anyhow!("Нет пикселей для чтения"))
        };
        unsafe { self.context.Unmap(copy, 0) };
        frame.Close()?;
        // Older Windows cannot throttle WGC. Stop the producer between snapshots.
        if !self.limited {
            self.session = None
        }
        source.validate()?;
        ensure!(
            source.caption()? == caption,
            "Окно изменилось во время захвата. Повторите запрос."
        );
        Ok(Some(Arc::new(Frame {
            jpeg: Vec::new(),
            preview: Arc::new(result?),
            time: captured_at,
            caption,
            region,
        })))
    }
}

// Dirty rectangles are an optimization hint only. Read a full crop periodically
// and fall back to pixels whenever the OS cannot give us reliable bounds.
fn crop_unchanged(frame: &Direct3D11CaptureFrame, region: Region) -> bool {
    let Ok(changes) = frame.DirtyRegions() else {
        return false;
    };
    let Ok(n) = changes.Size() else { return false };
    if !(1..=64).contains(&n) {
        return false;
    }
    let [x, y, right, bottom] = region.edges.map(|v| v as i32);
    (0..n).all(|i| {
        changes.GetAt(i).is_ok_and(|r| {
            r.Width > 0
                && r.Height > 0
                && (r.X >= right
                    || r.Y >= bottom
                    || r.X.saturating_add(r.Width) <= x
                    || r.Y.saturating_add(r.Height) <= y)
        })
    })
}

fn timestamp(frame: &Direct3D11CaptureFrame) -> Instant {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let (mut count, mut hz) = (0, 0);
    let now = Instant::now();
    if let Ok(t) = frame.SystemRelativeTime() {
        if unsafe {
            QueryPerformanceFrequency(&mut hz).is_ok()
                && QueryPerformanceCounter(&mut count).is_ok()
        } && hz > 0
            && t.Duration > 0
        {
            let ticks =
                (i128::from(count) * 10_000_000 / i128::from(hz) - i128::from(t.Duration)).max(0);
            return now
                .checked_sub(Duration::from_micros((ticks / 10) as u64))
                .unwrap_or(now);
        }
    }
    now
}

pub fn take(
    source: &Source,
    area: Option<Region>,
    limit: usize,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Arc<Frame>> {
    let mut camera = Camera::new(source)?;
    camera
        .read(source, area, None, limit, stop)?
        .context("Нет свежего кадра")
}

mod stream;
pub use stream::Stream;

#[cfg(test)]
pub fn fixture(index: u8) -> Arc<Frame> {
    Arc::new(encode(&[10, index * 50, 230, 255].repeat(64 * 48), 64 * 4, 64, 48).unwrap())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_game_capture_shrinks_pixels_but_keeps_window_coordinates() {
        use crate::vision::{Mode, Screen};
        let raw = [40, 80, 120, 255].repeat(1920 * 1080);
        for mode in [Mode::Background, Mode::Drive] {
            let mut screen = Screen {
                mode,
                ..Default::default()
            };
            assert!(screen.stream.is_none());
            let p = pixels(&raw, 1920 * 4, 1920, 1080, screen.capture_limit()).unwrap();
            let frame = Arc::new(Frame {
                jpeg: vec![],
                time: Instant::now(),
                preview: Arc::new(p),
                caption: None,
                region: Region::full([1920, 1080]),
            });
            let image = frame.encoded().unwrap();
            assert_eq!(image.preview.size, [960, 540]);
            assert_eq!(image.region.edges, [0, 0, 1920, 1080]);
            assert_eq!(image::load_from_memory(&image.jpeg).unwrap().width(), 960);
            screen.task_details = true;
            let large = pixels(&raw, 1920 * 4, 1920, 1080, screen.capture_limit()).unwrap();
            assert_eq!(large.size, [1600, 900]);
            assert_eq!(image.preview.pixels.len() * 100, large.pixels.len() * 36);
        }
        assert_eq!(Screen::default().capture_limit(), 1600);
    }
    #[test]
    fn crop_is_bounded_and_fails_closed_on_resize() {
        let full = Region::full([1920, 1080]);
        let area = full.cut([0.75, 0.75], [0.25, 0.25]).unwrap();
        assert_eq!(area.edges, [480, 270, 1440, 810]);
        assert_eq!(area.cut([-1., -1.], [2., 2.]).unwrap(), area);
        assert!(area.validate([1920, 1081]).is_err());
        assert!(full.cut([0.5, 0.5], [0.501, 0.6]).is_err());
    }
    #[test]
    fn game_preview_respects_limit_without_encoding_jpeg() {
        let p = pixels(
            &[20, 30, 40, 255].repeat(1920 * 12),
            1920 * 4,
            1920,
            12,
            960,
        )
        .unwrap();
        assert_eq!(p.size, [960, 6]);
        let frame = Arc::new(Frame {
            jpeg: vec![],
            time: Instant::now(),
            preview: Arc::new(p),
            caption: None,
            region: Region::full([1920, 12]),
        });
        let sent = frame.encoded().unwrap();
        assert!(frame.jpeg.is_empty() && !sent.jpeg.is_empty());
        assert!(Arc::ptr_eq(&sent.preview, &frame.preview));
    }
    #[test]
    fn rows_skip_padding_and_swap_channels() {
        let a = encode(&[1, 2, 3, 255, 99, 99, 99, 99, 4, 5, 6, 255], 8, 1, 2).unwrap();
        assert_eq!(a.preview.pixels[1].to_array(), [6, 5, 4, 255]);
        assert_eq!(image::load_from_memory(&a.jpeg).unwrap().height(), 2);
    }
    #[test]
    fn full_hd_frame_is_downscaled_in_memory() {
        let mut pixels = vec![0u8; 1920 * 1080 * 4];
        for (n, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (n % 1920, n / 1920);
            pixel.copy_from_slice(&[x as u8, (y / 8) as u8, ((x ^ y) / 4) as u8, 255]);
        }
        let started = Instant::now();
        let frame = encode(&pixels, 1920 * 4, 1920, 1080).unwrap();
        eprintln!(
            "1080p BGRA -> 1600x900 JPEG + preview, {:?}, {} bytes",
            started.elapsed(),
            frame.jpeg.len()
        );
        assert_eq!(frame.preview.size, [1600, 900]);
        let loaded = image::load_from_memory(&frame.jpeg).unwrap();
        assert_eq!((loaded.width(), loaded.height()), (1600, 900));
    }
    #[test]
    fn bounded_and_no_black_frame() {
        assert!(encode(&[0; 16], 8, 2, 2).is_err());
        assert!(encode(&[1; 11], 8, 2, 2).is_err());
        assert_eq!(
            encode(&[8; 12800], 12800, 3200, 1).unwrap().preview.size,
            [1600, 1]
        );
    }
}

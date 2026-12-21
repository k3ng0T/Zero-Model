//! One-shot Windows Graphics Capture. D3D11 readback adapted from Freefall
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
        let mut created = FILETIME::default();
        let times = GetProcessTimes(
            handle,
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        );
        let _ = CloseHandle(handle);
        times?;
        Ok((
            pid,
            ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64,
        ))
    }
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

pub struct Frame {
    pub jpeg: Vec<u8>,
    pub preview: Arc<eframe::egui::ColorImage>,
    pub time: Instant,
    pub caption: Option<String>,
}

fn encode(raw: &[u8], pitch: usize, w: usize, h: usize) -> Result<Frame> {
    ensure!(
        w > 0
            && h > 0
            && w <= 16384
            && h <= 16384
            && pitch >= w * 4
            && raw.len() >= (h - 1) * pitch + w * 4,
        "Неверный размер видеокадра"
    );
    let side = w.max(h).max(1600);
    let width = (w * 1600 / side).max(1);
    let height = (h * 1600 / side).max(1);
    // Sample the staging texture directly; avoid a second 4K BGRA allocation.
    let mut rgb = Vec::with_capacity(width * height * 3);
    for row in 0..height {
        let start = (row * h / height) * pitch;
        for col in 0..width {
            let i = start + (col * w / width) * 4;
            rgb.extend_from_slice(&[raw[i + 2], raw[i + 1], raw[i]]);
        }
    }
    ensure!(
        rgb.iter().any(|v| *v > 4),
        "Кадр чёрный. Проверьте, доступно ли содержимое для захвата."
    );
    let mut jpeg = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 87).encode(
        &rgb,
        width as u32,
        height as u32,
        image::ExtendedColorType::Rgb8,
    )?;
    let preview = eframe::egui::ColorImage::from_rgb([width, height], &rgb);
    Ok(Frame {
        jpeg,
        preview: Arc::new(preview),
        time: Instant::now(),
        caption: None,
    })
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
pub fn take(source: &Source) -> Result<Arc<Frame>> {
    source.validate()?;
    let caption = source.caption()?;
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
            Source::Monitor { handle, .. } => interop.CreateForMonitor(HMONITOR(*handle as _))?,
        }
    };
    source.validate()?;
    let size = item.Size()?;
    ensure!(
        size.Width > 0
            && size.Height > 0
            && size.Width <= 16384
            && size.Height <= 16384
            && i64::from(size.Width) * i64::from(size.Height) <= 36_000_000,
        "Размер изображения вне допустимого диапазона"
    );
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
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &native,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        1,
        size,
    )?;
    let active = Session(pool.CreateCaptureSession(&item)?, pool);
    let _ = active.0.SetIsCursorCaptureEnabled(false);
    active.0.StartCapture()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let frame = loop {
        if let Ok(f) = active.1.TryGetNextFrame() {
            break f;
        }
        ensure!(
            Instant::now() < deadline,
            "Windows не вернула кадр. Проверьте доступ к окну."
        );
        thread::sleep(Duration::from_millis(12));
    };
    let captured_at = Instant::now();
    let content = frame.ContentSize()?;
    ensure!(
        content.Width == size.Width && content.Height == size.Height,
        "Размер окна изменился. Повторите захват."
    );
    let surface: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    let texture: ID3D11Texture2D = unsafe { surface.GetInterface()? };
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    let (w, h) = (size.Width as usize, size.Height as usize);
    ensure!(
        desc.Width as usize >= w && desc.Height as usize >= h,
        "Неполный кадр"
    );
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    desc.BindFlags = 0;
    desc.MiscFlags = 0;
    let mut copy = None;
    unsafe { dev.CreateTexture2D(&desc, None, Some(&mut copy))? };
    let copy = copy.context("Не удалось подготовить изображение")?;
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context.CopyResource(&copy, &texture);
        context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
    }
    // D3D guarantees a row pitch but no trailing padding after the last pixel.
    let pitch = map.RowPitch as usize;
    let result = if !map.pData.is_null() && pitch >= w * 4 {
        let bytes =
            unsafe { std::slice::from_raw_parts(map.pData.cast::<u8>(), (h - 1) * pitch + w * 4) };
        encode(bytes, pitch, w, h)
    } else {
        Err(anyhow::anyhow!("Нет пикселей для чтения"))
    };
    unsafe { context.Unmap(&copy, 0) };
    frame.Close()?;
    source.validate()?;
    ensure!(
        source.caption()? == caption,
        "Окно изменилось во время захвата. Повторите запрос."
    );
    let mut result = result?;
    result.caption = caption;
    result.time = captured_at;
    Ok(Arc::new(result))
}

#[cfg(test)]
pub fn fixture(index: u8) -> Arc<Frame> {
    Arc::new(encode(&[10, index * 50, 230, 255].repeat(64 * 48), 64 * 4, 64, 48).unwrap())
}
#[cfg(test)]
mod tests {
    use super::*;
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

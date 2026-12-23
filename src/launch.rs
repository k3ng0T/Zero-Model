//! One bounded launch observation. No desktop polling before/after this call.
use crate::{capture, desktop};
use anyhow::{bail, ensure, Result};
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, VARIANT},
    Win32::{
        Foundation::*,
        System::Threading::*,
        UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*},
    },
};

type Process = (u32, u64);
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Window {
    handle: isize,
    owner: Process,
    minimized: bool,
    active: bool,
}
impl Window {
    fn same(&self, other: &Self) -> bool {
        self.handle == other.handle && self.owner == other.owner
    }
}
#[derive(Debug, PartialEq)]
enum Observation {
    New(Window),
    Active(Window),
    Existing,
    Minimized,
    Multiple,
    TrayHint,
    NoWindow,
}

fn classify(before: &[Window], after: &[Window], tray_hint: bool) -> Observation {
    let one = match after {
        [] => {
            return if tray_hint {
                Observation::TrayHint
            } else {
                Observation::NoWindow
            }
        }
        [one] => *one,
        _ => return Observation::Multiple,
    };
    if one.minimized {
        return Observation::Minimized;
    }
    if !before.iter().any(|w| one.same(w)) {
        Observation::New(one)
    } else if one.active {
        Observation::Active(one)
    } else {
        Observation::Existing
    }
}

fn matches_exe(label: &str, exe: &str) -> bool {
    let name = exe.strip_suffix(".exe").unwrap_or(exe);
    let label = label.to_lowercase();
    if name == label {
        return true;
    }
    match label.as_str() {
        "calculator" | "калькулятор" => matches!(name, "calculatorapp" | "calc"),
        "paint" => name == "mspaint",
        "блокнот" => name == "notepad",
        "проводник" => name == "explorer",
        "telegram desktop" | "телеграм" => name == "telegram",
        "visual studio code" | "vs code" => name == "code",
        "microsoft edge" => name == "msedge",
        "google chrome" => name == "chrome",
        "mozilla firefox" => name == "firefox",
        "spotify music" => name == "spotify",
        _ => false,
    }
}
fn windows(label: &str, started: Option<Process>) -> Result<Vec<Window>> {
    unsafe extern "system" fn gather(hwnd: HWND, p: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd).as_bool()
            && GetWindowTextLengthW(hwnd) > 0
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && hwnd != GetShellWindow()
        {
            (&mut *(p.0 as *mut Vec<HWND>)).push(hwnd);
        }
        BOOL(1)
    }
    let mut candidates = Vec::<HWND>::new();
    unsafe {
        EnumWindows(
            Some(gather),
            LPARAM((&mut candidates as *mut Vec<HWND>) as isize),
        )?;
    }
    let active = desktop::foreground();
    let mut out = Vec::new();
    for hwnd in candidates {
        let handle = hwnd.0 as isize;
        let Ok(owner) = capture::identity(hwnd) else {
            continue;
        };
        if Some(owner) != started
            && !desktop::executable(handle).is_ok_and(|exe| matches_exe(label, &exe))
        {
            continue;
        }
        out.push(Window {
            handle,
            owner,
            minimized: unsafe { IsIconic(hwnd).as_bool() },
            active: handle == active,
        });
        if out.len() > 1 {
            break;
        }
    }
    Ok(out)
}

fn ui_ready(w: Window) -> bool {
    let hwnd = HWND(w.handle as _);
    if capture::identity(hwnd).ok() != Some(w.owner) {
        return false;
    }
    unsafe {
        let Ok(uia) = crate::controls::automation() else {
            return false;
        };
        let Ok(root) = uia.ElementFromHandle(hwnd) else {
            return false;
        };
        root.CurrentProcessId().ok() == Some(w.owner.0 as i32)
            && root.CurrentIsEnabled().is_ok_and(|v| v.as_bool())
            && root.CurrentIsOffscreen().is_ok_and(|v| !v.as_bool())
    }
}

// A matching notification icon is only a hint. Never attach to it or click it.
fn tray_hint(label: &str) -> bool {
    unsafe {
        let Ok(uia) = crate::controls::automation() else {
            return false;
        };
        let Ok(condition) = uia.CreatePropertyConditionEx(
            UIA_NamePropertyId,
            &VARIANT::from(label),
            PropertyConditionFlags_IgnoreCase,
        ) else {
            return false;
        };
        let tray = FindWindowW(w!("Shell_TrayWnd"), None)
            .and_then(|h| FindWindowExW(h, None, w!("TrayNotifyWnd"), None));
        [
            tray,
            FindWindowW(w!("NotifyIconOverflowWindow"), None),
            FindWindowW(w!("TopLevelWindowForOverflowXamlIsland"), None),
        ]
        .into_iter()
        .flatten()
        .any(|hwnd| {
            uia.ElementFromHandle(hwnd)
                .and_then(|root| root.FindFirst(TreeScope_Descendants, &condition))
                .is_ok()
        })
    }
}

fn process_identity(handle: HANDLE) -> Option<Process> {
    if handle.is_invalid() {
        return None;
    }
    unsafe {
        let pid = GetProcessId(handle);
        let started = capture::created_at(handle);
        let _ = CloseHandle(handle);
        started.ok().filter(|_| pid != 0).map(|t| (pid, t))
    }
}
pub struct Receipt {
    pub status: String,
    pub source: capture::Source,
}

pub fn open(name: &str, path: &str, cancelled: &impl Fn() -> bool) -> Result<Receipt> {
    run(name, cancelled, || unsafe {
        let target = HSTRING::from(path);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("open"),
            lpFile: windows::core::PCWSTR(target.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        ensure!(!cancelled(), "Отменено");
        ShellExecuteExW(&mut info)?;
        Ok(info.hProcess)
    })
}
pub fn run(
    label: &str,
    cancelled: &impl Fn() -> bool,
    dispatch: impl FnOnce() -> Result<HANDLE>,
) -> Result<Receipt> {
    ensure!(!cancelled(), "Отменено");
    let before = windows(label, None)?;
    ensure!(!cancelled(), "Отменено");
    let started = process_identity(dispatch()?);
    let until = Instant::now() + Duration::from_secs(4);
    let mut delay = 80;
    let mut last = None;
    loop {
        ensure!(!cancelled(), "Отменено");
        let after = windows(label, started)?;
        let expired = Instant::now() >= until;
        let state = classify(
            &before,
            &after,
            expired && after.is_empty() && tray_hint(label),
        );
        ensure!(!cancelled(), "Отменено");
        match state {
            Observation::New(w) | Observation::Active(w) => {
                // Require two matching observations so a splash window is less
                // likely to be mistaken for the target. Never reuse a bare PID.
                if last == Some(w) && ui_ready(w) {
                    ensure!(!cancelled(), "Отменено");
                    let status = if matches!(state, Observation::New(_)) {
                        "Новое окно доступно"
                    } else {
                        "Уже открытое окно активно"
                    };
                    let mut source = capture::Source::Window {
                        handle: w.handle,
                        pid: w.owner.0,
                        created: w.owner.1,
                        title: String::new(),
                    };
                    source.validate()?;
                    let caption = source.caption()?.unwrap_or_default();
                    if let capture::Source::Window { title, .. } = &mut source {
                        *title = caption;
                    }
                    return Ok(Receipt {
                        status: format!("{status} · {label}"),
                        source,
                    });
                }
                last = Some(w);
                if expired {
                    bail!(
                        "Запуск передан Windows. Окно есть, готовность интерфейса не подтверждена."
                    )
                }
            }
            Observation::Multiple => {
                bail!("У «{label}» несколько окон. Выберите нужное на панели «Экран». Повторного запуска не будет.")
            }
            Observation::Minimized if expired => {
                bail!("«{label}» свёрнуто. Разверните окно вручную.")
            }
            Observation::Existing if expired => {
                bail!("Окно «{label}» уже существовало. Переключение не подтверждено.")
            }
            Observation::TrayHint => {
                bail!(
                    "Окна нет. В трее найден одноимённый значок «{label}». Проверьте его вручную."
                )
            }
            Observation::NoWindow if expired => {
                bail!("Запуск «{label}» передан Windows. За 4 с не удалось подтвердить окно, повтора не будет.")
            }
            _ => last = None,
        }
        let next = (Instant::now() + Duration::from_millis(delay)).min(until);
        while Instant::now() < next {
            ensure!(!cancelled(), "Отменено");
            thread::sleep(
                next.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50)),
            );
        }
        delay = (delay * 2).min(650);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_identity_includes_creation_time_and_never_assumes_tray() {
        let a = Window {
            handle: 1,
            owner: (10, 100),
            minimized: false,
            active: true,
        };
        let b = Window {
            owner: (10, 200),
            ..a
        };
        assert_eq!(classify(&[a], &[b], false), Observation::New(b));
        assert_eq!(classify(&[a], &[a], false), Observation::Active(a));
        assert_eq!(
            classify(&[a], &[Window { active: false, ..a }], false),
            Observation::Existing
        );
        assert_eq!(
            classify(
                &[a],
                &[Window {
                    minimized: true,
                    ..a
                }],
                false
            ),
            Observation::Minimized
        );
        assert_eq!(classify(&[], &[a, b], false), Observation::Multiple);
        assert_eq!(classify(&[], &[], false), Observation::NoWindow);
        assert_eq!(classify(&[], &[], true), Observation::TrayHint);
        assert!(matches_exe("Calculator", "calculatorapp.exe"));
        assert!(!matches_exe("Calculator", "calculatorapp2.exe"));
    }
    #[test]
    fn cancelled_launch_skips_observation_and_dispatch() {
        assert!(run("Synthetic", &|| true, || panic!("no launch")).is_err());
    }
}

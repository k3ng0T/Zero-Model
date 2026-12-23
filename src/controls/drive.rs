//! A Drive grant is a single gesture, never a stream of unpaired input.
use super::*;
use crate::desktop;
use crate::vision::Mode;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, POINT},
    Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
    System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Grant {
    Background,
    Drive(u32),
}
impl Grant {
    pub fn new(mode: Mode) -> Result<Self> {
        match mode {
            Mode::Background => Ok(Self::Background),
            Mode::Drive => Ok(Self::Drive(last_input()?)),
            _ => bail!("Режим только для просмотра"),
        }
    }
    pub(super) fn matches(self, mode: Mode) -> bool {
        matches!(
            (self, mode),
            (Self::Background, Mode::Background) | (Self::Drive(_), Mode::Drive)
        )
    }
}

fn last_input() -> Result<u32> {
    let mut state = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetLastInputInfo(&mut state).ok()? }
    Ok(state.dwTime)
}

fn idle() -> bool {
    // Only test whether any button is held, never record keyboard content.
    !(1..=254).any(|vk| desktop::down(VIRTUAL_KEY(vk)))
}

#[derive(Debug)]
pub struct Watch {
    hwnd: isize,
    stamp: u32,
}
impl Watch {
    fn valid(&self, window: isize, stamp: u32, free: bool) -> bool {
        window == self.hwnd && self.stamp == stamp && free
    }
    pub fn check(&self) -> Result<()> {
        ensure!(self.valid(desktop::foreground(),last_input()?,idle()),"Drive остановлен. Изменилось окно или обнаружен ручной ввод. Проверьте результат и повторите просьбу.");
        Ok(())
    }
}

fn forbidden(exe: &str, title: &str) -> bool {
    let title = title.to_lowercase();
    matches!(
        exe,
        "conhost.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "powershell_ise.exe"
            | "pwsh.exe"
            | "windowsterminal.exe"
            | "wt.exe"
            | "wsl.exe"
            | "bash.exe"
            | "mintty.exe"
            | "regedit.exe"
            | "credentialuibroker.exe"
            | "consent.exe"
            | "keepass.exe"
            | "1password.exe"
            | "bitwarden.exe"
    ) || [
        "terminal",
        "терминал",
        "powershell",
        "командная строка",
        "command prompt",
        "windows security",
        "безопасность windows",
        "password manager",
        "менеджер парол",
    ]
    .iter()
    .any(|v| title.contains(v))
}
pub(super) fn permitted(source: &Source) -> Result<isize> {
    source.validate()?;
    let Source::Window { handle, pid, .. } = source else {
        bail!("Выберите окно")
    };
    let title = source.caption()?.context("Нет названия окна")?;
    ensure!(
        !forbidden(&desktop::executable(*handle)?, &title),
        "В этом приложении доступны только подсказки."
    );
    unsafe {
        let hwnd = HWND(*handle as _);
        ensure!(
            IsWindowEnabled(hwnd).as_bool(),
            "Окно заблокировано диалогом"
        );
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *pid)?;
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        opened?;
        let mut elevation = TOKEN_ELEVATION::default();
        let mut bytes = 0;
        let result = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut bytes,
        );
        let _ = CloseHandle(token);
        result?;
        ensure!(
            elevation.TokenIsElevated == 0,
            "Для окна с повышенными правами доступны только подсказки"
        );
    }
    Ok(*handle)
}
pub(super) fn activate(handle: isize, stamp: u32) -> Result<Watch> {
    let watch = Watch {
        hwnd: handle,
        stamp,
    };
    let top = desktop::foreground();
    if top != handle {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(HWND(top as _), Some(&mut pid));
        }
        ensure!(
            pid == std::process::id() && idle() && last_input()? == stamp,
            "Перед началом Drive сменилось окно или был ручной ввод."
        );
        ensure!(
            unsafe { SetForegroundWindow(HWND(handle as _)).as_bool() },
            "Windows не разрешила переключение в выбранное окно. Используйте «Фон»."
        );
    }
    watch.check()?;
    Ok(watch)
}

fn center(r: RECT) -> POINT {
    POINT {
        x: r.left + (r.right - r.left) / 2,
        y: r.top + (r.bottom - r.top) / 2,
    }
}
fn axis(v: i32, start: i32, len: i32) -> Result<i32> {
    let offset = i64::from(v) - i64::from(start);
    ensure!(
        len > 0 && (0..i64::from(len)).contains(&offset),
        "Цель вне рабочего стола"
    );
    Ok(((offset * 65536 + i64::from(len) / 2) / i64::from(len)).min(65535) as i32)
}
fn mouse(dx: i32, dy: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}
fn click(pt: POINT, desktop: RECT) -> Result<[INPUT; 3]> {
    let x = axis(pt.x, desktop.left, desktop.right - desktop.left)?;
    let y = axis(pt.y, desktop.top, desktop.bottom - desktop.top)?;
    Ok([
        mouse(
            x,
            y,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        ),
        mouse(0, 0, MOUSEEVENTF_LEFTDOWN),
        mouse(0, 0, MOUSEEVENTF_LEFTUP),
    ])
}
fn text_batch(value: &str) -> Result<Vec<INPUT>> {
    ensure!(
        value.encode_utf16().count() <= 512
            && !protected_text(value)
            && !value.chars().any(char::is_control),
        "Drive допускает одну короткую строку без управляющих клавиш"
    );
    Ok(value
        .encode_utf16()
        .flat_map(|unit| {
            [
                desktop::event(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE),
                desktop::event(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]
        })
        .collect())
}
fn hit(uia: &IUIAutomation, el: &IUIAutomationElement, pt: POINT, handle: isize) -> Result<()> {
    unsafe {
        ensure!(
            GetAncestor(WindowFromPoint(pt), GA_ROOT).0 as isize == handle,
            "Цель перекрыта другим окном"
        );
        let mut node = uia.ElementFromPoint(pt)?;
        let walker = uia.ControlViewWalker()?;
        for _ in 0..8 {
            ensure!(!node.CurrentIsPassword()?.as_bool(), "Защищённое поле");
            if uia.CompareElements(&node, el)?.as_bool() {
                return Ok(());
            }
            node = walker.GetParentElement(&node)?;
        }
    }
    bail!("Указатель не попадает в проверенный элемент")
}

pub(super) fn dispatch(
    uia: &IUIAutomation,
    current: &Control,
    step: &Step,
    watch: Watch,
    check: impl Fn() -> Result<()>,
) -> Result<Watch> {
    let el = &current.element;
    let pt = center(current.bounds);
    watch.check()?;
    hit(uia, el, pt, watch.hwnd)?;
    unsafe {
        if let Step::Fill { value, .. } = step {
            let events = text_batch(value)?;
            check()?;
            watch.check()?;
            el.SetFocus()?;
            let focus = uia.GetFocusedElement()?;
            ensure!(
                uia.CompareElements(&focus, el)?.as_bool()
                    && focus.CurrentHasKeyboardFocus()?.as_bool()
                    && !focus.CurrentIsPassword()?.as_bool()
                    && focus.CurrentBoundingRectangle()? == current.bounds,
                "Поле изменилось. Ввод остановлен"
            );
            let pattern: IUIAutomationValuePattern =
                focus.GetCurrentPatternAs(UIA_ValuePatternId)?;
            ensure!(
                !pattern.CurrentIsReadOnly()?.as_bool() && pattern.CurrentValue()?.is_empty(),
                "Поле больше не пустое"
            );
            check()?;
            watch.check()?;
            desktop::send(&events)?;
        } else {
            let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let events = click(
                pt,
                RECT {
                    left,
                    top,
                    right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
                },
            )?;
            check()?;
            watch.check()?;
            ensure!(
                GetAncestor(WindowFromPoint(pt), GA_ROOT).0 as isize == watch.hwnd,
                "Цель перекрыта"
            );
            // A partial insertion ending after button-down must release the button.
            let count = SendInput(&events, size_of::<INPUT>() as i32);
            if count == 2 {
                let _ = SendInput(&events[2..], size_of::<INPUT>() as i32);
            }
            ensure!(
                count == 3,
                "Windows приняла только часть события мыши. Повтор отключён."
            );
        }
    }
    let after = Watch {
        hwnd: watch.hwnd,
        stamp: last_input()?,
    };
    after.check()?;
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_rejects_intervention_switch_and_wrong_grant() {
        let w = Watch { hwnd: 5, stamp: 80 };
        assert!(w.valid(5, 80, true));
        assert!(!w.valid(6, 80, true));
        assert!(!w.valid(5, 81, true));
        assert!(!w.valid(5, 80, false));
        assert!(!Grant::Background.matches(Mode::Drive));
        assert!(!Grant::Drive(1).matches(Mode::Background));
        assert!(Grant::new(Mode::Guide).is_err());
        assert!(forbidden("cmd.exe", "Test"));
        assert!(forbidden("code.exe", "Terminal"));
    }
    #[test]
    fn input_batches_are_balanced_and_bounded_without_dispatch() {
        let input = text_batch("Тест 🙂").unwrap();
        for pair in input.chunks_exact(2) {
            unsafe {
                let (down, up) = (pair[0].Anonymous.ki, pair[1].Anonymous.ki);
                assert_eq!(down.wScan, up.wScan);
                assert_eq!(down.dwFlags, KEYEVENTF_UNICODE);
                assert!(up.dwFlags.contains(KEYEVENTF_KEYUP));
                assert_eq!(down.wVk.0, 0);
            }
        }
        assert!(text_batch("send\n").is_err());
        assert!(text_batch(&"🙃".repeat(257)).is_err());
        let desktop = RECT {
            left: -1920,
            top: -50,
            right: 1920,
            bottom: 1030,
        };
        assert!(click(POINT { x: 1920, y: 20 }, desktop).is_err());
        let events = click(POINT { x: -960, y: 490 }, desktop).unwrap();
        unsafe {
            assert!(events[0]
                .Anonymous
                .mi
                .dwFlags
                .contains(MOUSEEVENTF_VIRTUALDESK));
            assert!(events[0].Anonymous.mi.dx < 32768);
            assert_eq!(events[1].Anonymous.mi.dwFlags, MOUSEEVENTF_LEFTDOWN);
            assert_eq!(events[2].Anonymous.mi.dwFlags, MOUSEEVENTF_LEFTUP);
        }
    }
}

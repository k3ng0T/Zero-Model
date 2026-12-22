use crate::{
    desktop::{down, foreground},
    Bus, Event, Mode,
};
use anyhow::{ensure, Result};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        System::Threading::GetCurrentThreadId,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};
const CHANGE: u32 = WM_APP + 7;
const TRAY: u32 = WM_APP + 8;
const WATCH: u32 = WM_APP + 9;
pub struct Hotkeys(pub u32);
impl Hotkeys {
    pub fn update(&self, dictate: char, assistant: char) {
        unsafe {
            let _ = PostThreadMessageW(
                self.0,
                CHANGE,
                WPARAM(dictate as usize),
                LPARAM(assistant as isize),
            );
        }
    }
    pub fn watch(&self, on: bool) {
        unsafe {
            let _ = PostThreadMessageW(self.0, WATCH, WPARAM(on as usize), LPARAM(0));
        }
    }
}
impl Drop for Hotkeys {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}
pub fn run(bus: Bus) -> Result<()> {
    unsafe {
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Zero Model"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            None,
            None,
        )?;
        let mut tray = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION)?,
            ..Default::default()
        };
        for (a, b) in tray
            .szTip
            .iter_mut()
            .zip("Zero Model · слева открыть, справа остановить".encode_utf16())
        {
            *a = b
        }
        let added = Shell_NotifyIconW(NIM_ADD, &tray).as_bool();
        bus.send(Event::Ready(Hotkeys(GetCurrentThreadId()), added));
        let mut keys = [0u32; 2];
        let mut held = None;
        let mut watch = false;
        let mut esc = false;
        let mut msg = MSG::default();
        loop {
            let rc = GetMessageW(&mut msg, None, 0, 0).0;
            if rc <= 0 {
                break;
            }
            match msg.message {
                CHANGE => {
                    for id in 0..2 {
                        let _ = UnregisterHotKey(None, id);
                    }
                    keys = [msg.wParam.0 as u32, msg.lParam.0 as u32];
                    for (id, vk) in keys.iter().enumerate() {
                        if RegisterHotKey(
                            None,
                            id as i32,
                            MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                            *vk,
                        )
                        .is_err()
                        {
                            bus.send(Event::Warning(format!(
                                "Ctrl + Shift + {} занята. Выберите другую клавишу.",
                                char::from_u32(*vk).unwrap_or('?')
                            )));
                        }
                    }
                }
                WATCH => {
                    watch = msg.wParam.0 != 0;
                    if watch {
                        SetTimer(window, 1, 24, None);
                    } else if held.is_none() {
                        let _ = KillTimer(window, 1);
                    }
                }
                WM_HOTKEY if held.is_none() && msg.wParam.0 < 2 => {
                    let id = msg.wParam.0;
                    held = Some(VIRTUAL_KEY(keys[id] as u16));
                    SetTimer(window, 1, 16, None);
                    bus.send(Event::Press(
                        if id == 0 {
                            Mode::Dictate
                        } else {
                            Mode::Assistant
                        },
                        foreground(),
                    ));
                }
                WM_TIMER => {
                    if held.is_some_and(|key| !down(key) || !down(VK_CONTROL) || !down(VK_SHIFT)) {
                        held = None;
                        bus.send(Event::Release);
                    }
                    let pressed = down(VK_ESCAPE);
                    if pressed && !esc {
                        bus.send(Event::Cancel);
                    }
                    esc = pressed;
                    if held.is_none() && !watch {
                        let _ = KillTimer(window, 1);
                    }
                }
                TRAY if msg.lParam.0 as u32 == WM_RBUTTONUP => bus.send(Event::Cancel),
                TRAY if matches!(msg.lParam.0 as u32, WM_LBUTTONUP | WM_LBUTTONDBLCLK) => {
                    bus.send(Event::Show)
                }
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        if added {
            let _ = Shell_NotifyIconW(NIM_DELETE, &tray);
        }
        let _ = DestroyWindow(window);
        ensure!(msg.message == WM_QUIT, "Служба горячих клавиш остановлена");
        Ok(())
    }
}

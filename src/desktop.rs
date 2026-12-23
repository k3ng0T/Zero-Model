use crate::intent::{Action, Browser, Folder, Media};
use anyhow::{bail, ensure, Context, Result};
use std::{path::PathBuf, ptr::null, thread, time::Duration};
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{
        Foundation::*,
        Media::{
            Audio::{Endpoints::IAudioEndpointVolume, *},
            Speech::*,
        },
        System::{Com::*, Threading::*},
        UI::{
            Accessibility::*, Input::KeyboardAndMouse::*, Shell::ShellExecuteW,
            WindowsAndMessaging::*,
        },
    },
};

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}
pub fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}
fn modifiers() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(down)
}
pub(super) fn executable(hwnd: isize) -> Result<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result?;
        Ok(String::from_utf16_lossy(&path[..len as usize])
            .rsplit('\\')
            .next()
            .unwrap_or_default()
            .to_lowercase())
    }
}
pub(super) fn event(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}
pub(super) fn send(events: &[INPUT]) -> Result<()> {
    let accepted = unsafe { SendInput(events, size_of::<INPUT>() as i32) } as usize;
    if accepted != events.len() {
        for e in events[..accepted]
            .iter()
            .rev()
            .filter(|e| e.r#type == INPUT_KEYBOARD)
        {
            unsafe {
                let key = e.Anonymous.ki;
                if !key.dwFlags.contains(KEYEVENTF_KEYUP) {
                    SendInput(
                        &[event(key.wVk, key.wScan, key.dwFlags | KEYEVENTF_KEYUP)],
                        size_of::<INPUT>() as i32,
                    );
                }
            }
        }
        bail!("Windows приняла только часть ввода. Проверьте поле перед повтором.")
    }
    Ok(())
}
fn shortcut(keys: &[VIRTUAL_KEY]) -> Result<()> {
    ensure!(!modifiers(), "Отпустите клавиши-модификаторы");
    let inputs = keys
        .iter()
        .map(|k| event(*k, 0, KEYBD_EVENT_FLAGS(0)))
        .chain(keys.iter().rev().map(|k| event(*k, 0, KEYEVENTF_KEYUP)))
        .collect::<Vec<_>>();
    send(&inputs)
}
pub struct Com;
impl Com {
    pub fn shell() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()? };
        Ok(Self)
    }
    pub fn init() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub struct Target {
    hwnd: isize,
    exe: String,
    automation: IUIAutomation,
    element: IUIAutomationElement,
}
impl Target {
    pub fn snapshot(hwnd: isize) -> Result<Self> {
        ensure!(hwnd != 0 && hwnd == foreground(), "Окно изменилось");
        let exe = executable(hwnd)?;
        ensure!(
            matches!(
                exe.as_str(),
                "notepad.exe"
                    | "code.exe"
                    | "telegram.exe"
                    | "msedge.exe"
                    | "chrome.exe"
                    | "firefox.exe"
                    | "discord.exe"
                    | "winword.exe"
                    | "wordpad.exe"
            ),
            "В этом приложении доступен только черновик"
        );
        unsafe {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let element = automation.GetFocusedElement()?;
            let target = Self {
                hwnd,
                exe,
                automation,
                element,
            };
            target.check()?;
            Ok(target)
        }
    }
    fn check(&self) -> Result<()> {
        ensure!(
            foreground() == self.hwnd && !down(VK_ESCAPE),
            "Ввод остановлен. Сменилось окно или нажат Esc."
        );
        unsafe {
            let current = self.automation.GetFocusedElement()?;
            ensure!(
                self.automation
                    .CompareElements(&self.element, &current)?
                    .as_bool(),
                "Поле изменилось"
            );
            let role = current.CurrentControlType()?;
            if self.exe == "code.exe" {
                ensure!(
                    editor_name(&current.CurrentName()?.to_string()),
                    "В VS Code выберите редактор текста. Терминал и прочие поля исключены."
                );
            }
            ensure!(
                role == UIA_EditControlTypeId || role == UIA_DocumentControlTypeId,
                "Не найдено поле ввода"
            );
            ensure!(
                current.CurrentHasKeyboardFocus()?.as_bool()
                    && current.CurrentIsEnabled()?.as_bool()
                    && !current.CurrentIsPassword()?.as_bool(),
                "Не удалось подтвердить обычное поле ввода"
            );
            if role == UIA_DocumentControlTypeId {
                ensure!(
                    self.exe == "notepad.exe" && executable(self.hwnd)? == self.exe,
                    "Для этого документа доступен только черновик"
                );
            } else {
                let value: IUIAutomationValuePattern =
                    current.GetCurrentPatternAs(UIA_ValuePatternId)?;
                ensure!(
                    !value.CurrentIsReadOnly()?.as_bool(),
                    "Поле только для чтения"
                );
            }
        }
        Ok(())
    }
    pub fn insert(&self, text: &str, cancelled: impl Fn() -> bool) -> Result<()> {
        let text = text.replace("\r\n", "\n");
        let method = insertion_method(&self.exe, &text)?;
        for _ in 0..50 {
            if !modifiers() || cancelled() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if method == Insertion::Notepad {
            // A successful SendInput count did not mean Notepad inserted the
            // right characters. Never retry with keys after a native edit.
            return self.insert_notepad(&text, cancelled);
        }
        let mut chars = text.chars().peekable();
        let mut inputs = Vec::with_capacity(64);
        while chars.peek().is_some() {
            inputs.clear();
            for ch in chars.by_ref().take(16) {
                let mut units = [0u16; 2];
                for &unit in ch.encode_utf16(&mut units).iter() {
                    inputs.push(event(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE));
                    inputs.push(event(
                        VIRTUAL_KEY(0),
                        unit,
                        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    ));
                }
            }
            self.check()?;
            ensure!(
                !modifiers() && !cancelled() && foreground() == self.hwnd,
                "Ввод прерван. Проверьте уже введённую часть."
            );
            send(&inputs)?;
            if chars.peek().is_some() {
                thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(())
    }
    fn insert_notepad(&self, text: &str, cancelled: impl Fn() -> bool) -> Result<()> {
        self.check()?;
        unsafe {
            let edit = self.element.CurrentNativeWindowHandle()?;
            let mut class = [0u16; 96];
            let len = GetClassNameW(edit, &mut class) as usize;
            let class = String::from_utf16_lossy(&class[..len]).to_ascii_lowercase();
            let mut pid = 0;
            GetWindowThreadProcessId(edit, Some(&mut pid));
            ensure!(
                !edit.0.is_null() && (class == "edit" || class.starts_with("richedit")),
                "Не удалось подтвердить редактор Блокнота. Текст в черновике."
            );
            ensure!(
                self.exe == "notepad.exe"
                    && IsChild(HWND(self.hwnd as _), edit).as_bool()
                    && pid != 0
                    && pid == self.element.CurrentProcessId()? as u32
                    && executable(edit.0 as isize)? == "notepad.exe",
                "Поле не принадлежит выбранному Блокноту. Текст в черновике."
            );
            ensure!(
                GetWindowLongW(edit, GWL_STYLE) & (ES_MULTILINE | ES_READONLY | ES_PASSWORD)
                    == ES_MULTILINE,
                "Нужно доступное многострочное поле Блокнота. Текст в черновике."
            );
            self.check()?;
            ensure!(
                !cancelled()
                    && !modifiers()
                    && self.element.CurrentNativeWindowHandle()? == edit
                    && foreground() == self.hwnd,
                "Цель изменилась"
            );
            replace_selection(edit, text, || {
                self.check().is_ok()
                    && self.element.CurrentNativeWindowHandle().ok() == Some(edit)
                    && !cancelled()
                    && !modifiers()
                    && foreground() == self.hwnd
            })
        }
    }
}
#[derive(Debug, PartialEq)]
enum Insertion {
    Notepad,
    UnicodeKeys,
}
fn insertion_method(exe: &str, text: &str) -> Result<Insertion> {
    let notepad = exe == "notepad.exe";
    ensure!(safe_text(text, notepad), "Не удалось безопасно вставить текст. Абзацы поддерживает только Блокнот. Полный текст в черновике.");
    Ok(if notepad {
        Insertion::Notepad
    } else {
        Insertion::UnicodeKeys
    })
}
fn replace_selection(edit: HWND, text: &str, active: impl Fn() -> bool) -> Result<()> {
    // A system edit message carries the UTF-16 text without keyboard input or the clipboard.
    const EM_REPLACESEL: u32 = 0x00c2;
    const EM_GETSEL: u32 = 0xb0;
    let value = HSTRING::from(text.replace('\n', "\r\n"));
    let selection = || -> Result<usize> {
        let mut pos = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                edit,
                EM_GETSEL,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                500,
                Some(&mut pos),
            )
        };
        ensure!(
            ok.0 != 0 && pos as u32 != u32::MAX,
            "Позиция курсора не подтверждена. Проверьте текст в Блокноте."
        );
        Ok(pos)
    };
    let start = selection()? & 0xffff;
    ensure!(active(), "Ввод отменён");
    unsafe {
        let result = SendMessageTimeoutW(
            edit,
            EM_REPLACESEL,
            WPARAM(1),
            LPARAM(value.as_ptr() as isize),
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            1000,
            None,
        );
        ensure!(
            result.0 != 0,
            "Нет подтверждения от Блокнота. Проверьте текст перед повтором."
        );
    }
    let end = selection()?;
    let advance = (end & 0xffff).checked_sub(start);
    ensure!(
        (end & 0xffff) == (end >> 16)
            && (advance == Some(value.len()) || advance == Some(text.encode_utf16().count())),
        "Блокнот не подтвердил полный ввод. Проверьте текст перед повтором."
    );
    Ok(())
}
fn editor_name(name: &str) -> bool {
    let label = name.to_lowercase();
    !label.contains("terminal")
        && !label.contains("терминал")
        && [
            "editor content",
            "editor,",
            "содержимое редактора",
            "редактор,",
        ]
        .iter()
        .any(|s| label.contains(s))
}
fn safe_text(text: &str, allow_lines: bool) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= 16000
        && !text.chars().any(|c| {
            (c.is_control() && !(allow_lines && c == '\n')) || matches!(c, '\u{2028}' | '\u{2029}')
        })
}
pub(crate) fn launch(target: &str) -> Result<()> {
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        (result.0 as isize) > 32,
        "Windows не смогла открыть приложение или ссылку"
    );
    Ok(())
}
#[derive(Clone, Copy)]
pub struct CommandTarget {
    hwnd: isize,
    owner: (u32, u64),
}
impl CommandTarget {
    pub fn snapshot(hwnd: isize) -> Option<Self> {
        if hwnd == 0 || foreground() != hwnd {
            return None;
        }
        let owner = crate::capture::identity(HWND(hwnd as _)).ok()?;
        Some(Self { hwnd, owner })
    }
    fn check(self) -> Result<isize> {
        ensure!(
            foreground() == self.hwnd
                && crate::capture::identity(HWND(self.hwnd as _))? == self.owner,
            "Исходное окно или его владелец изменились. Повторите команду."
        );
        Ok(self.hwnd)
    }
}

fn browser_keys(browser: Browser) -> &'static [VIRTUAL_KEY] {
    match browser {
        Browser::Next => &[VK_CONTROL, VK_TAB],
        Browser::Previous => &[VK_CONTROL, VK_SHIFT, VK_TAB],
        Browser::New => &[VK_CONTROL, VK_T],
        Browser::First => &[VK_CONTROL, VK_1],
        Browser::Last => &[VK_CONTROL, VK_9],
        Browser::Address => &[VK_CONTROL, VK_L],
        Browser::Find => &[VK_CONTROL, VK_F],
        Browser::ZoomIn => &[VK_CONTROL, VK_ADD],
        Browser::ZoomOut => &[VK_CONTROL, VK_SUBTRACT],
        Browser::ResetZoom => &[VK_CONTROL, VK_0],
    }
}

fn known_folder(folder: Folder) -> Result<String> {
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures,
        SHGetKnownFolderPath, KF_FLAG_DEFAULT,
    };
    let id = match folder {
        Folder::Downloads => FOLDERID_Downloads,
        Folder::Documents => FOLDERID_Documents,
        Folder::Pictures => FOLDERID_Pictures,
        Folder::Desktop => FOLDERID_Desktop,
    };
    unsafe {
        let raw = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None)?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        let path = path?;
        ensure!(std::path::Path::new(&path).is_dir(), "Папка недоступна");
        Ok(path)
    }
}
fn adjust_level(current: u8, delta: i8) -> u8 {
    current.saturating_add_signed(delta).min(100)
}
fn volume_endpoint() -> Result<IAudioEndpointVolume> {
    unsafe {
        let dev: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        Ok(dev
            .GetDefaultAudioEndpoint(eRender, eMultimedia)?
            .Activate(CLSCTX_ALL, None)?)
    }
}
fn read_level(volume: &IAudioEndpointVolume) -> Result<u8> {
    Ok((unsafe { volume.GetMasterVolumeLevelScalar()? } * 100.).round() as u8)
}
pub fn current_volume() -> Result<u8> {
    read_level(&volume_endpoint()?)
}

// Resolve a single increase before the normal approval check. Chains already
// require approval and each step must use the result of the previous step.
pub fn resolve_increase(actions: &mut [Action], read: impl FnOnce() -> Result<u8>) -> Result<()> {
    if let [Action::Adjust(delta @ 1..)] = actions {
        actions[0] = Action::Volume(adjust_level(read()?, *delta));
    }
    Ok(())
}
pub fn launch_builtin(name: &str, cancelled: &impl Fn() -> bool) -> Result<crate::launch::Receipt> {
    let root = PathBuf::from(std::env::var_os("SystemRoot").context("Нет SystemRoot")?);
    let path = match name {
        "Notepad" => root.join("System32/notepad.exe"),
        "Calculator" => root.join("System32/calc.exe"),
        "Paint" => root.join("System32/mspaint.exe"),
        "Explorer" => root.join("explorer.exe"),
        _ => bail!("Приложение должно пройти проверку каталога Windows"),
    };
    crate::launch::open(name, &path.to_string_lossy(), cancelled)
}

pub fn execute(
    action: &Action,
    target: Option<CommandTarget>,
    cancelled: impl Fn() -> bool,
) -> Result<String> {
    let original = || {
        target
            .context("Нужен голосовой вызов из исходного окна")?
            .check()
    };
    match action {
        Action::App(name) => return Ok(launch_builtin(name, &cancelled)?.status),
        Action::FindApp(_) => bail!("Приложение не выбрано"),
        Action::Settings(page) => launch(&format!("ms-settings:{page}"))?,
        Action::Folder(folder) => launch(&known_folder(*folder)?)?,
        Action::Site(url) => launch(url)?,
        Action::Media(key) => shortcut(&[match key {
            Media::Next => VK_MEDIA_NEXT_TRACK,
            Media::Previous => VK_MEDIA_PREV_TRACK,
            Media::Toggle => VK_MEDIA_PLAY_PAUSE,
            Media::Stop => VK_MEDIA_STOP,
        }])?,
        Action::Browser(command) => {
            let hwnd = original()?;
            ensure!(
                hwnd != 0
                    && matches!(
                        executable(hwnd)?.as_str(),
                        "firefox.exe" | "chrome.exe" | "msedge.exe" | "brave.exe"
                    )
                    && foreground() == hwnd,
                "Нужен исходный браузер"
            );
            original()?;
            shortcut(browser_keys(*command))?
        }
        Action::Scroll(delta) => unsafe {
            let hwnd = original()?;
            let mut pt = POINT::default();
            GetCursorPos(&mut pt)?;
            ensure!(
                hwnd != 0
                    && hwnd == foreground()
                    && GetAncestor(WindowFromPoint(pt), GA_ROOT).0 as isize == hwnd
                    && !modifiers(),
                "Верните курсор в исходное окно"
            );
            send(&[INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        mouseData: *delta as u32,
                        dwFlags: MOUSEEVENTF_WHEEL,
                        ..Default::default()
                    },
                },
            }])?
        },
        Action::Volume(_) | Action::Adjust(_) | Action::ReadVolume | Action::Mute(_) => unsafe {
            let volume = volume_endpoint()?;
            let goal = match action {
                Action::Volume(v) => Some(*v),
                Action::Adjust(delta) => Some(adjust_level(read_level(&volume)?, *delta)),
                _ => None,
            };
            ensure!(!cancelled(), "Отменено");
            if let Some(v) = goal {
                ensure!(v <= 100, "Укажите громкость 0–100");
                volume.SetMasterVolumeLevelScalar(v as f32 / 100., null())?;
            } else if let Action::Mute(mute) = action {
                volume.SetMute(*mute, null())?;
            }
            let actual = read_level(&volume)?;
            let muted = volume.GetMute()?.as_bool();
            ensure!(
                goal.is_none_or(|g| g.abs_diff(actual) <= 1),
                "Windows сообщает другую громкость · {actual}%"
            );
            ensure!(
                !matches!(action,Action::Mute(m) if *m!=muted),
                "Windows не подтвердила состояние звука"
            );
            return Ok(format!(
                "Громкость {actual}% · {}",
                if muted {
                    "звук выключен"
                } else {
                    "звук включён"
                }
            ));
        },
    }
    Ok(format!("Запрос передан Windows · {}", action.describe()))
}
pub fn speak(
    text: &str,
    language: &str,
    rate: i32,
    volume: u16,
    echo: Option<&crate::audio::Echo>,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    let _com = Com::init()?;
    unsafe {
        let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
        if !language.is_empty() {
            let category: ISpObjectTokenCategory =
                CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
            category.SetId(SPCAT_VOICES, false)?;
            let filter = if language == "ru" {
                w!("Language=419")
            } else {
                w!("Language=409")
            };
            let tokens = category.EnumTokens(filter, None)?;
            let token=tokens.Item(0).map_err(|_|anyhow::anyhow!("В Windows нет голоса {language}. Выберите системный голос или установите голосовой пакет."))?;
            voice.SetVoice(&token)?;
        }
        voice.SetRate(rate)?;
        voice.SetVolume(volume)?;
        // Only render our own voice. Never open the system output as a recording device.
        let memory = if echo.is_some() {
            let memory = windows::Win32::UI::Shell::SHCreateMemStream(None)
                .context("Не удалось создать поток озвучки")?;
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
            let wave = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 1,
                nSamplesPerSec: crate::audio::RATE as u32,
                nAvgBytesPerSec: crate::audio::RATE as u32 * 2,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            // SPDFID_WaveFormatEx, Windows SDK sapi.h
            let format = windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
            stream.SetBaseStream(&memory, &format, &wave)?;
            voice.SetOutput(&stream, false)?;
            Some(memory)
        } else {
            None
        };
        let flags = (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32;
        if cancelled() {
            return Ok(());
        }
        voice.Speak(&HSTRING::from(text), flags, None)?;
        while !cancelled() {
            let status = (windows::core::Interface::vtable(&voice).WaitUntilDone)(
                windows::core::Interface::as_raw(&voice),
                50,
            );
            if status == S_OK {
                if let Some(memory) = &memory {
                    let mut bytes = 0;
                    memory.Seek(0, STREAM_SEEK_END, Some(&mut bytes))?;
                    ensure!(
                        bytes > 0 && bytes % 2 == 0 && bytes <= 2 * crate::audio::RATE as u64 * 180,
                        "Длина озвучки вне диапазона"
                    );
                    memory.Seek(0, STREAM_SEEK_SET, None)?;
                    let mut pcm = vec![0i16; (bytes / 2) as usize];
                    let mut read = 0;
                    memory
                        .Read(pcm.as_mut_ptr().cast(), bytes as u32, Some(&mut read))
                        .ok()?;
                    ensure!(u64::from(read) == bytes, "Неполный звук от SAPI");
                    return crate::audio::play_pcm(std::sync::Arc::new(pcm), echo, cancelled);
                }
                return Ok(());
            }
            status.ok()?;
        }
        voice.Speak(w!(""), flags | SPF_PURGEBEFORESPEAK.0 as u32, None)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_shortcuts_and_volume_are_bounded() {
        assert_eq!(adjust_level(99, 5), 100);
        assert_eq!(adjust_level(3, -5), 0);
        assert_eq!(adjust_level(45, 5), 50);
        for tool in crate::intent::TOOLS {
            if let Action::Browser(key) = tool.action {
                let keys = browser_keys(key);
                assert!(
                    keys[0] == VK_CONTROL && !keys.contains(&VK_RETURN) && !keys.contains(&VK_W)
                );
            }
            if tool.action.needs_window() {
                assert!(execute(&tool.action, None, || false).is_err());
            }
        }
    }
    #[test]
    fn notepad_uses_native_edit_for_single_and_multiple_lines() {
        for text in [
            "Блокнот и напиши 42.",
            "Тест 4444 ... 🐱",
            "Открой калькулятор\nВторая строка",
        ] {
            assert_eq!(
                insertion_method("notepad.exe", text).unwrap(),
                Insertion::Notepad
            );
        }
        assert_eq!(
            insertion_method("code.exe", "42").unwrap(),
            Insertion::UnicodeKeys
        );
        assert!(insertion_method("code.exe", "a\nb").is_err());
        assert!(insertion_method("notepad.exe", "a\tb").is_err());
    }
    #[test]
    fn native_edit_preserves_selection_boundaries_and_exact_digits() {
        const EM_SETSEL: u32 = 0xb1;
        unsafe {
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                w!("До --- после"),
                WS_POPUP | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL) as u32),
                0,
                0,
                650,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            SendMessageW(edit, EM_SETSEL, WPARAM(3), LPARAM(6));
            let text = "Пиши 42. Длинная строка 144, 4444 и 17. 🐱";
            let sent = replace_selection(edit, text, || true);
            let mut buf = [0u16; 160];
            let n = GetWindowTextW(edit, &mut buf);
            DestroyWindow(edit).unwrap();
            sent.unwrap();
            assert_eq!(
                String::from_utf16_lossy(&buf[..n as usize]),
                format!("До {text} после")
            );
        }
    }
    #[test]
    fn native_edit_keeps_long_unicode_paragraphs() {
        // Hidden test-owned EDIT, never focus a user's window or emit real keyboard events.
        unsafe {
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                w!(""),
                WS_POPUP | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL) as u32),
                0,
                0,
                350,
                300,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let text = "Текст 123 🐱\n\nSecond line! ".repeat(60);
            let cancelled = replace_selection(edit, &text, || false);
            let sent = replace_selection(edit, &text, || true);
            let mut buf = vec![0u16; 8192];
            let n = GetWindowTextW(edit, &mut buf);
            DestroyWindow(edit).unwrap();
            assert!(cancelled.is_err());
            sent.unwrap();
            assert_eq!(
                String::from_utf16_lossy(&buf[..n as usize]),
                text.replace('\n', "\r\n")
            );
        }
    }
    #[test]
    fn edit_refusing_long_insert_is_detected() {
        unsafe {
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                w!(""),
                WS_POPUP | WINDOW_STYLE(ES_MULTILINE as u32),
                0,
                0,
                200,
                40,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let text = "строка\n".repeat(150);
            let sent = replace_selection(edit, &text, || true);
            let mut buf = vec![0u16; 8192];
            let n = GetWindowTextW(edit, &mut buf);
            DestroyWindow(edit).unwrap();
            let inserted =
                String::from_utf16_lossy(&buf[..n as usize]) == text.replace('\n', "\r\n");
            assert_eq!(sent.is_ok(), inserted);
        }
    }
    #[test]
    fn never_send_return() {
        for bad in ["", "  ", "hi\nthere", "msg\r", "a\tb", "a\u{2028}b"] {
            assert!(!super::safe_text(bad, false));
        }
        assert!(super::safe_text("В 15:40 · 🐱", false));
        assert!(super::safe_text("Первая\n\nSecond", true));
        assert!(!super::safe_text("hi\r", true));
        assert!(super::safe_text(&"🐱".repeat(16000), false));
        assert!(!super::safe_text(&"a".repeat(16001), false));
        assert!(super::editor_name("Editor content; main.rs"));
        assert!(!super::editor_name("Terminal: editor content"));
    }
}

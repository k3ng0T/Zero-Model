//! Explicitly approved UI Automation operations, scoped to one window.
//! Background never falls back to mouse or keyboard. COM elements stay on this thread.
use crate::{
    capture::{Frame, Source},
    desktop::Com,
    vision::{Approval, Job, Step, Update},
};
use anyhow::{bail, ensure, Context, Result};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use windows::{
    core::{Interface, BSTR, VARIANT},
    Win32::{
        Foundation::{HWND, RECT},
        System::Com::*,
        UI::{Accessibility::*, Input::KeyboardAndMouse::VK_ESCAPE},
    },
};

mod drive;
#[cfg(test)]
mod window_tests;
pub use drive::{Grant, Watch};
#[derive(Debug)]
pub enum Outcome {
    Moved,
    Applied(Option<Watch>),
}
#[derive(Debug)]
struct Missing;
impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Элемент отсутствует")
    }
}
impl std::error::Error for Missing {}

pub fn protected_text(value: &str) -> bool {
    let v = value.trim().to_lowercase();
    !crate::vision::valid_arg(value, 512)
        || [
            "password",
            "пароль",
            "токен",
            "api_key",
            "api key",
            "secret",
            "bearer ",
            "gsk_",
            "sk-or-",
            "javascript:",
            "powershell ",
            "cmd.exe",
        ]
        .iter()
        .any(|s| v.contains(s))
}

struct Control {
    element: IUIAutomationElement,
    bounds: RECT,
    window: RECT,
    title: String,
    role: UIA_CONTROLTYPE_ID,
    state: i32,
}
pub fn sensitive(name: &str) -> bool {
    let text = name.to_lowercase();
    [
        "password",
        "парол",
        "passcode",
        "secret",
        "token",
        "токен",
        "pin code",
        "код подтверждения",
        "bank card",
        "номер карты",
        "cvv",
        "credit card",
        "api key",
        "delete",
        "удал",
        "pay",
        "оплат",
        "купить",
        "purchase",
        "send",
        "отправ",
        "submit",
        "publish",
        "опубликов",
        "post message",
        "рассыл",
        "подтверд",
        "confirm",
        "перевести деньги",
        "transfer money",
        "заказать",
        "order now",
        "checkout",
        "remove",
        "erase",
        "очистить",
        "сбросить",
        "reset",
        "install",
        "установить",
        "allow",
        "разрешить",
        "grant access",
        "sign in",
        "войти",
        "логин",
        "login",
        "security code",
        "one-time",
        "одноразов",
        "otp",
        "pin-код",
        "пин-код",
        "ключ api",
        "ключ доступа",
        "адресная строка",
        "address bar",
        "terminal",
        "терминал",
        "командная строка",
        "run command",
    ]
    .iter()
    .any(|s| text.contains(s))
}
fn find_element(
    uia: &IUIAutomation,
    source: &Source,
    name: &str,
    field: bool,
) -> Result<(IUIAutomationElement, RECT, RECT, String)> {
    source.validate()?;
    let Source::Window { handle, pid, .. } = source else {
        bail!("Нужно окно")
    };
    let hwnd = HWND(*handle as _);
    ensure!(!sensitive(name), "Этот шаг нужно выполнить вручную");
    unsafe {
        let title = source.caption()?.context("Нужно окно")?;
        let root = uia.ElementFromHandle(hwnd)?;
        let condition = uia.CreatePropertyConditionEx(
            UIA_NamePropertyId,
            &VARIANT::from(name),
            PropertyConditionFlags_IgnoreCase,
        )?;
        // A native EDIT often shares its accessible name with its STATIC label.
        // Match all edit controls before checking protection, enabled state or visibility.
        let condition = if field {
            let edit = uia.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_EditControlTypeId.0),
            )?;
            uia.CreateAndCondition(&condition, &edit)?
        } else {
            condition
        };
        let matches = root.FindAll(TreeScope_Descendants, &condition)?;
        if matches.Length()? == 0 {
            return Err(Missing.into());
        }
        ensure!(
            matches.Length()? == 1,
            "Нет единственного элемента «{name}». Уточните название."
        );
        let element = matches.GetElement(0)?;
        ensure!(
            element.CurrentProcessId()? as u32 == *pid
                && element.CurrentIsEnabled()?.as_bool()
                && !element.CurrentIsOffscreen()?.as_bool(),
            "Элемент недоступен или принадлежит другому процессу"
        );
        let walker = uia.ControlViewWalker()?;
        let mut node = element.clone();
        let mut inside = false;
        for _ in 0..40 {
            ensure!(!node.CurrentIsPassword()?.as_bool(), "Защищённое поле");
            if uia.CompareElements(&node, &root)?.as_bool() {
                inside = true;
                break;
            }
            node = walker.GetParentElement(&node)?;
        }
        ensure!(
            inside,
            "Не удалось подтвердить принадлежность элемента окну"
        );
        let bounds = element.CurrentBoundingRectangle()?;
        let rect = root.CurrentBoundingRectangle()?;
        ensure!(
            bounds.left < bounds.right
                && bounds.top < bounds.bottom
                && bounds.left >= rect.left
                && bounds.right <= rect.right
                && bounds.top >= rect.top
                && bounds.bottom <= rect.bottom,
            "Элемент вне окна"
        );
        Ok((element, bounds, rect, title))
    }
}
// Keep an unresponsive provider from indefinitely holding the action worker.
pub(crate) fn automation() -> Result<IUIAutomation> {
    unsafe {
        let uia: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        // The UIA client otherwise focuses controls before Toggle/Select/Invoke.
        // Only Drive is allowed to request focus, explicitly after approval.
        uia.SetAutoSetFocus(false)?;
        uia.SetConnectionTimeout(750)?;
        uia.SetTransactionTimeout(1200)?;
        Ok(uia.cast()?)
    }
}
pub fn marker(source: &Source, name: &str) -> Result<(RECT, i32)> {
    let _com = Com::init()?;
    let uia = automation()?;
    let (element, bounds, _, _) = find_element(&uia, source, name, false)?;
    let role = unsafe { element.CurrentControlType()? };
    Ok((bounds, role.0))
}
fn locate(
    uia: &IUIAutomation,
    source: &Source,
    step: &Step,
    mode: crate::vision::Mode,
) -> Result<Control> {
    let name = step.target().context("Нет имени элемента")?;
    let (element, bounds, rect, title) =
        find_element(uia, source, name, matches!(step, Step::Fill { .. }))?;
    unsafe {
        ensure!(
            !sensitive(&element.CurrentAutomationId()?.to_string()),
            "Защищённая операция"
        );
        let role = element.CurrentControlType()?;
        let state = match step {
            Step::Press { .. } if role == UIA_ButtonControlTypeId => {
                if mode == crate::vision::Mode::Background {
                    let _: IUIAutomationInvokePattern =
                        element.GetCurrentPatternAs(UIA_InvokePatternId)?;
                }
                0
            }
            Step::Toggle { .. } if role == UIA_CheckBoxControlTypeId => {
                let check: IUIAutomationTogglePattern =
                    element.GetCurrentPatternAs(UIA_TogglePatternId)?;
                check.CurrentToggleState()?.0
            }
            Step::Select { .. }
                if role == UIA_TabItemControlTypeId
                    || role == UIA_ListItemControlTypeId
                    || role == UIA_RadioButtonControlTypeId =>
            {
                let sel: IUIAutomationSelectionItemPattern =
                    element.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
                ensure!(!sel.CurrentIsSelected()?.as_bool(), "Элемент уже выбран");
                0
            }
            Step::Fill { .. } if role == UIA_EditControlTypeId => {
                let value: IUIAutomationValuePattern =
                    element.GetCurrentPatternAs(UIA_ValuePatternId)?;
                ensure!(
                    !value.CurrentIsReadOnly()?.as_bool() && value.CurrentValue()?.is_empty(),
                    "Нужно обычное пустое поле"
                );
                0
            }
            _ => bail!("Тип элемента не подходит. Выполните этот шаг вручную."),
        };
        Ok(Control {
            element,
            bounds,
            window: rect,
            title,
            role,
            state,
        })
    }
}
fn same_target(original: &Control, current: &Control, same_element: bool) -> bool {
    original.bounds == current.bounds
        && original.window == current.window
        && original.role == current.role
        && original.state == current.state
        && original.title == current.title
        && same_element
}
fn verify(step: &Step, current: &Control, job: &Job, watch: &Option<Watch>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_millis(650);
    let el = &current.element;
    loop {
        ensure!(job.active(), "Отменено");
        if let Some(w) = watch {
            w.check()?
        }
        let ok = unsafe {
            match step {
                Step::Press { .. } => return Ok(()),
                Step::Select { .. } => {
                    let p: IUIAutomationSelectionItemPattern =
                        el.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
                    p.CurrentIsSelected()?.as_bool()
                }
                Step::Toggle { .. } => {
                    let p: IUIAutomationTogglePattern =
                        el.GetCurrentPatternAs(UIA_TogglePatternId)?;
                    p.CurrentToggleState()?.0 != current.state
                }
                Step::Fill { value, .. } => {
                    ensure!(!el.CurrentIsPassword()?.as_bool(), "Защищённое поле");
                    let p: IUIAutomationValuePattern =
                        el.GetCurrentPatternAs(UIA_ValuePatternId)?;
                    p.CurrentValue()? == value.as_str()
                }
                _ => bail!("Нет действия"),
            }
        };
        if ok {
            return Ok(());
        }
        ensure!(Instant::now() < deadline, "Состояние не подтверждено");
        std::thread::sleep(Duration::from_millis(65))
    }
}
// The classic Win32 button provider can asynchronously focus its window
// even when UIA AutoSetFocus is disabled. Avoid invoking it from the background.
fn check_background_target(step: &Step, element: &IUIAutomationElement) -> Result<()> {
    if matches!(
        step,
        Step::Press { .. } | Step::Toggle { .. } | Step::Select { .. }
    ) {
        unsafe {
            let native = element.CurrentNativeWindowHandle()?;
            if !native.is_invalid() {
                let mut class = [0u16; 128];
                let len =
                    windows::Win32::UI::WindowsAndMessaging::GetClassNameW(native, &mut class);
                ensure!(len > 0, "Не удалось проверить класс кнопки");
                ensure!(
                    !String::from_utf16_lossy(&class[..len as usize])
                        .eq_ignore_ascii_case("button"),
                    "Этот элемент Windows может забрать фокус. Нажмите вручную или выберите Drive."
                );
            }
        }
    }
    Ok(())
}

fn background(
    step: &Step,
    el: &IUIAutomationElement,
    check: impl Fn() -> Result<()>,
) -> Result<()> {
    unsafe {
        match step {
            Step::Press { .. } => {
                let p: IUIAutomationInvokePattern = el.GetCurrentPatternAs(UIA_InvokePatternId)?;
                check()?;
                p.Invoke()?;
            }
            Step::Select { .. } => {
                let p: IUIAutomationSelectionItemPattern =
                    el.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
                check()?;
                p.Select()?;
            }
            Step::Toggle { .. } => {
                let p: IUIAutomationTogglePattern = el.GetCurrentPatternAs(UIA_TogglePatternId)?;
                check()?;
                p.Toggle()?;
            }
            Step::Fill { value, .. } => {
                let p: IUIAutomationValuePattern = el.GetCurrentPatternAs(UIA_ValuePatternId)?;
                ensure!(
                    !el.CurrentIsPassword()?.as_bool()
                        && !p.CurrentIsReadOnly()?.as_bool()
                        && p.CurrentValue()?.is_empty(),
                    "Поле изменилось"
                );
                check()?;
                p.SetValue(&BSTR::from(value.as_str()))?;
            }
            _ => bail!("Нет разрешённого действия"),
        }
    }
    Ok(())
}

pub fn review(source: &Source, step: Step, job: &Job, frame: &Frame) -> Result<Outcome> {
    ensure!(
        job.mode.acts()
            && source.is_window()
            && frame.region == crate::capture::Region::full(frame.region.size),
        "Действия доступны только в поручении для целого окна"
    );
    ensure!(
        step.target().is_some_and(|name| !sensitive(name))
            && !matches!(&step,Step::Fill{value,..} if protected_text(value)),
        "Важное или защищённое действие. Выполните его вручную."
    );
    let until = frame.time + crate::vision::APPROVAL_LIFETIME;
    let active = || -> Result<()> {
        ensure!(
            job.active() && Instant::now() < until && !crate::desktop::down(VK_ESCAPE),
            "Запрос отменён или истекло подтверждение"
        );
        Ok(())
    };
    active()?;
    let _com = Com::init()?;
    let handle = drive::permitted(source)?;
    let uia = automation()?;
    let original = match locate(&uia, source, &step, job.mode) {
        Err(e) if e.is::<Missing>() => return Ok(Outcome::Moved),
        result => result.context("Нет доступной операции Windows. Попробуйте «Подсказки».")?,
    };
    active()?;
    ensure!(
        frame.caption.as_ref() == Some(&original.title),
        "Окно изменилось. Повторите запрос."
    );
    if job.mode == crate::vision::Mode::Background {
        check_background_target(&step, &original.element)?;
    }
    let b = original.bounds;
    let w = original.window;
    let center = |lo: i32, hi: i32, start: i32, end: i32| {
        ((lo as i64 + hi as i64 - 2 * start as i64) * 500 / (end as i64 - start as i64)) as u16
    };
    job.notify(Update::Point(
        center(b.left, b.right, w.left, w.right),
        center(b.top, b.bottom, w.top, w.bottom),
    ));
    let (accept, mut rx) = oneshot::channel();
    let risk = match (&step, job.mode) {
        (_, crate::vision::Mode::Drive) => "Drive · переключение окна и системный ввод",
        (Step::Fill { .. }, _) => "Фон · изменение содержимого поля",
        (Step::Press { .. }, _) => "Фон · нажатие, проверьте назначение кнопки",
        _ => "Фон · изменение состояния",
    };
    let description = format!("{risk}\n{} · {}", original.title, step.description());
    job.notify(Update::Confirm(Approval {
        description,
        accept,
    }));
    let grant = loop {
        active()?;
        match rx.try_recv() {
            Ok(grant) => break grant,
            Err(oneshot::error::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(80))
            }
            Err(_) => bail!("Шаг отменён"),
        }
    };
    ensure!(grant.matches(job.mode), "Режим изменился");
    active()?;
    ensure!(
        drive::permitted(source)? == handle && source.caption()? == frame.caption,
        "Окно изменилось"
    );
    active()?;
    let watch = match grant {
        Grant::Background => None,
        Grant::Drive(stamp) => Some(drive::activate(handle, stamp)?),
    };
    let current = match locate(&uia, source, &step, job.mode) {
        Err(e) if e.is::<Missing>() && watch.is_none() => return Ok(Outcome::Moved),
        result => result?,
    };
    if !same_target(&original, &current, unsafe {
        uia.CompareElements(&original.element, &current.element)?
            .as_bool()
    }) {
        ensure!(
            watch.is_none(),
            "Цель Drive изменилась. Повторите поручение."
        );
        return Ok(Outcome::Moved);
    }
    let check = || -> Result<()> {
        source.validate()?;
        ensure!(
            source.caption()? == frame.caption,
            "Заголовок окна изменился"
        );
        unsafe {
            match &step {
                Step::Toggle { .. } => {
                    let p: IUIAutomationTogglePattern =
                        current.element.GetCurrentPatternAs(UIA_TogglePatternId)?;
                    ensure!(
                        p.CurrentToggleState()?.0 == current.state,
                        "Флажок уже изменился"
                    );
                }
                Step::Select { .. } => {
                    let p: IUIAutomationSelectionItemPattern = current
                        .element
                        .GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
                    ensure!(!p.CurrentIsSelected()?.as_bool(), "Элемент уже выбран");
                }
                _ => {}
            }
            ensure!(
                current.element.CurrentControlType()? == current.role
                    && current.element.CurrentBoundingRectangle()? == current.bounds
                    && current.element.CurrentIsEnabled()?.as_bool()
                    && !current.element.CurrentIsOffscreen()?.as_bool()
                    && !current.element.CurrentIsPassword()?.as_bool()
                    && current.element.CurrentName()?.to_string().to_lowercase()
                        == step.target().unwrap().to_lowercase(),
                "Цель больше недоступна"
            );
        }
        active()
    };
    let before = crate::desktop::foreground();
    let watch = if let Some(w) = watch {
        Some(drive::dispatch(&uia, &current, &step, w, check)?)
    } else {
        check_background_target(&step, &current.element)?;
        background(&step, &current.element, check)
            .context("Фоновая операция прервана. Проверьте результат вручную, повтора не будет.")?;
        None
    };
    verify(&step, &current, job, &watch)
        .context("Исход действия неизвестен. Проверьте окно, повтора не будет.")?;
    source.validate()?;
    ensure!(
        watch.is_some() || before == handle || crate::desktop::foreground() != handle,
        "Приложение само получило фокус. Дальнейшие шаги остановлены."
    );
    Ok(Outcome::Applied(watch))
}
#[cfg(test)]
mod tests {
    #[test]
    fn restricted_text_rejects_hidden_or_multiline_values() {
        for text in [
            "ok\n",
            "\tword",
            "look\u{202e}here",
            "a\u{2069}b",
            "api_key=sample",
        ] {
            assert!(super::protected_text(text));
        }
        assert!(!super::protected_text("Синий карандаш 42"));
    }
    #[test]
    fn restricted_controls() {
        for name in [
            "Password",
            "Пароль",
            "Отправить",
            "Delete",
            "Оплатить заказ",
            "Номер карты",
        ] {
            assert!(super::sensitive(name));
        }
        assert!(!super::sensitive("Настройки"));
    }
}

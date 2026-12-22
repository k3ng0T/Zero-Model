//! Explicitly approved UI Automation operations, scoped to one window.
//! No global keyboard or cursor fallback. COM elements stay on this thread.
use crate::{
    capture::{Frame, Source},
    desktop::Com,
    vision::{Approval, Job, Step, Update},
};
use anyhow::{bail, ensure, Context, Result};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use windows::{
    core::{BSTR, VARIANT},
    Win32::{
        Foundation::{HWND, RECT},
        System::Com::*,
        UI::Accessibility::*,
    },
};

struct Control {
    element: IUIAutomationElement,
    bounds: RECT,
    window: RECT,
    title: String,
    state: i32,
}
fn sensitive(name: &str) -> bool {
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
    ]
    .iter()
    .any(|s| text.contains(s))
}
fn find_element(
    uia: &IUIAutomation,
    source: &Source,
    name: &str,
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
        let matches = root.FindAll(TreeScope_Descendants, &condition)?;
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
pub fn marker(source: &Source, name: &str) -> Result<(RECT, i32)> {
    let _com = Com::init()?;
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
    let (element, bounds, _, _) = find_element(&uia, source, name)?;
    let role = unsafe { element.CurrentControlType()? };
    Ok((bounds, role.0))
}
fn locate(uia: &IUIAutomation, source: &Source, step: &Step) -> Result<Control> {
    let name = step.target().context("Нет имени элемента")?;
    let (element, bounds, rect, title) = find_element(uia, source, name)?;
    unsafe {
        let role = element.CurrentControlType()?;
        let state = match step {
            Step::Press { .. } if role == UIA_ButtonControlTypeId => {
                let _: IUIAutomationInvokePattern =
                    element.GetCurrentPatternAs(UIA_InvokePatternId)?;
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
                    !sensitive(&element.CurrentAutomationId()?.to_string())
                        && !value.CurrentIsReadOnly()?.as_bool()
                        && value.CurrentValue()?.is_empty(),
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
            state,
        })
    }
}
pub fn review(source: &Source, step: Step, job: &Job, frame: &Frame) -> Result<String> {
    ensure!(
        job.mode == crate::vision::Mode::Task
            && source.is_window()
            && frame.region == crate::capture::Region::full(frame.region.size),
        "Действия доступны только в поручении для целого окна"
    );
    let until = frame.time + Duration::from_secs(45);
    ensure!(
        job.active() && Instant::now() < until,
        "Запрос отменён или устарел"
    );
    let _com = Com::init()?;
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
    let original = locate(&uia, source, &step)?;
    ensure!(
        job.active() && Instant::now() < until && frame.caption.as_ref() == Some(&original.title),
        "Кадр устарел или окно изменилось. Повторите запрос."
    );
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
    let description = format!("{} · {}", original.title, step.description());
    job.notify(Update::Confirm(Approval {
        description,
        accept,
    }));
    loop {
        ensure!(
            job.active() && Instant::now() < until,
            "Подтверждение истекло"
        );
        match rx.try_recv() {
            Ok(()) => break,
            Err(oneshot::error::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(35))
            }
            Err(_) => bail!("Шаг отменён"),
        }
    }
    ensure!(job.active(), "Шаг отменён");
    let current = locate(&uia, source, &step)?;
    let el = current.element;
    unsafe {
        ensure!(
            original.bounds == current.bounds
                && original.window == current.window
                && original.state == current.state
                && original.title == current.title
                && uia.CompareElements(&original.element, &el)?.as_bool(),
            "Содержимое или цель изменились. Шаг отменён."
        );
        let check = || -> Result<()> {
            source.validate()?;
            ensure!(
                source.caption()? == frame.caption,
                "Заголовок окна изменился"
            );
            ensure!(
                job.active() && Instant::now() < until,
                "Запрос отменён или устарел"
            );
            Ok(())
        };
        match &step {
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
                ensure!(
                    p.CurrentIsSelected()?.as_bool(),
                    "Не удалось подтвердить выбор"
                );
            }
            Step::Toggle { .. } => {
                let p: IUIAutomationTogglePattern = el.GetCurrentPatternAs(UIA_TogglePatternId)?;
                check()?;
                p.Toggle()?;
                ensure!(
                    p.CurrentToggleState()?.0 != original.state,
                    "Изменение не подтверждено"
                );
            }
            Step::Fill { value, .. } => {
                let p: IUIAutomationValuePattern = el.GetCurrentPatternAs(UIA_ValuePatternId)?;
                check()?;
                let expected = BSTR::from(value.as_str());
                p.SetValue(&expected)?;
                ensure!(
                    !el.CurrentIsPassword()?.as_bool() && p.CurrentValue()? == expected,
                    "Не удалось проверить поле"
                );
            }
            _ => bail!("Нет разрешённого действия"),
        }
    }
    Ok(format!(
        "{} · {}",
        step.description(),
        if matches!(step, Step::Press { .. }) {
            "Windows приняла вызов"
        } else {
            "состояние проверено"
        }
    ))
}
#[cfg(test)]
mod tests {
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

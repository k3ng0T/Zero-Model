//! Explicit opt-in only. Exercise the production UIA + SendInput paths against
//! a disposable native window owned by another copy of this test binary.
use super::*;
use crate::{capture, desktop, vision::Mode, Bus, Event};
use std::{
    process::{Child, Command},
    sync::{
        atomic::{AtomicBool, AtomicU64},
        mpsc, Arc,
    },
    thread,
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

const TEST: &str = "controls::window_tests::owned_window";
const OPT_IN: &str = "ZERO_TEST_WINDOW";
const FOCUS: u32 = WM_APP + 1;

unsafe extern "system" fn fixture_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND if w.0 == 101 => {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                GetWindowLongPtrW(hwnd, GWLP_USERDATA) + 1,
            );
            if let Ok(label) = GetDlgItem(hwnd, 102) {
                let _ = SetWindowTextW(label, w!("Button worked"));
            }
        }
        msg if msg == WM_APP + 2 => return LRESULT(GetWindowLongPtrW(hwnd, GWLP_USERDATA)),
        FOCUS => {
            if let Ok(label) = GetDlgItem(hwnd, 102) {
                let _ = SetWindowTextW(label, w!("Drive: щёлкните здесь"));
            }
            let _ = SetForegroundWindow(hwnd);
        }
        WM_TIMER => {
            let _ = DestroyWindow(hwnd);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

fn fixture(title: &str) -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpszClassName: w!("ZeroModelTest"),
            lpfnWndProc: Some(fixture_proc),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        ensure!(RegisterClassW(&class) != 0, "test class");
        let hwnd = CreateWindowExW(
            Default::default(),
            class.lpszClassName,
            &HSTRING::from(title),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            520,
            475,
            None,
            None,
            None,
            None,
        )?;
        let control =
            |kind: PCWSTR, caption: PCWSTR, style: i32, id: usize, x, y, width, height| {
                CreateWindowExW(
                    Default::default(),
                    kind,
                    caption,
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style as u32),
                    x,
                    y,
                    width,
                    height,
                    hwnd,
                    HMENU(id as _),
                    None,
                    None,
                )
            };
        control(
            w!("BUTTON"),
            w!("Start"),
            BS_PUSHBUTTON,
            101,
            15,
            15,
            145,
            36,
        )?;
        control(w!("STATIC"), w!("Ready"), 0, 102, 180, 20, 175, 27)?;
        control(
            w!("BUTTON"),
            w!("Проверка"),
            BS_AUTOCHECKBOX,
            103,
            15,
            65,
            190,
            35,
        )?;
        let list = control(w!("LISTBOX"), w!(""), LBS_NOTIFY, 104, 240, 60, 210, 54)?;
        for item in [w!("First"), w!("Second")] {
            SendMessageW(
                list,
                LB_ADDSTRING,
                WPARAM(0),
                LPARAM(item.as_ptr() as isize),
            );
        }
        for (index, label) in [w!("Search"), w!("Строка"), w!("Private")]
            .into_iter()
            .enumerate()
        {
            let y = 127 + index as i32 * 45;
            control(w!("STATIC"), label, 0, 110 + 2 * index, 15, y, 110, 28)?;
            let flags = if index == 2 {
                ES_PASSWORD
            } else {
                ES_AUTOHSCROLL
            };
            control(w!("EDIT"), w!(""), flags, 111 + 2 * index, 130, y, 315, 26)?;
        }
        for (x, id) in [(15, 120), (180, 121)] {
            control(w!("BUTTON"), w!("Same"), BS_PUSHBUTTON, id, x, 280, 135, 34)?;
        }
        for (y, id) in [(320, 122), (357, 124)] {
            control(w!("STATIC"), w!("Twins"), 0, id, 15, y, 110, 28)?;
            control(w!("EDIT"), w!(""), ES_AUTOHSCROLL, id + 1, 130, y, 315, 26)?;
        }
        ensure!(SetTimer(hwnd, 1, 60_000, None) != 0, "fixture timer");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

struct Lab(Child);
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn attempt(source: &Source, mode: Mode, step: Step, consent: bool) -> Result<Outcome> {
    let frame = capture::take(source, None, 960, &AtomicBool::new(false))?.encoded()?;
    ensure!(
        frame.caption.as_deref() == Some(source.label()) && !frame.jpeg.is_empty(),
        "unexpected frame"
    );
    let (tx, rx) = mpsc::channel();
    let job = Job {
        mode,
        id: 1,
        generation: Arc::new(AtomicU64::new(1)),
        bus: Bus {
            tx,
            ctx: Default::default(),
        },
    };
    let description = step.description();
    thread::scope(|scope| {
        let worker = scope.spawn(move || review(source, step, &job, &frame));
        let mut pointed = false;
        while let Ok(event) = rx.recv_timeout(Duration::from_secs(6)) {
            match event {
                Event::Screen(1, Update::Point(x, y)) => pointed = x < 1000 && y < 1000,
                Event::Screen(1, Update::Confirm(a)) => {
                    ensure!(
                        pointed
                            && a.description.contains(source.label())
                            && a.description.ends_with(&description),
                        "wrong approval"
                    );
                    if consent {
                        source.validate()?;
                        let _ = a.accept.send(Grant::new(mode)?);
                    }
                    break;
                }
                _ => bail!("unexpected review event"),
            }
        }
        worker.join().unwrap()
    })
}

#[test]
#[ignore = "Requires ZERO_TEST_WINDOW=drive and an interactive Windows session. Uses real mouse and keyboard in an owned window."]
fn owned_window() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let option = std::env::var(OPT_IN).unwrap_or_default();
    if option == "fixture" {
        return fixture(&format!("Zero Model Test {}", std::process::id()));
    }
    ensure!(option == "drive", "explicit desktop test opt-in required");
    let mut lab = None;
    let report = {
        let _com = Com::shell()?;
        crate::launch::run("ZeroModelTestWindow", &|| false, || {
            let child = Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    TEST,
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(OPT_IN, "fixture")
                .spawn()?;
            let pid = child.id();
            lab = Some(Lab(child));
            Ok(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)? })
        })?
    };
    eprintln!("launch: {}", report.status);
    let mut lab = lab.unwrap();
    let pid = lab.0.id();
    let title = format!("Zero Model Test {pid}");
    let hwnd = unsafe { FindWindowW(w!("ZeroModelTest"), &HSTRING::from(&title))? };
    let (owner, created) = capture::identity(hwnd)?;
    ensure!(
        owner == pid && lab.0.try_wait()?.is_none(),
        "wrong fixture PID"
    );
    let handle = hwnd.0 as isize;
    let source = Source::Window {
        handle,
        pid,
        created,
        title,
    };
    assert_eq!(source, report.source);
    let toggle = Step::Toggle {
        name: "Проверка".into(),
    };
    let fill = |name: &str| Step::Fill {
        name: name.into(),
        value: "Карандаш 42 🙂".into(),
    };
    let press = |name: &str| Step::Press { name: name.into() };
    let mut failures = vec![];
    let mut check = |label: &str, result: Result<()>| match result {
        Ok(()) => eprintln!("PASS {label}"),
        Err(e) => {
            eprintln!("FAIL {label} — {e:#}");
            failures.push(label.to_string());
        }
    };
    let apply = |mode, step| -> Result<()> {
        ensure!(
            matches!(attempt(&source, mode, step, true)?, Outcome::Applied(_)),
            "missing control"
        );
        Ok(())
    };
    let focus = desktop::foreground();
    check(
        "Background cancelled",
        (|| {
            let reason = attempt(&source, Mode::Background, fill("Search"), false).unwrap_err();
            ensure!(reason.to_string().contains("Шаг отменён"), "{reason:#}");
            Ok(())
        })(),
    );
    check(
        "Background Unicode",
        apply(Mode::Background, fill("Search")),
    );
    check(
        "Background list",
        apply(
            Mode::Background,
            Step::Select {
                name: "Second".into(),
            },
        ),
    );

    for (label, step, reason) in [
        ("focus-taking native checkbox", toggle.clone(), "Drive"),
        ("focus-taking native button", press("Start"), "Drive"),
        ("duplicate", press("Same"), "единственного"),
        ("two edit fields", fill("Twins"), "единственного"),
        ("protected", fill("Private"), "Защищённое поле"),
        ("occupied", fill("Search"), "пустое поле"),
    ] {
        check(
            label,
            (|| {
                let err = attempt(&source, Mode::Background, step, false).unwrap_err();
                ensure!(format!("{err:#}").contains(reason), "{err:#}");
                Ok(())
            })(),
        );
    }
    thread::sleep(Duration::from_millis(180));
    check(
        "Background focus",
        (|| {
            ensure!(
                focus != handle && desktop::foreground() == focus,
                "foreground changed"
            );
            Ok(())
        })(),
    );
    ensure!(lab.0.try_wait()?.is_none(), "test closed");
    source.validate()?;
    unsafe {
        PostMessageW(hwnd, FOCUS, WPARAM(0), LPARAM(0))?;
    }
    // A background process may not activate itself. Wait for a voluntary
    // foreground switch instead of forcing it or sending input to another app.
    let deadline = Instant::now() + Duration::from_secs(25);
    while desktop::foreground() != handle {
        ensure!(
            lab.0.try_wait()?.is_none() && Instant::now() < deadline,
            "test window did not receive focus, Drive skipped"
        );
        thread::sleep(Duration::from_millis(100));
    }
    thread::sleep(Duration::from_millis(400));
    ensure!(desktop::foreground() == handle, "test window lost focus");
    check(
        "Drive button",
        (|| {
            apply(Mode::Drive, press("Start"))?;
            thread::sleep(Duration::from_millis(150));
            let mut clicks = 0;
            source.validate()?;
            ensure!(
                unsafe {
                    SendMessageTimeoutW(
                        hwnd,
                        WM_APP + 2,
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG,
                        500,
                        Some(&mut clicks),
                    )
                }
                .0 != 0
                    && clicks == 1,
                "expected one click, got {clicks}"
            );
            Ok(())
        })(),
    );
    check("Drive checkbox", apply(Mode::Drive, toggle));
    check("Drive Unicode", apply(Mode::Drive, fill("Строка")));
    source.validate()?;
    unsafe {
        PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0))?;
    }
    for _ in 0..30 {
        if lab.0.try_wait()?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    ensure!(
        source.validate().is_err(),
        "old source survived window close"
    );
    ensure!(failures.is_empty(), "failed checks: {failures:?}");
    Ok(())
}

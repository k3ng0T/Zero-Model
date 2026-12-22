//! Local stdio only. There is no listener, polling worker or client in a normal launch.
use crate::{config::Settings, diagnostics, intent};
use anyhow::{bail, ensure, Context, Result};
use eframe::egui;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, Write},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
mod protocol;
pub use protocol::serve;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Access {
    #[default]
    Preview,
    Commands,
    Screen,
}

#[derive(Clone)]
pub enum Work {
    Mode(Access),
    Plan(String),
    Task(String),
    Observe,
    Point(u16, u16),
}
impl Work {
    pub fn description(&self) -> String {
        match self {
            Self::Mode(Access::Commands) => {
                "Запрашивать локальные команды с подтверждением каждого плана".into()
            }
            Self::Mode(Access::Preview) => "Вернуться к предпросмотру".into(),
            Self::Mode(Access::Screen) => {
                "Запрашивать действия в выбранном вручную источнике".into()
            }
            Self::Plan(s) => format!("Проверить план Windows · {s}"),
            Self::Task(s) => format!("Передать модели экрана задачу · {s}"),
            Self::Observe => {
                "Отдать клиенту один видимый снимок. Клиент сможет сохранить или переслать его."
                    .into()
            }
            Self::Point(x, y) => format!("Показать метку на текущем изображении · {x}, {y}"),
        }
    }
}
#[derive(Clone)]
pub struct Pending {
    pub key: String,
    pub work: Work,
    pub until: Instant,
}

// Retain only labels and monotonic durations after a decision. Do not
// include the phrase, coordinates or a screenshot in the journal.
#[derive(serde::Serialize)]
struct Record {
    kind: &'static str,
    state: &'static str,
    elapsed_ms: u64,
    #[serde(skip)]
    created: Instant,
}
impl State {
    fn transition(&mut self, id: &str, status: &'static str) {
        if let Some(r) = self.history.get_mut(id) {
            r.state = status;
            r.elapsed_ms = r.created.elapsed().as_millis() as u64;
        }
    }
}
#[derive(Default)]
struct State {
    ctx: Option<egui::Context>,
    closed: bool,
    stop: bool,
    allow_once: bool,
    generation: Option<(Arc<std::sync::atomic::AtomicU64>, u64)>,
    pending: Option<Pending>,
    running: Option<String>,
    access: Access,
    history: BTreeMap<String, Record>,
    image: Option<(String, Instant, String)>,
}

#[derive(Clone, Default)]
pub struct Link(Arc<Mutex<State>>);
impl Link {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn attach(&self, ctx: egui::Context) {
        self.state().ctx = Some(ctx);
    }
    pub fn pending(&self) -> Option<Pending> {
        self.state().pending.clone()
    }
    pub fn bound_id(&self) -> Option<u64> {
        self.state().generation.as_ref().map(|(_, id)| *id)
    }
    pub fn active(&self) -> bool {
        let s = self.state();
        s.running.is_some() || s.pending.is_some()
    }
    pub fn running(&self) -> bool {
        self.state().running.is_some()
    }
    pub fn claim(&self, key: &str) -> Option<Work> {
        let mut s = self.state();
        if s.closed
            || s.stop
            || !s
                .pending
                .as_ref()
                .is_some_and(|p| p.key == key && p.until > Instant::now())
        {
            return None;
        }
        let p = s.pending.take()?;
        s.running = Some(p.key.clone());
        s.transition(&p.key, "running");
        Some(p.work)
    }
    pub fn once(&self, grant: bool) {
        self.state().allow_once = grant
    }
    pub fn once_allowed(&self) -> bool {
        self.state().allow_once
    }
    pub fn running_plan(&self) -> bool {
        let s = self.state();
        s.allow_once && s.running.is_some() && !s.stop && !s.closed
    }
    pub fn bind(&self, gen: Arc<std::sync::atomic::AtomicU64>, id: u64) -> Result<()> {
        let mut s = self.state();
        ensure!(
            !s.stop && !s.closed && s.running.is_some(),
            "Запрос отменён"
        );
        s.generation = Some((gen, id));
        Ok(())
    }
    pub fn grant(&self, mode: Access) {
        self.state().access = mode
    }
    pub fn revoke(&self) {
        let mut s = self.state();
        s.access = Access::Preview;
        if let Some((key, _, _)) = s.image.take() {
            s.transition(&key, "revoked");
        }
    }
    pub fn end(&self, status: &'static str) {
        let mut s = self.state();
        // A local result can arrive while the next external request is still
        // awaiting consent. Only a claimed operation can own a result.
        if s.running.is_none()
            && matches!(
                status,
                "reported" | "error" | "image_ready" | "marked" | "granted"
            )
        {
            return;
        }
        s.allow_once = false;
        s.generation = None;
        if let Some(k) = s.running.take().or_else(|| s.pending.take().map(|p| p.key)) {
            s.transition(&k, status);
        }
    }
    pub fn image(&self, key: &str, jpeg: &[u8]) -> Result<()> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        ensure!(jpeg.len() <= 1_000_000, "Кадр слишком большой");
        let mut s = self.state();
        ensure!(
            s.running.as_deref() == Some(key) && !s.stop && !s.closed,
            "Передача отменена"
        );
        if let Some((old, _, _)) = s.image.take() {
            s.transition(&old, "expired");
        }
        s.image = Some((
            key.into(),
            Instant::now() + Duration::from_secs(15),
            STANDARD.encode(jpeg),
        ));
        Ok(())
    }
    pub fn tick(&self, ctx: &egui::Context) -> (bool, bool) {
        let mut s = self.state();
        if let Some((_, until, _)) = &s.image {
            if Instant::now() >= *until {
                if let Some((id, _, _)) = s.image.take() {
                    s.transition(&id, "expired");
                }
            } else {
                ctx.request_repaint_after(until.saturating_duration_since(Instant::now()))
            }
        }
        let stop = std::mem::take(&mut s.stop);
        (s.closed, stop)
    }
    pub(crate) fn stop(&self, closed: bool) {
        let mut s = self.state();
        if let Some((gen, id)) = s.generation.as_ref() {
            use std::sync::atomic::Ordering;
            let _ = gen.compare_exchange(*id, id + 1, Ordering::AcqRel, Ordering::Acquire);
        }
        s.closed |= closed;
        s.stop = true;
        if let Some((key, _, _)) = s.image.take() {
            s.transition(&key, "revoked");
        }
        s.access = Access::Preview;
        let ctx = s.ctx.clone();
        drop(s);
        if let Some(ctx) = ctx {
            ctx.request_repaint()
        }
    }
    pub(crate) fn queue(&self, key: &str, work: Work) -> Result<Value> {
        let mut s = self.state();
        ensure!(!s.closed && !s.stop, "Session stopped");
        ensure!(!s.history.contains_key(key), "Duplicate operation ID");
        ensure!(s.history.len() < 1024, "Session limit reached");
        ensure!(s.pending.is_none() && s.running.is_none(), "Busy");
        match work {
            Work::Mode(_) => {}
            Work::Plan(_) => ensure!(s.access == Access::Commands, "Request commands mode first"),
            _ => ensure!(s.access == Access::Screen, "Request screen mode first"),
        }
        s.allow_once = false;
        let kind = match &work {
            Work::Plan(_) => "plan",
            Work::Mode(_) => "mode",
            Work::Observe => "observe",
            Work::Point(..) => "point",
            Work::Task(_) => "screen_task",
        };
        s.history.insert(
            key.into(),
            Record {
                kind,
                state: "awaiting_user",
                elapsed_ms: 0,
                created: Instant::now(),
            },
        );
        s.pending = Some(Pending {
            key: key.into(),
            work,
            until: Instant::now() + Duration::from_secs(30),
        });
        let ctx = s.ctx.clone();
        drop(s);
        if let Some(ctx) = ctx {
            ctx.request_repaint()
        }
        Ok(json!({"operation_id":key,"state":"awaiting_user"}))
    }
}

fn plan(phrase: &str) -> Result<Value> {
    let actions = intent::plan(phrase).context("Нет точного плана в каталоге")?;
    Ok(
        json!({"execution":false,"steps":actions.iter().map(intent::Action::describe).collect::<Vec<_>>(),
      "requires_original_window":actions.iter().any(intent::Action::needs_window)}),
    )
}

pub fn cli() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let values = args.iter().map(String::as_str).collect::<Vec<_>>();
    let output = match values.as_slice() {
        [] | ["help" | "--help" | "-h"] => {
            println!("zero-cli plan <phrase> | run <phrase> | commands | doctor [--defaults] | compare <baseline.json> <candidate.json> | mcp [--interactive]");
            return Ok(());
        }
        ["--version"] => json!({"version":env!("CARGO_PKG_VERSION")}),
        ["plan", text] => plan(text)?,
        ["commands"] => Value::Array(
            intent::TOOLS
                .iter()
                .map(|t| json!({"ru":t.ru,"en":t.en,"group":t.action.group()}))
                .collect(),
        ),
        ["doctor", "--defaults"] => diagnostics::doctor(&Settings::default()),
        ["doctor"] => {
            diagnostics::doctor(&Settings::load().context("Проверьте настройки Zero Model")?)
        }
        ["compare", base, candidate] => diagnostics::compare(base, candidate)?,
        ["run", text] => {
            ensure!(
                crate::session::routine(text).is_some(),
                "Нужна команда без привязки к исходному окну"
            );
            let link = Link::default();
            link.grant(Access::Commands);
            link.queue("cli", Work::Plan((*text).into()))?;
            crate::window(Some(link.clone()))?;
            json!({"state":link.state().history.get("cli").map(|r|r.state).unwrap_or("cancelled")})
        }
        ["mcp"] => return serve(io::stdin().lock(), io::stdout().lock(), None),
        ["mcp", "--interactive"] => {
            let link = Link::default();
            let rpc = link.clone();
            std::thread::spawn(move || {
                let _ = serve(io::stdin().lock(), io::stdout().lock(), Some(rpc.clone()));
                rpc.stop(true);
            });
            return crate::window(Some(link));
        }
        _ => bail!("Неизвестная команда. Введите zero-cli --help"),
    };
    println!("{output}");
    Ok(())
}

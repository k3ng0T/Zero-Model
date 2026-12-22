mod api;
mod app;
mod audio;
mod bridge;
mod capture;
mod config;
mod controls;
mod desktop;
mod diagnostics;
pub use bridge::cli;
mod guide;
#[cfg_attr(test, allow(dead_code))]
mod hotkeys;
mod intent;
mod launch;
mod programs;
mod realtime;
mod session;
mod ui;
mod vision;
mod voice;
mod whisper;
use eframe::egui;
use hotkeys::Hotkeys;
use intent::Action;
use std::sync::mpsc::Sender;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Dictate,
    Assistant,
    Live,
}

enum Event {
    Ready(Hotkeys, bool),
    Warning(String),
    Show,
    Press(Mode, isize),
    Release,
    Cancel,
    Audio(u64, Vec<i16>),
    MicSample(u64, Vec<i16>),
    Imported(u64, Vec<i16>),
    PartialAudio(u64, Vec<i16>),
    PartialText(u64, String),
    DictationProgress(u64, String),
    Edited(u64, String),
    SpeechStarted(u64),
    Meter(u64, f32),
    AudioError(u64, String),
    Transcript(u64, String),
    Quiet(u64),
    Delta(u64, String),
    Answer(u64, String),
    Spoken(u64, String),
    Proposal(u64, Vec<Action>),
    Preview(u64, Vec<Action>, String),
    ReviewCommands(u64, Vec<Action>, Vec<programs::Choice>),
    Guided(u64, launch::Receipt),
    DirectInput(u64, tokio::sync::mpsc::Receiver<realtime::Chunk>),
    DirectText(u64, String),
    DirectDone(u64, String, String),
    Result(u64, String),
    Error(u64, String),
    Models(u64, Vec<String>),
    Devices(Result<Vec<String>, String>),
    Screen(u64, vision::Update),
}
#[derive(Clone)]
struct Bus {
    tx: Sender<Event>,
    ctx: egui::Context,
}
impl Bus {
    fn send(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            self.ctx.request_repaint();
        }
    }
}
pub fn gui() -> anyhow::Result<()> {
    window(None)
}
fn window(client: Option<bridge::Link>) -> anyhow::Result<()> {
    let api = api::Api::new()?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let handle = rt.handle().clone();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([820., 680.])
            .with_min_inner_size([570., 490.]),
        ..Default::default()
    };
    eframe::run_native(
        concat!("Zero Model · v", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(move |cc| {
            let mut app = app::App::new(cc.egui_ctx.clone(), api, handle);
            if let Some(link) = client {
                app.attach_client(link);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    rt.shutdown_timeout(std::time::Duration::from_millis(500));
    Ok(())
}

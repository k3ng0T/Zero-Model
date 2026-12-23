use crate::{
    api::Api,
    audio, capture,
    config::{Chat, Service, Settings},
    desktop, intent, vision, voice, Bus, Event, Hotkeys, Mode,
};
use eframe::egui;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, task::JoinHandle};

#[derive(Default)]
enum OperationTime {
    #[default]
    Idle,
    Running(Instant),
    Finished(Duration),
}

pub struct App {
    pub metrics: crate::diagnostics::Metrics,
    pub client: Option<crate::bridge::Link>,
    pub keyphrase: Option<(String, audio::Keyphrase)>,
    pub filter_voice: bool,
    live_budget: voice::LiveBudget,
    pub voice: voice::Voice,
    pub screen: vision::Screen,
    pub cfg: Settings,
    pub draft: Settings,
    pub config_open: bool,
    pub settings_tab: crate::ui::SettingsTab,
    pub services: [String; 8],
    pub board: crate::session::Board,
    pub live: crate::session::Live,
    pub guide_request: Option<String>,
    pub offered: Option<(capture::Source, Instant)>,
    pub live_preview: Option<(Vec<intent::Action>, Instant)>,
    pub direct_frame: bool,
    pub direct_audio: bool,
    pub last_direct: bool,
    pub last_standby: bool,
    pub dnd: bool,
    pub groq_missing: bool,
    pub devices: Vec<String>,
    pub models: Vec<String>,
    pub listing_vision: bool,
    pub filter: String,
    pub status: String,
    pub input: String,
    pub transcript: String,
    pub output: String,
    pub history: Vec<(String, String)>,
    pub mode: Option<Mode>,
    pub recording: bool,
    pub busy: bool,
    pub level: f32,
    pub allow: bool,
    pub headphones: bool,
    pub tray: bool,
    pub overlay: bool,
    pub hide_at: Option<Instant>,
    pub commands: bool,
    pub command_filter: String,
    pub pending_commands: Option<PendingCommands>,
    pub speech_stop: Option<Arc<AtomicBool>>,
    pub warning: String,
    pub message: String,
    bus: Bus,
    rx: Receiver<Event>,
    api: Api,
    runtime: Handle,
    handle: Option<JoinHandle<()>>,
    hotkeys: Option<Hotkeys>,
    gen: Arc<AtomicU64>,
    capture_id: u64,
    stop: Arc<AtomicBool>,
    target: Option<Sender<String>>,
    command_target: Option<desktop::CommandTarget>,
    timer: OperationTime,
    watching: bool,
}
pub struct PendingCommands {
    actions: Vec<intent::Action>,
    pub applications: Vec<crate::programs::Choice>,
    id: u64,
    expires: Instant,
}
enum CommandSource {
    Local,
    Model,
    Approved(Vec<crate::programs::Choice>),
}
impl CommandSource {
    fn needs_review(&self, actions: &[intent::Action]) -> bool {
        matches!(self, Self::Model)
            || actions.len() > 1
            || actions.iter().any(intent::Action::confirmation)
    }
}
impl App {
    pub fn new(ctx: egui::Context, api: Api, runtime: Handle) -> Self {
        let (tx, rx) = mpsc::channel();
        let bus = Bus {
            tx,
            ctx: ctx.clone(),
        };
        let (cfg, warning) = match Settings::load() {
            Ok(s) => (s, String::new()),
            Err(err) => (
                Settings::default(),
                format!("Не удалось прочитать настройки. {err}"),
            ),
        };
        #[cfg(not(test))]
        let notify = bus.clone();
        #[cfg(not(test))]
        thread::spawn(move || {
            if let Err(e) = crate::hotkeys::run(notify.clone()) {
                notify.send(Event::Warning(e.to_string()))
            }
        });
        crate::ui::style(&ctx);
        Self {
            metrics: Default::default(),
            client: None,
            keyphrase: None,
            filter_voice: false,
            live_budget: Default::default(),
            voice: Default::default(),
            screen: Default::default(),
            groq_missing: !cfg!(test) && cfg.uses_groq() && Service::Groq.read().is_err(),
            draft: cfg.clone(),
            cfg,
            config_open: false,
            settings_tab: Default::default(),
            services: Default::default(),
            board: if cfg!(test) {
                Default::default()
            } else {
                crate::session::Board::load().unwrap_or_else(|e| crate::session::Board {
                    message: format!("Не удалось прочитать задачи. {e}"),
                    open: true,
                    ..Default::default()
                })
            },
            live: Default::default(),
            guide_request: None,
            offered: None,
            live_preview: None,
            direct_frame: false,
            direct_audio: false,
            last_direct: false,
            last_standby: false,
            dnd: false,
            devices: vec![],
            models: vec![],
            listing_vision: false,
            filter: String::new(),
            status: "Готово".into(),
            input: String::new(),
            transcript: String::new(),
            output: String::new(),
            history: vec![],
            mode: None,
            recording: false,
            busy: false,
            level: 0.,
            allow: false,
            headphones: false,
            tray: false,
            overlay: false,
            hide_at: None,
            commands: false,
            command_filter: String::new(),
            pending_commands: None,
            speech_stop: None,
            warning,
            message: String::new(),
            bus,
            rx,
            api,
            runtime,
            handle: None,
            hotkeys: None,
            gen: Arc::new(AtomicU64::new(0)),
            capture_id: 0,
            stop: Default::default(),
            target: None,
            command_target: None,
            timer: OperationTime::Idle,
            watching: false,
        }
    }
    fn id(&self) -> u64 {
        self.gen.load(Ordering::Acquire)
    }
    fn invalidate(&mut self) {
        self.client_end("cancelled");
        if let Some(stop) = self.speech_stop.take() {
            stop.store(true, Ordering::Release);
        }
        self.pending_commands = None;
        self.guide_request = None;
        self.offered = None;
        self.live_preview = None;
        self.live.action_ready = false;
        self.live.awaiting_audio = false;
        self.command_target = None;
        self.voice.stop_partial();
        if matches!(self.timer, OperationTime::Running(_)) {
            self.metrics.cancelled += 1;
        }
        self.timer = OperationTime::Idle;
        self.screen.reset_turn();
        self.gen.fetch_add(1, Ordering::AcqRel);
        if let Some(h) = self.handle.take() {
            h.abort();
        }
        self.busy = false;
        self.hide_at = None;
    }
    pub fn cancel(&mut self) {
        if let Some(link) = &self.client {
            link.revoke();
        }
        self.direct_frame = false;
        self.screen.disconnect();
        self.reset_input();
    }
    fn reset_input(&mut self) {
        self.invalidate();
        self.live = Default::default();
        self.voice = Default::default();
        self.capture_id += 1;
        self.stop.store(true, Ordering::Release);
        self.target = None;
        self.recording = false;
        self.mode = None;
        self.overlay = false;
        self.level = 0.;
        self.status = "Остановлено".into();
    }
    fn begin_timing(&mut self) {
        self.metrics.first_seen = false;
        self.timer = OperationTime::Running(Instant::now());
    }
    pub fn elapsed(&self) -> Option<Duration> {
        match self.timer {
            OperationTime::Finished(elapsed) => Some(elapsed),
            _ => None,
        }
    }
    fn finish(&mut self, status: &str) {
        self.busy = false;
        self.target = None;
        self.status = status.into();
        // A later TTS completion must not change the time to the answer.
        if let OperationTime::Running(started) = self.timer {
            let elapsed = started.elapsed();
            self.metrics.total.add(elapsed);
            self.timer = OperationTime::Finished(elapsed);
        }
        if self.overlay && !self.recording {
            // The detached voice viewport can otherwise keep the last
            // recording status even after the main window has finished.
            self.bus
                .ctx
                .request_repaint_of(crate::ui::voice_overlay_id());
            self.hide_at = Some(Instant::now() + Duration::from_secs(6))
        }
    }
    pub fn refresh_devices(&self) {
        let bus = self.bus.clone();
        thread::spawn(move || {
            bus.send(Event::Devices(audio::devices().map_err(|e| e.to_string())))
        });
    }
    pub fn save(&mut self) {
        if self.services.iter().any(|key| !key.trim().is_empty()) {
            self.message = "У ключа API нажмите «Записать» или очистите поле нового ключа.".into();
            return;
        }
        if let Err(e) = self.draft.save() {
            self.message = e.to_string();
            return;
        }
        self.cancel();
        self.history.clear();
        self.board.clear_memory();
        self.last_direct = false;
        self.direct_audio = false;
        if self.draft.speech != crate::config::Speech::Whisper
            || !self.draft.whisper_managed
            || self.draft.whisper_cpu != self.cfg.whisper_cpu
            || self.draft.power() != self.cfg.power()
        {
            self.api.reset_whisper();
        }
        self.metrics = Default::default();
        self.cfg = self.draft.clone();
        if self
            .keyphrase
            .as_ref()
            .is_some_and(|(mic, _)| *mic != self.cfg.microphone)
        {
            self.keyphrase = None;
            self.filter_voice = false;
        }
        self.groq_missing = self.cfg.uses_groq() && Service::Groq.read().is_err();
        if let Some(h) = &self.hotkeys {
            h.update(self.cfg.dictate_key, self.cfg.assistant_key);
        }
        self.config_open = false;
        self.services = Default::default();
        self.status = "Настройки сохранены".into();
    }
    pub fn release_ollama(&mut self, model: String) {
        if self.busy || self.recording || !self.config_open {
            return;
        }
        self.cancel();
        let api = self.api.clone();
        let bus = self.bus.clone();
        let id = self.id();
        let port = self.cfg.ollama_port;
        self.busy = true;
        self.message = "Проверяю загруженные модели Ollama…".into();
        self.handle = Some(self.runtime.spawn(async move {
            bus.send(match api.release_model(port, model.trim()).await {
                Ok(t) => Event::Result(id, t),
                Err(e) => Event::Error(id, e.to_string()),
            });
        }));
    }
    pub fn fetch_models(&mut self, vision: bool) {
        self.cancel();
        self.begin_timing();
        self.listing_vision = vision;
        self.filter.clear();
        self.message = "Загружаю модели…".into();
        self.models.clear();
        let api = self.api.clone();
        let s = if vision {
            self.draft.for_screen()
        } else {
            self.draft.clone()
        };
        let bus = self.bus.clone();
        let id = self.id();
        self.busy = true;
        self.handle = Some(self.runtime.spawn(async move {
            bus.send(match api.models(&s).await {
                Ok(models) => Event::Models(id, models),
                Err(e) => Event::Error(id, e.to_string()),
            });
        }));
    }
    pub fn start(&mut self, mode: Mode, hotkey_window: Option<isize>) {
        self.begin_capture(mode, hotkey_window, false, false);
    }
    pub fn start_standby(&mut self) {
        if !self
            .keyphrase
            .as_ref()
            .is_some_and(|(mic, _)| *mic == self.cfg.microphone)
        {
            self.status = "Сначала запишите два образца обращения в настройках микрофона".into();
            return;
        }
        self.begin_capture(Mode::Live, None, true, false);
    }
    fn begin_capture(
        &mut self,
        mode: Mode,
        hotkey_window: Option<isize>,
        standby: bool,
        direct: bool,
    ) {
        if mode == Mode::Live && self.dnd {
            self.status = "Выключите «Не беспокоить», чтобы запустить Live".into();
            return;
        }
        let share = direct && self.direct_frame && self.screen.connected;
        if direct {
            if let Err(e) = self.check_direct(share) {
                self.status = e.to_string();
                return;
            }
        }
        if mode == Mode::Dictate || standby {
            self.cancel();
        } else {
            self.reset_input();
        }
        self.transcript.clear();
        self.output.clear();
        self.warning.clear();
        // A hotkey can arrive during a focus switch with no foreground HWND.
        // Still track its release, but never insert into a replacement window.
        self.overlay = hotkey_window.is_some();
        let window = hotkey_window.unwrap_or_default();
        self.mode = Some(mode);
        if mode == Mode::Assistant && self.allow {
            self.command_target = desktop::CommandTarget::snapshot(window);
        }
        if let Err(e) = if direct {
            Ok(())
        } else {
            self.cfg.check_speech()
        } {
            self.finish(&e.to_string());
            return;
        }
        if mode == Mode::Live {
            self.live.start(direct, share);
            self.last_direct = direct;
        }
        self.voice.standby = standby;
        self.status = if direct {
            "Прямой Live · жду речь"
        } else if standby {
            "Жду обращение · локально"
        } else if mode == Mode::Live && self.cfg.wake {
            "Жду «Окей, Кинни»"
        } else if mode == Mode::Live {
            "Слушаю до паузы"
        } else {
            "Идёт запись"
        }
        .into();
        self.stop = Arc::new(AtomicBool::new(false));
        self.recording = true;
        let stop = self.stop.clone();
        let bus = self.bus.clone();
        let name = self.cfg.microphone.clone();
        let speech = self.cfg.speech;
        let cid = self.capture_id;
        let live = mode == Mode::Live;
        let opts = audio::Recording {
            direct: direct.then(|| crate::realtime::Mic::new(bus.clone(), cid)),
            game: self.cfg.game_audio,
            pause_ms: self.cfg.pause_ms,
            echo: self.duplex_enabled().then(|| self.voice.echo.clone()),
            diagnostic: false,
            live,
            dictate: mode == Mode::Dictate,
            noisy: self.cfg.noisy_room,
            partials: !self.cfg.economy
                && !direct
                && self.cfg.speech.local()
                && self.cfg.partials
                && !(live && self.filter_voice)
                && !standby
                && !(live && self.cfg.wake),
            mute_input: self.voice.mute_input.clone(),
        };
        thread::spawn(move || {
            if let Err(e) = if direct { Ok(()) } else { speech.check_key() } {
                bus.send(Event::AudioError(cid, e.to_string()));
                return;
            }
            let result = audio::record(
                &name,
                opts,
                stop,
                || bus.send(Event::SpeechStarted(cid)),
                |pcm| bus.send(Event::Audio(cid, pcm)),
                |level| bus.send(Event::Meter(cid, level)),
                |pcm| bus.send(Event::PartialAudio(cid, pcm)),
            );
            if let Err(e) = result {
                bus.send(Event::AudioError(cid, e.to_string()));
            }
        });
        if mode == Mode::Dictate && !self.cfg.preview && window != 0 {
            // COM elements stay in their apartment. Dropping the sender cancels a pending insert.
            let (tx, rx) = mpsc::channel::<String>();
            self.target = Some(tx);
            let bus = self.bus.clone();
            let gen = self.gen.clone();
            let id = self.id();
            thread::spawn(move || {
                let com = desktop::Com::init();
                let target = com
                    .as_ref()
                    .map_err(|e| anyhow::anyhow!(e.to_string()))
                    .and_then(|_| desktop::Target::snapshot(window));
                if let Ok(text) = rx.recv() {
                    let r =
                        target.and_then(|t| t.insert(&text, || gen.load(Ordering::Acquire) != id));
                    bus.send(match r {
                        Ok(()) => Event::Result(id, "Ввод передан Windows".into()),
                        Err(e) => Event::Error(id, format!("Проверьте поле. {e}")),
                    });
                }
            });
        }
    }
    pub fn release(&mut self) {
        if self.recording && self.mode != Some(Mode::Live) {
            self.voice.stop_partial();
            self.begin_timing();
            self.recording = false;
            self.busy = true;
            self.level = 0.;
            self.stop.store(true, Ordering::Release);
            self.status = "Завершаю запись".into();
        }
    }
    fn audio(&mut self, samples: Vec<i16>) {
        if self.live.direct || self.live.ignore_utterance {
            return;
        }
        if self.mode == Some(Mode::Live) && !self.accept_audio(&samples) {
            return;
        }
        if self.mode == Some(Mode::Live) && !self.charge_live() {
            return;
        }
        if self.mode == Some(Mode::Dictate) && samples.len() == audio::DICTATION_LIMIT {
            self.voice.stop_partial();
            self.target = None;
            self.recording = false;
            self.level = 0.;
            self.voice.imported = Some(Arc::new(samples));
            self.finish("Диктовка достигла 10 минут. Запись в памяти, подтвердите распознавание в черновик.");
            return;
        }
        self.recognize(Arc::new(samples));
    }
    fn recognize(&mut self, samples: Arc<Vec<i16>>) {
        self.voice.stop_partial();
        self.voice.recognition_started = Some(Instant::now());
        self.voice.metrics = None;
        self.voice.duration = Duration::from_secs_f64(samples.len() as f64 / audio::RATE as f64);
        if self.mode == Some(Mode::Live) {
            self.invalidate();
            self.begin_timing();
        }
        self.busy = true;
        self.output.clear();
        self.transcript.clear();
        self.status =
            if self.cfg.speech == crate::config::Speech::Whisper && self.cfg.whisper_managed {
                "Распознаю в Whisper · Esc для отмены"
            } else if self.cfg.speech == crate::config::Speech::Ollama {
                "Распознаю в Ollama · первый запуск может занять несколько минут · Esc для отмены"
            } else {
                "Распознаю речь"
            }
            .into();
        let dictate = self.mode == Some(Mode::Dictate);
        if dictate {
            self.voice.retry = Some(samples.clone());
        }
        let live = self.mode == Some(Mode::Live);
        let api = self.api.clone();
        let s = self.cfg.clone();
        let bus = self.bus.clone();
        let id = self.id();
        self.handle = Some(self.runtime.spawn(async move {
            let result = if dictate {
                voice::dictate(&api, &s, &samples, |t| {
                    bus.send(Event::DictationProgress(id, t))
                })
                .await
            } else {
                api.transcribe(&s, &samples).await
            };
            bus.send(match result {
                Ok(t) => Event::Transcript(id, t),
                Err(e) if live && e.is::<crate::api::NoSpeech>() => Event::Quiet(id),
                Err(e) => Event::Error(id, e.to_string()),
            });
        }));
    }
    pub fn submit(&mut self) {
        if self.input.trim().is_empty() {
            return;
        }
        let live = self.mode == Some(Mode::Live) && self.recording;
        if live && self.live.direct {
            self.status = "Остановите прямой Live перед текстовым запросом".into();
            return;
        }
        if live {
            // The typed correction supersedes any speech already in progress.
            self.live.ignore_utterance = true;
            self.invalidate();
            if !self.charge_live() {
                return;
            }
        } else {
            self.reset_input();
            self.mode = Some(Mode::Assistant);
        }
        self.begin_timing();
        let q = std::mem::take(&mut self.input);
        self.output.clear();
        self.transcript = q.trim().to_string();
        self.process()
    }
    fn process(&mut self) {
        let id = self.id();
        let bus = self.bus.clone();
        if self.mode == Some(Mode::Dictate) {
            if self
                .target
                .as_ref()
                .is_some_and(|t| t.send(self.transcript.clone()).is_ok())
            {
                self.status = "Ввожу текст".into();
                return;
            }
            self.finish("Текст готов · черновик");
            return;
        }
        if self.mode == Some(Mode::Live)
            && matches!(
                self.transcript
                    .trim()
                    .trim_end_matches(['.', '!'])
                    .to_lowercase()
                    .as_str(),
                "стоп" | "stop" | "отмена"
            )
        {
            self.cancel();
            return;
        }
        if self.local_session_request() {
            return;
        }
        if self.screen.connected {
            self.live.action_ready = self.mode == Some(Mode::Live) && self.screen.mode.acts();
            self.see();
            return;
        }
        if self.screen.stream.is_some() {
            self.finish("Включён локальный просмотр. Для вопросов разрешите передачу экрана.");
            return;
        }
        if let Some((launch, question)) = crate::session::launch_guide(&self.transcript) {
            self.guide_request = Some(question);
            self.route_commands(vec![launch], CommandSource::Model);
            return;
        }
        if let Some(actions) = intent::plan(&self.transcript) {
            let source = if self.cfg.speech == crate::config::Speech::Gemini {
                CommandSource::Model
            } else {
                CommandSource::Local
            };
            self.route_commands(actions, source);
            return;
        }
        if self.cfg.chat == Chat::Off {
            self.finish(
                "Команда не найдена. Для вопросов выберите модель в «Настройки → Ассистент».",
            );
            return;
        }
        let history = self.board.with_context(&self.history);
        let text = self.transcript.clone();
        let api = self.api.clone();
        let cfg = self.cfg.clone();
        self.status = "Получаю ответ".into();
        self.busy = true;
        self.handle = Some(self.runtime.spawn(async move {
            let r = api
                .reply(&cfg, &text, &history, |part| {
                    bus.send(Event::Delta(id, part))
                })
                .await;
            bus.send(match r {
                Ok(crate::api::Reply::Text(text)) => Event::Answer(id, text),
                Ok(crate::api::Reply::Proposal(actions)) => Event::Proposal(id, actions),
                Err(e) => Event::Error(id, e.to_string()),
            })
        }));
    }
    fn route_commands(&mut self, actions: Vec<intent::Action>, source: CommandSource) {
        if self.screen.connected || self.screen.stream.is_some() {
            self.finish("Во время просмотра команды Windows отключены");
            return;
        }
        let window_action = actions.iter().any(intent::Action::needs_window);
        let preview = if self.mode != Some(Mode::Assistant) {
            Some("Предпросмотр · в Live команды не выполняются. Используйте «Спросить».".into())
        } else if window_action
            && (self.command_target.is_none() || matches!(source, CommandSource::Model))
        {
            // Bringing the approval window to the foreground would invalidate this target.
            Some(format!("Предпросмотр · произнесите точную команду из каталога через Ctrl + Shift + {} в исходном окне с разрешёнными командами.", self.cfg.assistant_key))
        } else if !self.command_permission() {
            Some("Предпросмотр · включите «Разрешить команды Windows на этот сеанс» и повторите запрос.".into())
        } else {
            None
        };
        if let Some(reason) = preview {
            self.bus.send(Event::Preview(self.id(), actions, reason));
            return;
        }
        // The worker must resolve app identities and the exact new volume
        // before review. It enforces the same model approval rule.
        let needs_lookup = actions.iter().any(|a| a.app_query().is_some())
            || matches!(actions.as_slice(), [intent::Action::Adjust(1..)]);
        if !needs_lookup && source.needs_review(&actions) {
            self.review_commands(actions, Vec::new());
        } else {
            self.run_commands(actions, source);
        }
    }
    fn review_commands(
        &mut self,
        actions: Vec<intent::Action>,
        applications: Vec<crate::programs::Choice>,
    ) {
        self.output = actions
            .iter()
            .map(intent::Action::describe)
            .collect::<Vec<_>>()
            .join("\n");
        self.finish("Проверьте действия · подтверждение доступно 30 секунд");
        self.overlay = false;
        self.pending_commands = Some(PendingCommands {
            actions,
            applications,
            id: self.id(),
            expires: Instant::now() + Duration::from_secs(30),
        });
        self.bus.send(Event::Show);
    }
    pub fn confirm_commands(&mut self) {
        let Some(pending) = self.pending_commands.take() else {
            return;
        };
        if self.id() != pending.id
            || !self.command_permission()
            || self.mode != Some(Mode::Assistant)
            || self.screen.connected
            || self.busy
            || self.recording
            || pending.applications.iter().any(|a| !a.ready())
            || Instant::now() >= pending.expires
        {
            self.finish("Подтверждение недействительно · повторите запрос");
            return;
        }
        self.begin_timing();
        self.run_commands(
            pending.actions,
            CommandSource::Approved(pending.applications),
        );
    }
    fn run_commands(&mut self, mut actions: Vec<intent::Action>, source: CommandSource) {
        if self.screen.connected || self.screen.stream.is_some() {
            self.finish("Во время просмотра команды Windows отключены");
            return;
        }
        let guiding = self.guide_request.is_some() && actions.len() == 1;
        let has_programs = actions.iter().any(|a| a.app_query().is_some());
        self.status = if has_programs {
            "Ищу приложения в Windows"
        } else {
            "Выполняю команду"
        }
        .into();
        self.busy = true;
        let target = self.command_target.take();
        let gen = self.gen.clone();
        let bus = self.bus.clone();
        let id = self.dispatch_id();
        thread::spawn(move || {
            let cancelled = || gen.load(Ordering::Acquire) != id;
            let result = (|| -> anyhow::Result<Event> {
                let _com = desktop::Com::shell()?;
                let catalog = if has_programs {
                    crate::programs::Catalog::read(&cancelled)?
                } else {
                    Default::default()
                };
                let choices = if let CommandSource::Approved(approved) = source {
                    approved
                } else {
                    desktop::resolve_increase(&mut actions, desktop::current_volume)?;
                    let choices = catalog.resolve(&actions)?;
                    if source.needs_review(&actions)
                        || choices.iter().any(crate::programs::Choice::needs_review)
                    {
                        return Ok(Event::ReviewCommands(id, actions, choices));
                    }
                    choices
                };
                catalog.validate(&actions, &choices)?;
                if guiding {
                    let receipt = if let Some(query) = actions[0].app_query() {
                        catalog.launch(query, &choices, &cancelled)?
                    } else if let intent::Action::App(name) = &actions[0] {
                        desktop::launch_builtin(name, &cancelled)?
                    } else {
                        anyhow::bail!("Нужна одна программа")
                    };
                    return Ok(Event::Guided(id, receipt));
                }
                let report = intent::run(&actions, cancelled, |action| {
                    if let Some(query) = action.app_query() {
                        Ok(catalog.launch(query, &choices, &cancelled)?.status)
                    } else {
                        desktop::execute(action, target, cancelled)
                    }
                })?;
                Ok(Event::Result(id, report))
            })();
            if !cancelled() {
                bus.send(result.unwrap_or_else(|err| Event::Error(id, err.to_string())));
            }
        });
    }
    pub fn stop_speaking(&mut self) {
        if let Some(stop) = &self.speech_stop {
            stop.store(true, Ordering::Release);
            self.status = "Останавливаю озвучивание".into();
        }
    }
    fn answer(&mut self, text: String) {
        self.output = text.clone();
        let history = if self.screen.connected {
            self.screen.previous.get_or_insert_with(Vec::new)
        } else {
            &mut self.history
        };
        crate::session::remember(history, self.transcript.clone(), text.clone());
        self.finish("Ответ готов");
        if self.cfg.tts
            && (self.mode != Some(Mode::Live) || self.headphones || self.cfg.speaker_mode)
        {
            let mute = self.voice.mute_input.clone();
            let echo = self.duplex_enabled().then(|| self.voice.echo.clone());
            if echo.is_some() {
                self.voice.last_spoken = Some((text.clone(), Instant::now()));
            } else if self.mode == Some(Mode::Live) && !self.headphones {
                mute.store(true, Ordering::Release);
                self.level = 0.;
            }
            let id = self.id();
            let gen = self.gen.clone();
            let bus = self.bus.clone();
            self.busy = true;
            self.status = "Озвучиваю ответ".into();
            let stop = Arc::new(AtomicBool::new(false));
            self.speech_stop = Some(stop.clone());
            let (language, rate, volume) = (
                self.cfg.tts_language.clone(),
                self.cfg.tts_rate,
                self.cfg.tts_volume,
            );
            thread::spawn(move || {
                let r = desktop::speak(&text, &language, rate, volume, echo.as_ref(), || {
                    stop.load(Ordering::Acquire) || gen.load(Ordering::Acquire) != id
                });
                mute.store(false, Ordering::Release);
                let msg = match r {
                    Ok(()) if stop.load(Ordering::Acquire) => "Озвучивание остановлено".into(),
                    Ok(()) => "Ответ готов".into(),
                    Err(e) => format!("Не удалось озвучить ответ. {e}"),
                };
                bus.send(Event::Spoken(id, msg));
            });
        }
    }
    pub fn events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Ready(h, tray) => {
                    h.update(self.cfg.dictate_key, self.cfg.assistant_key);
                    self.tray = tray;
                    self.hotkeys = Some(h);
                }
                Event::Warning(s) => self.warning = s,
                Event::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                Event::Press(mode, w) if !self.config_open => self.start(mode, Some(w)),
                Event::Cancel => {
                    if self.config_open && self.busy {
                        self.message = "Проверка подключения отменена".into();
                    }
                    self.cancel();
                }
                Event::Release if self.overlay => self.release(),
                Event::Meter(id, v) if self.capture_id == id => self.level = v,
                Event::Audio(id, pcm) if self.capture_id == id => self.audio(pcm),
                Event::MicSample(id, pcm) if self.id() == id => {
                    self.message = if audio::voiced(&pcm) {
                        "Проба готова · можно прослушать на этом ПК"
                    } else {
                        "Тихий сигнал. Проверьте устройство или уровень."
                    }
                    .into();
                    self.voice.sample = Some(Arc::new(pcm));
                    self.level = 0.;
                    self.recording = false;
                    self.finish("Проба готова");
                }
                Event::Imported(id, pcm) if self.id() == id => {
                    self.voice.imported = Some(Arc::new(pcm));
                    self.finish("WAV загружен на этом ПК. Подтвердите распознавание.");
                }
                Event::PartialAudio(cid, pcm)
                    if self.capture_id == cid && self.recording && !self.live.ignore_utterance =>
                {
                    self.preview_audio(pcm)
                }
                Event::PartialText(id, t) if self.id() == id && self.recording && !self.busy => {
                    self.voice.partial = t
                }
                Event::DictationProgress(id, t) if self.id() == id => self.transcript = t,
                Event::Edited(id, t) if self.id() == id => {
                    self.voice
                        .original
                        .get_or_insert_with(|| self.transcript.clone());
                    self.transcript = t;
                    self.finish("Черновик обновлён · проверьте текст");
                }
                Event::SpeechStarted(id)
                    if self.capture_id == id && self.mode == Some(Mode::Live) =>
                {
                    self.live.ignore_utterance = false;
                    // A random sound in standby must not cancel a response, open the
                    // cloud path, or steal the next user turn.
                    if self.voice.standby && self.voice.armed_until.is_none() {
                        continue;
                    }
                    if !self.voice.standby && self.filter_voice && self.busy {
                        // Wait for the voice check before interrupting an active reply.
                        continue;
                    }
                    if let Some((_, at)) = self
                        .voice
                        .last_spoken
                        .as_mut()
                        .filter(|_| self.speech_stop.is_some())
                    {
                        *at = Instant::now();
                    }
                    self.invalidate();
                    self.live.awaiting_audio = true;
                    self.output.clear();
                    self.voice.armed_phrase = self
                        .voice
                        .armed_until
                        .take()
                        .is_some_and(|until| Instant::now() < until);
                    self.status = "Слушаю новую фразу".into();
                }
                Event::AudioError(id, s) if self.capture_id == id => {
                    if self.mode == Some(Mode::Live) {
                        self.pause_live(&s);
                        continue;
                    }
                    self.capture_id += 1;
                    self.voice.armed_until = None;
                    self.voice.armed_phrase = false;
                    self.recording = false;
                    self.level = 0.;
                    self.invalidate();
                    self.finish(&s);
                }
                Event::Transcript(id, t) if self.id() == id => {
                    if let Some(started) = self.voice.recognition_started.take() {
                        let duration = started.elapsed();
                        self.metrics.speech.add(duration);
                        self.voice.metrics = Some(duration);
                    }
                    self.accept_transcript(t);
                }
                Event::Quiet(id) if self.id() == id => {
                    self.voice.armed_phrase = false;
                    self.speech_stop = None;
                    self.finish("Речь не распознана · продолжаю слушать");
                }
                Event::Delta(id, t) if self.id() == id => {
                    if let OperationTime::Running(started) = self.timer {
                        if !self.metrics.first_seen && !t.is_empty() {
                            self.metrics.first.add(started.elapsed());
                            self.metrics.first_seen = true;
                        }
                    }
                    self.output.push_str(&t)
                }
                Event::Spoken(id, msg) if self.id() == id && self.speech_stop.is_some() => {
                    if let Some((_, at)) = self.voice.last_spoken.as_mut() {
                        *at = Instant::now();
                    }
                    self.speech_stop = None;
                    self.finish(&msg);
                }
                Event::Answer(id, t) if self.id() == id => self.answer(t),
                Event::ReviewCommands(id, actions, choices)
                    if self.id() == id
                        && self.command_permission()
                        && self.mode == Some(Mode::Assistant)
                        && !self.screen.connected =>
                {
                    self.review_commands(actions, choices);
                }
                Event::Proposal(id, actions)
                    if self.id() == id
                        && !self.screen.connected
                        && !self.live.direct
                        && matches!(self.mode, Some(Mode::Assistant | Mode::Live)) =>
                {
                    self.route_commands(actions, CommandSource::Model);
                }
                Event::Guided(id, receipt)
                    if self.id() == id
                        && self.guide_request.is_some()
                        && self.allow
                        && self.mode == Some(Mode::Assistant)
                        && !self.screen.connected =>
                {
                    self.board.active_mut().last = Some((Instant::now(), receipt.status.clone()));
                    self.finish(&receipt.status);
                    self.offered = Some((receipt.source, Instant::now() + Duration::from_secs(30)));
                    self.overlay = false;
                }
                Event::Preview(id, actions, reason) if self.id() == id => {
                    if self.mode == Some(Mode::Live)
                        && !self.voice.standby
                        && !actions.iter().any(intent::Action::needs_window)
                    {
                        self.live_preview =
                            Some((actions.clone(), Instant::now() + Duration::from_secs(30)));
                    }
                    self.output = actions
                        .iter()
                        .map(intent::Action::describe)
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.finish(&reason);
                }
                Event::Result(id, t) if self.id() == id => {
                    self.client_end("reported");
                    if self.config_open {
                        self.message = t.clone();
                    }
                    if !self.config_open && self.mode == Some(Mode::Assistant) {
                        self.board.active_mut().last = Some((Instant::now(), t.clone()))
                    }
                    self.finish(&t)
                }
                Event::DirectInput(cid, input)
                    if cid == self.capture_id
                        && self.live.direct
                        && self.recording
                        && self.live.awaiting_audio =>
                {
                    self.live.awaiting_audio = false;
                    self.direct_turn(input);
                }
                Event::DirectText(id, text) if id == self.id() && self.live.direct => {
                    self.transcript = text
                }
                Event::DirectDone(id, question, answer) if id == self.id() && self.live.direct => {
                    self.speech_stop = None;
                    self.transcript = question;
                    self.output = answer;
                    if !self.transcript.is_empty() {
                        crate::session::remember(
                            &mut self.live.direct_history,
                            self.transcript.clone(),
                            self.output.clone(),
                        )
                    }
                    self.finish("Прямой Live · слушаю");
                }
                Event::Error(id, e) if self.id() == id => {
                    self.metrics.errors += 1;
                    if let OperationTime::Running(started) = self.timer {
                        self.timer = OperationTime::Finished(started.elapsed());
                    }
                    if self.mode == Some(Mode::Live) && self.recording {
                        self.pause_live(&e);
                        continue;
                    }
                    let steps = std::mem::take(&mut self.screen.log);
                    self.screen.disconnect();
                    self.screen.log = steps;
                    if self.config_open {
                        self.message = e.clone();
                        self.recording = false;
                        self.level = 0.;
                    }
                    if self.mode == Some(Mode::Live) {
                        self.voice.armed_until = None;
                        self.voice.armed_phrase = false;
                        self.stop.store(true, Ordering::Release);
                        self.capture_id += 1;
                        self.recording = false;
                    }
                    self.client_end("error");
                    self.finish(&e);
                }
                Event::Models(id, models) if self.id() == id => {
                    self.finish("Список моделей загружен");
                    self.message = format!("Доступно моделей: {}", models.len());
                    if !self.listing_vision && self.draft.chat == Chat::Groq {
                        let missing = self.draft.missing_groq_models(&models);
                        self.message = if missing.is_empty() {
                            "Groq · выбранные модели есть в каталоге. Генерация не проверялась."
                                .into()
                        } else {
                            format!("Groq · в каталоге нет {}", missing.join(", "))
                        };
                    }
                    self.models = models;
                }
                Event::Devices(Ok(d)) => self.devices = d,
                Event::Devices(Err(e)) => self.message = e,
                Event::Screen(id, update) if self.id() == id => self.screen_update(ctx, update),
                _ => {}
            }
        }
        self.poll_client(ctx);
        self.poll_session(ctx);
        self.poll_screen(ctx);
        if let Some(deadline) = self.voice.armed_until {
            if Instant::now() >= deadline {
                self.voice.armed_until = None;
                self.status = if self.voice.standby {
                    "Жду обращение · локально"
                } else {
                    "Жду «Окей, Кинни»"
                }
                .into();
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
            }
        }
        if let Some(p) = &self.pending_commands {
            if Instant::now() >= p.expires || !self.command_permission() || self.screen.connected {
                self.pending_commands = None;
                self.client_end("expired");
                self.status = "Подтверждение отменено".into();
            } else {
                ctx.request_repaint_after(p.expires.saturating_duration_since(Instant::now()));
            }
        }
        let watch = self.recording
            || self.busy
            || self.overlay
            || self.screen.stream.is_some()
            || self.screen.connected
            || self.client_pending()
            || self.offered.is_some()
            || self.pending_commands.is_some();
        if watch != self.watching {
            if let Some(h) = &self.hotkeys {
                h.watch(watch);
                self.watching = watch;
            }
        }
        if let Some(at) = self.hide_at {
            if Instant::now() >= at {
                self.overlay = false;
                self.hide_at = None
            } else {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
        }
    }
}
mod client;
mod screen;
mod session;
mod speech;
impl Drop for App {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod flow_tests;

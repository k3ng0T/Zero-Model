use super::*;
use crate::realtime::{self, Provider};
use anyhow::{ensure, Result};

impl App {
    pub fn switch_task(&mut self, index: usize) {
        if index >= self.board.cards.len() {
            return;
        }
        self.cancel();
        self.allow = false;
        self.screen = Default::default();
        self.board.switch(index, &mut self.history);
        self.transcript.clear();
        self.output.clear();
        self.input.clear();
        self.status = "Задача выбрана · микрофон, экран и команды выключены".into();
    }
    pub fn run_routine(&mut self, index: usize) {
        if self.recording || self.busy || self.screen.connected || self.screen.stream.is_some() {
            return;
        }
        let Some(text) = self.board.active().routines.get(index).cloned() else {
            return;
        };
        let Some(actions) = crate::session::routine(&text) else {
            self.status = "Сценарий больше недоступен".into();
            return;
        };
        self.cancel();
        self.mode = Some(Mode::Assistant);
        self.transcript = text;
        self.begin_timing();
        self.route_commands(actions, CommandSource::Model);
    }
    pub(super) fn local_session_request(&mut self) -> bool {
        let text = self.transcript.trim();
        let text = voice::wake_prefix(text).unwrap_or(text);
        let lower = text.to_lowercase();
        // Whisper often punctuates the note prefix. Keep the original case
        // and punctuation of the note itself, including quoted commands.
        if let Some(value) = ["заметка", "запиши заметку", "note", "take a note"]
            .into_iter()
            .find_map(|prefix| {
                let rest = lower.strip_prefix(prefix)?;
                if !rest.is_empty() && !rest.starts_with([' ', ':', ',', '—', '\n']) {
                    return None;
                }
                text.get(prefix.len()..)
                    .map(|s| s.trim_start_matches([' ', ':', ',', '—', '\n']))
            })
        {
            let added = self.board.note(value);
            self.board.open = true;
            self.finish(if added {
                "Заметка в памяти задачи · для записи на диск нажмите «Сохранить задачи»"
            } else {
                "Пустая заметка или превышен лимит 4000 символов"
            });
            return true;
        }
        if self.mode == Some(Mode::Live)
            && matches!(
                lower.trim_end_matches(['.', '!']),
                "пауза диалога" | "pause live"
            )
        {
            self.pause_live("По голосовой команде");
            return true;
        }
        false
    }
    pub fn review_live(&mut self) {
        let Some((actions, until)) = self.live_preview.take() else {
            return;
        };
        if !self.allow
            || self.mode != Some(Mode::Live)
            || !self.recording
            || self.live.direct
            || self.screen.connected
            || self.screen.stream.is_some()
            || Instant::now() >= until
            || self.voice.standby
            || actions.iter().any(intent::Action::needs_window)
        {
            return;
        }
        let guide = self.guide_request.take();
        self.cancel();
        self.guide_request = guide;
        self.mode = Some(Mode::Assistant);
        self.begin_timing();
        self.route_commands(actions, CommandSource::Model);
    }
    pub fn prepare_screen_action(&mut self) {
        if self.mode != Some(Mode::Live)
            || !self.recording
            || self.live.direct
            || self.busy
            || !self.screen.connected
            || !self.screen.mode.acts()
            || self.transcript.trim().is_empty()
            || self.screen.region.is_some()
            || self.screen.stream.is_some()
            || !self.live.action_ready
        {
            return;
        }
        let request = self.transcript.clone();
        self.cancel();
        self.input = request;
        self.output.clear();
        self.status =
            "Проверьте текст. Заново разрешите передачу окна и нажмите стрелку ↑ в поле запроса."
                .into();
    }
    pub fn accept_guide(&mut self) {
        let Some((source, deadline)) = self.offered.take() else {
            return;
        };
        let Some(question) = self.guide_request.take() else {
            return;
        };
        if Instant::now() >= deadline
            || !source.is_window()
            || self.recording
            || self.busy
            || self.screen.connected
            || self.screen.stream.is_some()
            || source.validate().is_err()
            || source.caption().ok().flatten().as_deref() != Some(source.label())
        {
            self.finish("Окно изменилось или время истекло. Выберите его заново.");
            return;
        }
        if let Err(e) = self.cfg.for_screen().check_image() {
            self.finish(&e.to_string());
            return;
        }
        self.cancel();
        self.screen = vision::Screen {
            mode: vision::Mode::Guide,
            open: true,
            single: true,
            locked_title: Some(source.label().to_owned()),
            selected: Some(source),
            connected: true,
            ..Default::default()
        };
        self.mode = Some(Mode::Assistant);
        self.transcript = question;
        self.output.clear();
        self.begin_timing();
        self.see();
    }
    pub fn pause_live(&mut self, reason: &str) {
        let direct = self.live.direct;
        self.last_standby = self.voice.standby;
        self.cancel();
        self.last_direct = direct;
        self.live.paused = true;
        self.output.clear();
        self.status = format!("Live приостановлен · {reason}. Микрофон и экран выключены.");
    }
    pub fn start_direct(&mut self) {
        self.begin_capture(Mode::Live, None, false, true)
    }
    pub fn interrupt_turn(&mut self) {
        if self.recording && self.mode == Some(Mode::Live) {
            self.live.ignore_utterance = true;
            self.invalidate();
            self.output.clear();
            self.status = "Ответ прерван · слушаю следующую фразу".into();
        }
    }
    pub(super) fn poll_session(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if let Some(left) = self.live.remaining(now, self.cfg.live_minutes) {
            if left.is_zero() {
                self.pause_live("Лимит времени");
                return;
            }
            ctx.request_repaint_after(left.min(Duration::from_secs(30)));
        }
        if let Some(until) = self
            .offered
            .as_ref()
            .map(|p| p.1)
            .or_else(|| self.live_preview.as_ref().map(|p| p.1))
        {
            if now >= until {
                self.offered = None;
                self.live_preview = None;
                self.guide_request = None;
                self.status = "Время предложения истекло".into();
            } else {
                ctx.request_repaint_after(until.duration_since(now))
            }
        }
    }
    pub(super) fn charge_live(&mut self) -> bool {
        if self
            .live
            .remaining(Instant::now(), self.cfg.live_minutes)
            .is_some_and(|d| d.is_zero())
            || !self.live.charge(self.cfg.live_turns)
        {
            self.pause_live("Лимит времени или числа реплик");
            false
        } else {
            true
        }
    }
    pub(super) fn check_direct(&self, share: bool) -> Result<()> {
        ensure!(
            !self.cfg.offline && self.cfg.direct.provider != Provider::Off,
            "Прямой Live отключён"
        );
        ensure!(
            !self.cfg.wake && !self.filter_voice,
            "Для обращения по имени или фильтра голоса используйте обычный Live"
        );
        ensure!(
            !self.direct_audio || self.headphones,
            "Для голоса прямого Live подтвердите наушники"
        );
        ensure!(
            self.screen.stream.is_none() || self.screen.connected,
            "Сначала отключите локальный просмотр"
        );
        ensure!(
            !self.screen.connected
                || (share
                    && self.screen.mode == vision::Mode::Ask
                    && self.screen.selected.is_some()),
            "Для прямого Live отключите экран либо выберите «Спросить» и отдельно разрешите кадр"
        );
        self.cfg.direct.endpoint()?;
        self.cfg.direct.provider.service()?.read()?;
        Ok(())
    }
    pub(super) fn direct_turn(&mut self, input: tokio::sync::mpsc::Receiver<realtime::Chunk>) {
        if !self.charge_live() {
            return;
        }
        if self.cfg.game_audio && !self.live_budget.take(Instant::now()) {
            self.pause_live("Игровой лимит 9 реплик в минуту");
            return;
        }
        let frame = if self.live.with_frame {
            let Some(target) = self
                .screen
                .selected
                .clone()
                .filter(|_| self.screen.connected && self.screen.mode == vision::Mode::Ask)
            else {
                self.pause_live("Источник отключён");
                return;
            };
            Some((
                target,
                self.screen.region,
                if self.cfg.game_audio { 960 } else { 1440 },
            ))
        } else {
            None
        };
        self.begin_timing();
        self.busy = true;
        self.transcript.clear();
        self.output.clear();
        self.status = "Прямой Live · передаю речь".into();
        let stop = Arc::new(AtomicBool::new(false));
        if self.direct_audio {
            self.speech_stop = Some(stop.clone())
        }
        let turn = realtime::Turn {
            profile: self.cfg.direct.clone(),
            id: self.id(),
            gen: self.gen.clone(),
            bus: self.bus.clone(),
            history: self.board.with_context(&self.live.direct_history),
            english: self.cfg.english,
            frame,
            play: self.direct_audio && self.headphones,
            volume: self.cfg.tts_volume,
            stop,
        };
        self.handle = Some(self.runtime.spawn(turn.run(input)));
    }
}

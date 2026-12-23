use super::*;

impl App {
    pub fn test_vision(&mut self, profile: Settings) {
        self.cancel();
        self.begin_timing();
        self.busy = true;
        self.message = "Проверяю распознавание тестовой картинки…".into();
        let api = self.api.clone();
        let id = self.id();
        let bus = self.bus.clone();
        self.handle = Some(self.runtime.spawn(async move {
            let event = match vision::probe(&api, &profile).await {
                Ok(()) => Event::Result(id, "Модель правильно распознала цветные полосы.".into()),
                Err(e) => Event::Error(id, e.to_string()),
            };
            bus.send(event);
        }));
    }
    pub fn list_sources(&mut self) {
        self.cancel();
        self.begin_timing();
        self.screen.selected = None;
        self.screen.region = None;
        self.screen.sources.clear();
        self.busy = true;
        self.status = "Список окон и мониторов".into();
        let bus = self.bus.clone();
        let id = self.id();
        thread::spawn(move || {
            bus.send(match capture::sources() {
                Ok(list) => Event::Screen(id, vision::Update::Sources(list)),
                Err(e) => Event::Error(id, e.to_string()),
            })
        });
    }
    pub fn preview_source(&mut self) {
        let Some(source) = self.screen.selected.clone() else {
            return;
        };
        self.cancel();
        self.begin_timing();
        self.busy = true;
        self.status = "Предпросмотр на этом ПК".into();
        let region = self.screen.region;
        let bus = self.bus.clone();
        let id = self.id();
        self.handle = Some(self.runtime.spawn(async move {
            bus.send(match vision::snapshot(source, region, None, None).await {
                Ok(image) => Event::Screen(id, vision::Update::Picture(image)),
                Err(e) => Event::Error(id, e.to_string()),
            });
        }));
    }
    pub fn connect_screen(&mut self, send: bool) {
        let Some(source) = self.screen.selected.clone() else {
            return;
        };
        let mode = self.screen.mode;
        if self.cfg.economy && !send {
            self.finish("В режиме экономии доступны снимки по запросу");
            return;
        }
        let stream = !self.cfg.economy && (!send || (!self.screen.single && !mode.acts()));
        let follow = send
            && stream
            && source.is_window()
            && matches!(mode, vision::Mode::Ask | vision::Mode::Guide)
            && self.screen.continuous;
        self.cancel();
        if send {
            if let Err(e) = self.cfg.for_screen().check_image() {
                self.finish(&e.to_string());
                return;
            }
            if mode.acts() && (!source.is_window() || self.screen.region.is_some()) {
                self.finish("Для поручения выберите целое окно");
                return;
            }
        }
        if !send {
            self.screen.hide_preview = false
        }
        if stream {
            match capture::Stream::start(
                source,
                self.screen.region,
                !self.screen.fast,
                self.bus.ctx.clone(),
            ) {
                Ok(s) => self.screen.stream = Some(s),
                Err(e) => {
                    self.finish(&e.to_string());
                    return;
                }
            }
        }
        self.screen.connected = send;
        self.screen.continuous = follow;
        self.status = if send {
            "Экран подключён. Задайте вопрос."
        } else {
            "Поток только на ПК · Esc для остановки"
        }
        .into();
    }
    fn display_frame(&mut self, ctx: &egui::Context, p: Arc<capture::Frame>) {
        if let (Some(caption), Some(capture::Source::Window { title, .. })) =
            (&p.caption, &mut self.screen.selected)
        {
            title.clone_from(caption);
        }
        if self.screen.hide_preview && self.screen.stream.is_some() {
            self.screen.picture = None;
        } else if self.screen.picture.is_none()
            || !self
                .screen
                .displayed
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(&old.preview, &p.preview))
        {
            let pixels = egui::ImageData::Color(p.preview.clone());
            if let Some(tex) = &mut self.screen.picture {
                tex.set(pixels, egui::TextureOptions::LINEAR);
            } else {
                self.screen.picture =
                    Some(ctx.load_texture("screen", pixels, egui::TextureOptions::LINEAR))
            }
        }
        self.screen.displayed = Some(p);
    }
    pub(super) fn poll_screen(&mut self, ctx: &egui::Context) {
        if let Some(s) = &self.screen.stream {
            let mute = self.screen.hide_preview
                && self.screen.follow.is_none()
                && self.screen.guide.is_none();
            match s.poll(mute) {
                Err(err) => {
                    self.cancel();
                    self.status = format!("Поток остановлен · {err}");
                    return;
                }
                Ok(Some(frame)) => {
                    if self
                        .screen
                        .displayed
                        .as_ref()
                        .is_none_or(|old| old.time < frame.time)
                    {
                        self.screen.point = None;
                        if self.screen.guide.as_mut().is_some_and(|g| !g.changed()) {
                            self.screen.guide = None;
                        }
                        if let Some(f) = &mut self.screen.follow {
                            f.changed(&frame)
                        }
                        self.display_frame(ctx, frame)
                    }
                }
                Ok(None) => {}
            }
        }
        if self.screen.stream.is_some() {
            if self.screen.hide_preview {
                self.screen.picture = None
            } else if self.screen.picture.is_none() {
                if let Some(p) = self.screen.displayed.clone() {
                    self.display_frame(ctx, p)
                }
            }
        }
        if let (Some(guide), Some(source), Some(frame)) = (
            &mut self.screen.guide,
            &self.screen.selected,
            &self.screen.displayed,
        ) {
            self.screen.point = guide.tick(source, frame.region, ctx)
        }
        let now = Instant::now();
        if let Some(f) = &mut self.screen.follow {
            if now >= f.deadline || f.remaining == 0 {
                self.screen.follow = None;
                return;
            }
            ctx.request_repaint_after(f.deadline.saturating_duration_since(now));
            if !self.busy && f.waiting() {
                if f.due(now) {
                    let follow = self.screen.follow.take();
                    self.invalidate();
                    self.screen.follow = follow;
                    self.output.clear();
                    self.begin_timing();
                    self.request_picture();
                } else {
                    ctx.request_repaint_after(f.ready.saturating_duration_since(now))
                }
            }
        }
    }
    pub(super) fn see(&mut self) {
        if self.screen.continuous
            && self.screen.stream.is_some()
            && matches!(self.screen.mode, vision::Mode::Guide | vision::Mode::Ask)
            && self
                .screen
                .selected
                .as_ref()
                .is_some_and(capture::Source::is_window)
        {
            let mut follow = vision::Follow::new(Instant::now());
            if self.cfg.game_audio {
                follow.remaining = 2;
            }
            self.screen.follow = Some(follow)
        }
        self.request_picture()
    }
    fn request_picture(&mut self) {
        let Some(source) = self.screen.selected.clone() else {
            self.finish("Выберите окно");
            return;
        };
        let mode = self.screen.mode.effective(self.mode == Some(Mode::Live));
        self.busy = true;
        let id = self.dispatch_id();
        let bus = self.bus.clone();
        let region = self.screen.region;
        let mut limit = self.screen.capture_limit();
        if self.cfg.economy && !self.screen.task_details {
            limit = limit.min(960);
        }
        let cached = self
            .screen
            .stream
            .as_ref()
            .and_then(capture::Stream::latest);
        self.screen.submitted = None;
        let locked_title = self.screen.locked_title.clone();
        let request = vision::Request {
            api: self.api.clone(),
            settings: self.cfg.for_screen(),
            mode,
            source,
            question: self.transcript.clone(),
            previous: Some(
                self.board
                    .with_context(self.screen.previous.as_ref().unwrap_or(&Vec::new())),
            ),
            job: vision::Job {
                mode,
                id,
                generation: self.gen.clone(),
                bus: bus.clone(),
            },
        };
        self.handle = Some(self.runtime.spawn(async move {
            if let Err(e) = request.run(region, cached, limit, locked_title).await {
                bus.send(Event::Error(id, e.to_string()));
            }
        }));
    }
    pub(super) fn screen_update(&mut self, ctx: &egui::Context, update: vision::Update) {
        use vision::Update;
        match update {
            Update::Sources(list) => {
                self.screen.sources = list;
                self.finish("Выберите окно или монитор");
            }
            Update::Picture(p) => {
                self.screen.point = None;
                self.screen.guide = None;
                self.screen.timing = None;
                self.screen.submitted = Some(p.time);
                if let Some(f) = &mut self.screen.follow {
                    f.sent(&p, Instant::now());
                    if let Some(current) =
                        self.screen.displayed.as_ref().filter(|d| d.time > p.time)
                    {
                        f.changed(current)
                    }
                }
                if self.screen.stream.is_none()
                    || self
                        .screen
                        .displayed
                        .as_ref()
                        .is_none_or(|old| old.time <= p.time)
                {
                    self.display_frame(ctx, p)
                }
                if !self.screen.connected {
                    self.finish("Кадр только на этом ПК");
                }
            }
            Update::Point(x, y) => {
                if self.screen.point_is_current() {
                    self.screen.point = Some((x, y));
                    if self.screen.mode == vision::Mode::Guide && self.screen.stream.is_some() {
                        if let Some(source) = self.screen.selected.clone() {
                            self.screen.guide =
                                Some(crate::guide::Guide::new(source, None, Some((x, y)), ctx));
                        }
                    }
                }
            }
            Update::Locate(name) => {
                if self.screen.connected
                    && (self.screen.mode == vision::Mode::Guide
                        || (self.mode == Some(Mode::Live) && self.screen.mode.acts()))
                {
                    if let Some(source) = self.screen.selected.clone() {
                        self.screen.guide =
                            Some(crate::guide::Guide::new(source, Some(name), None, ctx));
                    }
                }
            }
            Update::Timing(summary) => self.screen.timing = Some(summary),
            Update::Measured(age, prepare, model, bytes) => {
                self.metrics.image(age, prepare, model, bytes)
            }
            Update::Confirm(approval) => {
                if !self.screen.connected
                    || !self.screen.mode.acts()
                    || !self.screen.point_is_current()
                    || self.screen.point.is_none()
                    || self.mode == Some(Mode::Live)
                    || self.screen.stream.is_some()
                    || self.screen.region.is_some()
                {
                    return;
                }
                self.screen.pending = Some(approval);
                self.screen.scroll_to_approval = true;
                self.status = "Подтвердите один шаг в Zero Model".into();
                if self.screen.mode == vision::Mode::Drive {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                }
            }
            Update::Status(status) => self.status = status,
            Update::Step(report) => {
                self.board.active_mut().last = Some((Instant::now(), report.clone()));
                self.screen.log.push(report)
            }
            Update::Complete => self.screen.follow = None,
            Update::Finished(answer) => {
                self.client_end("reported");
                self.answer(answer)
            }
        }
    }
}

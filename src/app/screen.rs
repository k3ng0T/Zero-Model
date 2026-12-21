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
        let bus = self.bus.clone();
        let id = self.id();
        self.handle = Some(self.runtime.spawn(async move {
            bus.send(match vision::snapshot(source).await {
                Ok(image) => Event::Screen(id, vision::Update::Picture(image)),
                Err(e) => Event::Error(id, e.to_string()),
            });
        }));
    }
    pub(super) fn see(&mut self) {
        let Some(source) = self.screen.selected.clone() else {
            self.finish("Выберите окно");
            return;
        };
        let mode = if self.mode == Some(Mode::Live) && self.screen.mode == vision::Mode::Task {
            vision::Mode::Guide
        } else {
            self.screen.mode
        };
        self.busy = true;
        let id = self.id();
        let bus = self.bus.clone();
        let request = vision::Request {
            api: self.api.clone(),
            settings: self.cfg.for_screen(),
            mode,
            source,
            question: self.transcript.clone(),
            previous: self.screen.previous.clone(),
            job: vision::Job {
                id,
                generation: self.gen.clone(),
                bus: bus.clone(),
            },
        };
        self.handle = Some(self.runtime.spawn(async move {
            if let Err(e) = request.run().await {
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
                self.screen.timing = None;
                if let (Some(caption), Some(capture::Source::Window { title, .. })) =
                    (&p.caption, &mut self.screen.selected)
                {
                    title.clone_from(caption);
                }
                self.screen.picture = Some(ctx.load_texture(
                    "screen",
                    egui::ImageData::Color(p.preview.clone()),
                    egui::TextureOptions::LINEAR,
                ));
                if !self.screen.connected {
                    self.finish("Кадр только на этом ПК");
                }
            }
            Update::Point(x, y) => self.screen.point = Some((x, y)),
            Update::Timing(summary) => self.screen.timing = Some(summary),
            Update::Confirm(approval) => {
                self.screen.pending = Some(approval);
                self.screen.scroll_to_approval = true;
                self.status = "Подтвердите один шаг в Zero Model".into();
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            Update::Status(status) => self.status = status,
            Update::Step(report) => self.screen.log.push(report),
            Update::Finished(answer) => self.answer(answer),
        }
    }
}

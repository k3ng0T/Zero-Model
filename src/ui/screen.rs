use super::*;
use crate::vision::Mode as ScreenMode;

impl App {
    pub(super) fn vision_settings(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            title(ui, "ЗРЕНИЕ");
            hint(ui,"Для экрана нужна модель с поддержкой изображений. Можно выбрать её отдельно от обычного чата.");
            let old = self.draft.vision_provider;
            ui.horizontal_wrapped(|ui| {
                for (provider, label) in
                    [(Chat::Off, "Как в чате")].into_iter().chain(Chat::OPTIONS)
                {
                    if !self.draft.offline || !provider.cloud() {
                        ui.selectable_value(&mut self.draft.vision_provider, provider, label);
                    }
                }
            });
            if old != self.draft.vision_provider {
                self.cancel();
                self.draft.vision_model.clear();
                self.models.clear();
                self.message.clear();
            }
            if self.draft.vision_provider != Chat::Off {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.draft.vision_model)
                            .hint_text("ID модели Vision"),
                    );
                    if matches!(self.draft.vision_provider, Chat::Ollama | Chat::Local) {
                        let port = if self.draft.vision_provider == Chat::Ollama {
                            &mut self.draft.ollama_port
                        } else {
                            &mut self.draft.local_port
                        };
                        ui.label("Порт");
                        ui.add(DragValue::new(port).range(1..=65535))
                            .on_hover_text("Общий порт для этого сервиса в чате и зрении.");
                    }
                    if ui
                        .add_enabled(!self.busy, Button::new("Список моделей"))
                        .clicked()
                    {
                        self.fetch_models(true);
                    }
                });
                if self.listing_vision && !self.models.is_empty() {
                    ComboBox::from_id_salt("vision_model")
                        .width(380.)
                        .selected_text("Все модели сервиса")
                        .show_ui(ui, |ui| {
                            ui.text_edit_singleline(&mut self.filter);
                            let filter = self.filter.to_lowercase();
                            for name in self
                                .models
                                .iter()
                                .filter(|s| s.to_lowercase().contains(&filter))
                            {
                                ui.selectable_value(
                                    &mut self.draft.vision_model,
                                    name.clone(),
                                    name,
                                );
                            }
                        });
                }
            }
            let profile = self.draft.for_screen();
            if let Err(e) = profile.check_image() {
                if profile.chat != Chat::Off {
                    ui.colored_label(WARN, e.to_string());
                }
            } else {
                hint(ui,format!("Тест отправит цветные полосы в {:?} / {}. Запрос может быть платным. Снимков экрана не будет.",profile.chat,profile.chat_model()));
                if ui
                    .add_enabled(!self.busy, Button::new("Проверить зрение"))
                    .clicked()
                {
                    self.test_vision(profile);
                }
            }
            if !self.message.is_empty() {
                ui.colored_label(WARN, &self.message);
            }
        });
    }
    pub(super) fn screen_panel(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            let connected = self.screen.connected;
            let label = self
                .screen
                .selected
                .as_ref()
                .map(|s| s.label().to_string())
                .unwrap_or_else(|| "Выберите окно или монитор".into());
            let vision = self.cfg.for_screen();
            let destination = format!("{:?} / {}", vision.chat, vision.chat_model());
            if connected || self.screen.stream.is_some() {
                ui.horizontal_wrapped(|ui| {
                    title(
                        ui,
                        if connected {
                            "ЭКРАН ПОДКЛЮЧЁН"
                        } else {
                            "ТОЛЬКО НА ЭТОМ ПК"
                        },
                    );
                    if ui.button("Отключить · Esc").clicked() {
                        self.cancel();
                    }
                });
                if let Some(stream) = &self.screen.stream {
                    hint(ui, stream.summary());
                    if connected && ui.checkbox(&mut self.screen.hide_preview,"Не рисовать видеопревью").on_hover_text("Не загружать текстуру в интерфейс. В ожидании вопроса поток не запрашивает перерисовку окна.").changed(){ui.ctx().request_repaint();}
                }
                if connected {
                    hint(ui, format!("{label}  ·  {destination}"));
                    hint(ui,match self.screen.mode{
                        ScreenMode::Ask=>"Спросите «Что происходит в игре?»",
                        ScreenMode::Guide=>"Следуйте за меткой. Управление остаётся у вас.",
                        ScreenMode::DryRun=>"Только план. Кинни опишет шаги, вы решаете, что делать.",
                        ScreenMode::Background=>"Фон · до 8 шагов через Windows без системного ввода. Подтвердите каждый шаг здесь. В Live только подсказки.",
                        ScreenMode::Drive=>"Drive · после подтверждения Кинни переключится в выбранное окно для клика или ввода. Двигайте мышью или нажмите Esc для остановки. В Live только подсказки.",
                    });
                    if self.screen.continuous {
                        let note = match &self.screen.follow {
                            Some(f) => format!(
                                "Автоанализ · осталось до {} обновлений по текущей просьбе",
                                f.remaining
                            ),
                            None => "Автоанализ включён · ждёт нового вопроса".into(),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(WARN, note);
                            if ui.button("Только по запросу").clicked() {
                                self.screen.continuous = false;
                                self.screen.follow = None;
                            }
                        });
                    } else if self.screen.stream.is_some() {
                        hint(
                            ui,
                            "Кадр передаётся только с каждым запросом или репликой Live.",
                        );
                    }
                } else {
                    hint(
                        ui,
                        format!(
                            "{label} · передача выключена. Для смены режима остановите просмотр."
                        ),
                    );
                }
                if let Some(note) = self.screen.guide.as_ref().and_then(|g| g.note) {
                    hint(ui, note)
                }
            } else {
                title(ui, "ОКНО ИЛИ МОНИТОР");
                ui.add_enabled_ui(!self.busy&&!self.recording,|ui|{
                    ui.horizontal_wrapped(|ui|{
                        let old=self.screen.selected.clone();
                        ComboBox::from_id_salt("scope").width((ui.available_width()-130.).max(180.)).truncate()
                        .selected_text(label).show_ui(ui,|ui|{
                            for (index,item) in self.screen.sources.iter().enumerate(){
                                ui.push_id(index,|ui|{ui.selectable_value(&mut self.screen.selected,Some(item.clone()),item.label());});
                            }
                        });
                        if old != self.screen.selected {
                            self.cancel();
                            self.screen.region=None;
                            self.screen.mode=ScreenMode::Ask;
                            self.status="Источник выбран. Доступен предпросмотр на этом ПК.".into();
                        }
                        if ui.button("Обновить").clicked(){self.list_sources();}
                    });
                    let Some(window)=self.screen.selected.as_ref().map(|s|s.is_window()) else{hint(ui,"Выберите источник. До этого Zero Model не получает кадры.");return};
                    if !window{ui.colored_label(WARN,"На мониторе видны все окна, уведомления и сам Zero Model.");}
                    if let Some(area)=self.screen.region{
                        let [x,y,r,b]=area.edges;
                        ui.horizontal_wrapped(|ui|{
                            ui.colored_label(MINT,format!("Область {} × {} от ({x}, {y})",r-x,b-y));
                            if ui.button("Весь источник").clicked(){
                                self.cancel();
                                self.screen.region=None;
                            }
                        });
                    }
                    ui.horizontal_wrapped(|ui|{
                        ui.selectable_value(&mut self.screen.mode,ScreenMode::Ask,"Спросить").on_hover_text("Объяснить, что происходит на экране.");
                        ui.selectable_value(&mut self.screen.mode,ScreenMode::Guide,"Подсказки").on_hover_text("Находит названный элемент в выбранном окне. Подсвечивает без кликов.");
                        ui.selectable_value(&mut self.screen.mode,ScreenMode::DryRun,"Только план").on_hover_text("До восьми шагов текстом. Управление Windows выключено.");
                        if window && self.screen.region.is_none(){
                            ui.selectable_value(&mut self.screen.mode,ScreenMode::Background,"Фон · Background").on_hover_text("Каждый шаг через UI Automation требует разрешения. Классические кнопки и флажки Windows могут забирать фокус. Для них выберите Drive или нажмите сами.");
                            ui.selectable_value(&mut self.screen.mode,ScreenMode::Drive,"Управление · Drive").on_hover_text("Клик или ввод в проверенный элемент. После разрешения шага не трогайте мышь и клавиши. Esc отменяет поручение.");
                        }
                    });
                    let task=self.screen.mode.acts();
                    if self.screen.mode==ScreenMode::Drive{
                        ui.colored_label(WARN,"Drive переключает активное окно и использует мышь или клавиатуру. Каждый шаг требует отдельного разрешения. Для игры выбирайте «Фон».");
                    }
                    if task {
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut self.screen.task_details, false, "Игра · 960 px")
                                .on_hover_text("Уменьшенный снимок только на шаг поручения. Положение элементов проверяется в исходном окне.");
                            ui.selectable_value(&mut self.screen.task_details, true, "Детали · 1600 px")
                                .on_hover_text("Для мелких подписей. Больше пикселей для обработки и передачи.");
                        });
                    } else {
                        if self.cfg.economy {
                            self.screen.single=true;
                            hint(ui,"Экономия · только снимки по запросу, без потока");
                        } else {ui.checkbox(&mut self.screen.single,"Снимок только по запросу").on_hover_text("Останавливает фоновую съёмку. Каждая просьба открывает захват для одного кадра.");}
                    }
                    let stream=!task && !self.screen.single;
                    if stream{
                        ui.horizontal_wrapped(|ui|{
                            ui.selectable_value(&mut self.screen.fast,false,"Игра · 2 кадра/с").on_hover_text("До 960 пикселей по длинной стороне. Для маленького текста выделите область на снимке.");
                            ui.selectable_value(&mut self.screen.fast,true,"Детали · 5 кадров/с").on_hover_text("До 1440 пикселей, выше нагрузка CPU и GPU.");
                        });
                    }
                    if vision.chat==Chat::Off{hint(ui,"Для вопросов выберите модель в «Настройки → Зрение».");}
                    else {
                        ui.colored_label(WARN,format!("Получатель кадров и вопросов — {destination}"));
                        hint(ui,"Передаётся изображение с вопросом или фразой Live, в поручениях — после действий и при изменении цели. Спрячьте личные данные. Диктовка отключает экран.");
                    }
                    if stream && window && matches!(self.screen.mode,ScreenMode::Ask|ScreenMode::Guide) && vision.chat!=Chat::Off{
                        ui.checkbox(&mut self.screen.continuous,"Разрешить автоанализ изменений после вопроса");
                        if self.screen.continuous{
                            ui.colored_label(WARN,if self.cfg.game_audio {"Игра · до двух дополнительных отправок за 2 минуты. Возможны расходы API."}else{"До 6 дополнительных отправок за 2 минуты на вопрос, не чаще раза в 8 секунд. Возможны расходы API. Esc отключает экран."});
                        }
                    }else{self.screen.continuous=false}
                    ui.horizontal_wrapped(|ui|{
                        if ui.button("Предпросмотр на ПК").clicked(){self.preview_source()}
                        if stream && !self.busy && ui.button("Поток без передачи").clicked(){self.connect_screen(false);return}
                        if vision.chat!=Chat::Off && !self.busy && !self.screen.cropping && main_button(ui,if stream{"Подключить поток до Esc"}else{"Разрешить передачу до Esc"}).clicked(){
                            self.connect_screen(true)
                        }
                    });
                    if self.screen.picture.is_some(){
                        ui.toggle_value(&mut self.screen.cropping,"Выделить область").on_hover_text("Обведите нужную часть на снимке. При изменении размера источника захват остановится.");
                        if self.screen.cropping{hint(ui,"Протяните мышью по снимку. За пределами прямоугольника пиксели передаваться не будут.");}
                    }
                });
            }
            if let Some(picture) = &self.screen.picture {
                let size = picture.size_vec2();
                let height = if self.screen.expanded { 560. } else { 188. };
                let scale = (ui.available_width() / size.x).min(height / size.y).min(1.);
                let response = ui.add(Image::new((picture.id(), size * scale)).sense(
                    if self.screen.cropping {
                        Sense::drag()
                    } else {
                        Sense::click()
                    },
                ));
                if let Some((x, y)) = self.screen.point {
                    let pos = response.rect.min
                        + vec2(
                            response.rect.width() * x as f32 / 1000.,
                            response.rect.height() * y as f32 / 1000.,
                        );
                    ui.painter()
                        .circle_stroke(pos, 10., Stroke::new(6.0_f32, BASE));
                    ui.painter()
                        .circle_stroke(pos, 10., Stroke::new(3.0_f32, MINT));
                    ui.painter().circle_filled(pos, 2., MINT);
                }
                if self.screen.cropping {
                    let rect = response.rect;
                    if response.drag_started() {
                        self.screen.drag = ui.input(|i| i.pointer.press_origin());
                    }
                    if let Some(origin) = self.screen.drag {
                        if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                            let end = rect.clamp(pos);
                            let start = rect.clamp(origin);
                            let area = Rect::from_two_pos(start, end);
                            ui.painter().rect_filled(
                                area,
                                2.,
                                Color32::from_rgba_unmultiplied(112, 232, 202, 60),
                            );
                            ui.painter().rect_stroke(
                                area,
                                2.,
                                Stroke::new(2.0_f32, MINT),
                                StrokeKind::Inside,
                            );
                            if response.drag_stopped() {
                                self.screen.drag = None;
                                let coord = |p: Pos2| {
                                    [
                                        (p.x - rect.min.x) / rect.width(),
                                        (p.y - rect.min.y) / rect.height(),
                                    ]
                                };
                                if let Some(frame) = &self.screen.displayed {
                                    match frame.region.cut(coord(start), coord(end)) {
                                        Ok(area) => {
                                            self.screen.region = Some(area);
                                            if self.screen.mode.acts() {
                                                self.screen.mode = ScreenMode::Guide
                                            }
                                            self.preview_source()
                                        }
                                        Err(e) => self.status = e.to_string(),
                                    }
                                }
                            }
                        }
                    }
                } else {
                    if response.clicked() {
                        self.screen.expanded = !self.screen.expanded
                    }
                    response.on_hover_text("Нажмите, чтобы изменить размер кадра");
                }
            }
            if let Some(timing) = &self.screen.timing {
                hint(ui, timing);
            }
            for entry in &self.screen.log {
                hint(ui, entry);
            }
            if let Some(approval) = &self.screen.pending {
                let label = ui.colored_label(WARN, &approval.description);
                if let Some(time) = self.screen.submitted {
                    let remaining = crate::vision::APPROVAL_LIFETIME.saturating_sub(time.elapsed());
                    if remaining.is_zero() {
                        hint(ui, "Срок подтверждения истёк");
                        return;
                    }
                    hint(
                        ui,
                        format!(
                            "На подтверждение осталось {} с",
                            remaining.as_millis().div_ceil(1000)
                        ),
                    );
                    ui.ctx()
                        .request_repaint_after(remaining.min(std::time::Duration::from_secs(1)));
                }
                if std::mem::take(&mut self.screen.scroll_to_approval) {
                    label.scroll_to_me(Some(Align::Center));
                }
                ui.horizontal_wrapped(|ui| {
                    if main_button(ui, "Разрешить один раз").clicked() {
                        if let Some(prompt) = self.screen.pending.take() {
                            match crate::controls::Grant::new(self.screen.mode) {
                                Ok(grant) => {
                                    self.status = if prompt.accept.send(grant).is_ok() {
                                        "Проверяю цель"
                                    } else {
                                        "Подтверждение истекло"
                                    }
                                    .into()
                                }
                                Err(e) => {
                                    self.cancel();
                                    self.status = e.to_string()
                                }
                            }
                        }
                    }
                    if ui.button("Отмена").clicked() {
                        self.cancel();
                    }
                });
            }
        });
    }
}

use super::*;
use crate::vision::Mode as ScreenMode;

impl App {
    pub(super) fn vision_settings(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            title(ui, "ЗРЕНИЕ");
            hint(ui,"Для экрана нужна модель с поддержкой изображений. Можно выбрать её отдельно от обычного чата.");
            let old = self.draft.vision_provider;
            ui.horizontal_wrapped(|ui| {
                for (provider, label) in [
                    (Chat::Off, "Как в чате"),
                    (Chat::Groq, "Groq"),
                    (Chat::OpenRouter, "OpenRouter"),
                    (Chat::Ollama, "Ollama"),
                    (Chat::Local, "Local"),
                ] {
                    if !self.draft.offline || !matches!(provider, Chat::Groq | Chat::OpenRouter) {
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
            if profile.check_chat().is_ok() {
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
            if connected {
                ui.horizontal_wrapped(|ui| {
                    title(ui, "ЭКРАН ПОДКЛЮЧЁН");
                    if ui.button("Отключить · Esc").clicked() {
                        self.cancel();
                    }
                });
                hint(ui, format!("{label}  ·  {destination}"));
                hint(ui,match self.screen.mode{
                    ScreenMode::Ask=>"Свежий кадр с каждым вопросом. Спросите «Что на экране?»",
                    ScreenMode::Guide=>"Подсказки на кадре. После своего действия спросите «Что дальше?»",
                    ScreenMode::Task=>"До восьми шагов. Каждый требует отдельного подтверждения. В голосовом Live доступны только подсказки.",
                });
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
                            self.screen.mode = ScreenMode::Ask;
                            self.status = "Источник выбран. Доступен предпросмотр на этом ПК.".into();
                        }
                        if ui.button("Обновить").clicked(){self.list_sources();}
                    });
                    if self.screen.selected.is_none(){hint(ui,"Пока окно не выбрано, Zero Model не получает кадры.");return}
                    ui.horizontal_wrapped(|ui|{
                        ui.selectable_value(&mut self.screen.mode,ScreenMode::Ask,"Спросить").on_hover_text("Описать содержимое, разобрать ошибку или объяснить график.");
                        ui.selectable_value(&mut self.screen.mode,ScreenMode::Guide,"Подсказки").on_hover_text("Отметить на изображении нужное место. Управление остаётся за вами.");
                        if self.screen.selected.as_ref().is_some_and(|s|s.is_window()){
                            ui.selectable_value(&mut self.screen.mode,ScreenMode::Task,"Поручение").on_hover_text("Подтвердить каждое действие в выбранном окне и проверить результат по новому кадру.");
                        }
                    });
                    if self.screen.selected.as_ref().is_some_and(|s| !s.is_window()){ui.colored_label(WARN,"Монитор включает все видимые окна и уведомления, в том числе Zero Model.");}
                    if vision.chat==Chat::Off{hint(ui,"В настройках выберите модель с поддержкой изображений в разделе «Зрение».");}
                    else{
                        ui.colored_label(WARN,format!("Получатель кадров и вопросов — {destination}"));
                        hint(ui,"При подключении каждый запрос и фраза Live отправляют свежий кадр. В поручениях — ещё кадр после каждого действия. Спрячьте личные данные. Диктовка отключает экран.");
                    }
                    ui.horizontal_wrapped(|ui|{
                        if ui.button("Предпросмотр на ПК").clicked(){self.preview_source();}
                        if vision.chat!=Chat::Off && !self.busy && main_button(ui,"Разрешить передачу до Esc").clicked(){
                            self.cancel();self.screen.connected=true;self.status="Экран подключён. Задайте вопрос.".into();
                        }
                    });
                });
            }
            if let Some(picture) = &self.screen.picture {
                let size = picture.size_vec2();
                let height = if self.screen.expanded { 560. } else { 188. };
                let scale = (ui.available_width() / size.x).min(height / size.y).min(1.);
                let response =
                    ui.add(Image::new((picture.id(), size * scale)).sense(Sense::click()));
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
                if response.clicked() {
                    self.screen.expanded = !self.screen.expanded;
                }
                response.on_hover_text("Нажмите, чтобы изменить размер кадра");
            }
            if let Some(timing) = &self.screen.timing {
                hint(ui, timing);
            }
            for entry in &self.screen.log {
                hint(ui, entry);
            }
            if let Some(approval) = &self.screen.pending {
                let label = ui.colored_label(WARN, &approval.description);
                if std::mem::take(&mut self.screen.scroll_to_approval) {
                    label.scroll_to_me(Some(Align::Center));
                }
                ui.horizontal_wrapped(|ui| {
                    if main_button(ui, "Разрешить один раз").clicked() {
                        if let Some(prompt) = self.screen.pending.take() {
                            let _ = prompt.accept.send(());
                            self.status = "Проверяю цель".into();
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

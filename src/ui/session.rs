use super::*;
use crate::{
    realtime::Provider,
    session::{self, Card},
};

impl App {
    pub(super) fn session_panel(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let label = if self.board.open { "Скрыть задачи" } else { "Задачи и заметки" };
                if ui.add(Button::new(label).selected(self.board.open).corner_radius(10)).clicked() {
                    self.board.open = !self.board.open;
                }
                let name = &self.board.active().name;
                ui.allocate_ui(vec2(ui.available_width() - 150., 32.), |ui| {
                    ui.add(Label::new(RichText::new(name).color(ACCENT)).truncate()).on_hover_text(name);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let dnd = ui.checkbox(&mut self.dnd, "Не беспокоить")
                        .on_hover_text("Приостанавливает Live и обращение по имени. Горячие клавиши остаются доступны.");
                    if dnd.changed() && self.dnd && self.mode == Some(Mode::Live) {
                        self.pause_live("Не беспокоить")
                    }
                });
            });
            if self.mode == Some(Mode::Live) && self.recording {
                ui.horizontal_wrapped(|ui|{
                    let mins=self.live.remaining(std::time::Instant::now(),self.cfg.live_minutes).unwrap_or_default().as_secs().div_ceil(60);
                    hint(ui,format!("До {} мин · реплик {}/{}",mins,self.live.turns,self.cfg.live_turns));
                    if ui.button("Прервать ответ").clicked(){self.interrupt_turn()}
                    if ui.button("Пауза Live").on_hover_text("Закрыть микрофон и экран. Старые запросы и разрешения не восстанавливаются.").clicked(){self.pause_live("Пауза")}
                });
            }
            if self.live.paused
                && !self.dnd
                && ui
                    .button(if self.last_direct {
                        "Новый прямой Live · без экрана"
                    } else if self.last_standby {
                        "Возобновить «По имени»"
                    } else {
                        "Возобновить Live · без экрана"
                    })
                    .clicked()
            {
                if self.last_direct {
                    self.start_direct()
                } else if self.last_standby {
                    self.start_standby()
                } else {
                    self.start(Mode::Live, None)
                }
            }
            let provider = self.cfg.direct.provider;
            if provider != Provider::Off
                && !self.cfg.offline
                && (!self.recording || self.live.direct)
            {
                ui.separator();
                ui.colored_label(
                    WARN,
                    format!(
                        "Прямой Live · {provider:?} / {} · возможна плата",
                        self.cfg.direct.model()
                    ),
                );
                if self.live.direct {
                    hint(
                        ui,
                        if self.live.with_frame {
                            "Речь и один снимок в конце фразы"
                        } else {
                            "Только голос и контекст прямого Live"
                        },
                    );
                } else {
                    hint(ui,"Речь уходит в выбранный сервис до конца фразы. Инструменты отключены. Каждый новый Live начинает отдельный диалог.");
                    if self.screen.connected {
                        ui.checkbox(&mut self.direct_frame,format!("Передавать {provider:?} снимок с каждой фразой")).on_hover_text("Только режим «Спросить». Получатель прямого Live может отличаться от обычного сервиса зрения.");
                    }
                    ui.checkbox(&mut self.direct_audio,"Слушать потоковый ответ в наушниках").on_hover_text("Использует голос сервиса. В Gemini аудио генерируется даже при выключенном воспроизведении.");
                    if ui
                        .add_enabled(!self.dnd && !self.busy, Button::new("Начать прямой Live"))
                        .clicked()
                    {
                        self.start_direct()
                    }
                }
            }
            if self.live_preview.is_some() {
                hint(ui, "План из Live не выполняется автоматически. После выхода понадобятся отдельная проверка и подтверждение.");
                if ui
                    .add_enabled(self.allow, Button::new("Выйти из Live и проверить план"))
                    .on_disabled_hover_text(
                        "Сначала разрешите локальные команды и повторите запрос.",
                    )
                    .clicked()
                {
                    self.review_live()
                }
            }
            if self.live.action_ready
                && !self.busy
                && self.recording
                && ui
                    .button("Закончить Live и перенести в черновик поручения")
                    .clicked()
            {
                self.prepare_screen_action();
            }
            if let Some((source, _)) = &self.offered {
                ui.separator();
                let cfg = self.cfg.for_screen();
                ui.label(format!(
                    "{} · {}",
                    source.label(),
                    self.guide_request.as_deref().unwrap_or_default()
                ));
                ui.colored_label(WARN,format!("Снимок окна и вопрос получит {:?} / {}. До Esc разрешены только подсказки. На выбор 30 с.",cfg.chat,cfg.chat_model()));
                ui.horizontal_wrapped(|ui| {
                    if main_button(ui, "Разрешить просмотр и показать").clicked()
                    {
                        self.accept_guide()
                    }
                    if ui.button("Отказаться").clicked() {
                        self.cancel()
                    }
                });
            }
            if self.board.open {
                self.tasks(ui)
            }
        });
    }

    fn tasks(&mut self, ui: &mut Ui) {
        ui.separator();
        let mut index = self.board.index;
        ui.horizontal_wrapped(|ui| {
            ComboBox::from_id_salt("task_pick")
                .selected_text(format!("{}. {}", index + 1, self.board.active().name))
                .show_ui(ui, |ui| {
                    for (i, item) in self.board.cards.iter().enumerate() {
                        ui.selectable_value(&mut index, i, format!("{}. {}", i + 1, item.name));
                    }
                });
            if ui
                .add_enabled(self.board.cards.len() < 16, Button::new("+ Задача"))
                .clicked()
            {
                index = self.board.cards.len();
                self.board.cards.push(Card {
                    name: format!("Задача {}", index + 1),
                    ..Default::default()
                });
            }
            if self.board.cards.len() > 1 {
                ui.toggle_value(&mut self.board.delete, "Удалить…");
            }
        });
        if index != self.board.index {
            self.switch_task(index)
        }
        if self.board.delete && ui.button("Удалить текущую задачу из памяти").clicked()
        {
            let old = self.board.index;
            self.switch_task(usize::from(old == 0));
            self.board.cards.remove(old);
            self.board.index = 0;
        }
        hint(ui,"Смена задачи отключит голос, экран и команды. Диалог каждой задачи хранится до выхода или смены настроек.");
        let active = self.board.active_mut();
        ui.add(
            TextEdit::singleline(&mut active.name)
                .char_limit(60)
                .hint_text("Имя задачи"),
        );
        for (s, label) in [
            (&mut active.goal, "Цель"),
            (&mut active.constraints, "Ограничения и поправки"),
            (&mut active.next, "Оставшиеся шаги"),
        ] {
            ui.add(
                TextEdit::singleline(s)
                    .char_limit(512)
                    .hint_text(label)
                    .desired_width(f32::INFINITY),
            );
        }
        if let Some((at, report)) = &active.last {
            hint(
                ui,
                format!(
                    "Последний результат Windows · {} с назад · {report}",
                    at.elapsed().as_secs()
                ),
            )
        }
        ui.add(
            TextEdit::multiline(&mut active.notes)
                .char_limit(4000)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .hint_text("Локальные заметки. Можно сказать «Заметка купить молоко»."),
        );
        ui.add_enabled(!self.busy && !self.recording,Checkbox::new(&mut self.board.share,"Добавлять цель, ограничения и оставшиеся шаги к вопросам")).on_hover_text("Эти три поля получат выбранные чат, зрение или прямой Live. Заметки и сценарии не передаются.");
        ui.separator();
        title(ui, "Сценарии команд");
        hint(ui,"До четырёх локальных команд, например «Открой Блокнот и поставь громкость 35». На каждый запуск нужно подтверждение.");
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.board.draft)
                    .char_limit(320)
                    .hint_text("Команда или цепочка"),
            );
            if ui
                .add_enabled(
                    self.board.active().routines.len() < 8
                        && session::routine(&self.board.draft).is_some(),
                    Button::new("Добавить"),
                )
                .on_disabled_hover_text(
                    "Проверьте фразу по каталогу. Команды для исходного окна недоступны.",
                )
                .clicked()
            {
                let text = std::mem::take(&mut self.board.draft);
                self.board.active_mut().routines.push(text);
            }
        });
        let mut run = None;
        let mut remove = None;
        for (i, phrase) in self.board.active().routines.iter().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !self.busy
                                && !self.recording
                                && !self.screen.connected
                                && self.screen.stream.is_none(),
                            Button::new("Проверить план"),
                        )
                        .clicked()
                    {
                        run = Some(i)
                    }
                    ui.label(phrase);
                    if ui.small_button("Убрать").clicked() {
                        remove = Some(i)
                    }
                })
            });
        }
        if let Some(i) = remove {
            self.board.active_mut().routines.remove(i);
        } else if let Some(i) = run {
            self.run_routine(i)
        }
        if ui.button("Сохранить задачи на ПК").on_hover_text("Записать все карточки, заметки и сценарии открытым текстом в ZeroModel/tasks.json. Без диалогов, разрешений и снимков.").clicked(){
            self.board.message=match self.board.save(){Ok(())=>"Задачи сохранены на этом ПК".into(),Err(e)=>e.to_string()};
        }
        hint(
            ui,
            "На диск записываются только по кнопке. Не храните пароли и токены.",
        );
        if !self.board.message.is_empty() {
            ui.label(&self.board.message);
        }
    }
    pub(super) fn session_settings(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            title(ui, "Live · сеанс");
            ui.add(Slider::new(&mut self.draft.live_minutes, 1..=180).text("Минут на сеанс"));
            ui.add(Slider::new(&mut self.draft.live_turns, 1..=300).text("Реплик на сеанс"));
            hint(ui,"Обычный Live использует выбранные речь, чат и зрение. Прямой Live работает отдельно по WebSocket, без локального распознавания и инструментов.");
            if self.draft.offline {
                hint(ui, "Прямые подключения отключены локальным режимом.");
                return;
            }
            let p = &mut self.draft.direct;
            ui.horizontal_wrapped(|ui| {
                for (kind, name) in [
                    (Provider::Off, "Выключен"),
                    (Provider::OpenAI, "OpenAI Realtime"),
                    (Provider::Gemini, "Gemini Live"),
                    (Provider::Qwen, "Qwen Realtime"),
                ] {
                    ui.selectable_value(&mut p.provider, kind, name);
                }
            });
            let model = match p.provider {
                Provider::Off => return,
                Provider::OpenAI => &mut p.openai,
                Provider::Gemini => &mut p.gemini,
                Provider::Qwen => &mut p.qwen,
            };
            ui.add(
                TextEdit::singleline(model)
                    .char_limit(100)
                    .hint_text("Модель Live")
                    .desired_width(310.),
            );
            if p.provider == Provider::Qwen {
                ui.add(
                    TextEdit::singleline(&mut p.workspace)
                        .char_limit(63)
                        .hint_text("ID пространства · Сингапур"),
                );
            }
            if let Err(e) = p.endpoint() {
                ui.colored_label(WARN, e.to_string());
            }
            hint(ui,"Экспериментальное подключение. Нужен отдельный ключ в разделе «Ключи API». Выбор сервиса не запускает микрофон.");
        });
    }
}

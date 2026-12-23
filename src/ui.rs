use crate::{
    app::App,
    config::{Chat, Service, Speech, GROQ_CHAT, GROQ_FAST, GROQ_STT, ROUTER_FREE},
    Mode,
};
use eframe::egui::*;
mod glass;
use glass::*;
mod screen;
mod session;
mod system;
#[cfg(test)]
mod tests;
pub use glass::style;

const APP_NAME: &str = "Zero Model";

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    General,
    Speech,
    Assistant,
    Vision,
    Live,
    Keys,
    Diagnostics,
}
pub(crate) fn voice_overlay_id() -> ViewportId {
    ViewportId::from_hash_of("voice")
}
fn card(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
    glass_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        draw(ui);
    });
}
fn title(ui: &mut Ui, t: &str) {
    ui.label(RichText::new(t).size(16.).strong().color(ACCENT));
}
fn hint(ui: &mut Ui, t: impl Into<String>) {
    ui.label(RichText::new(t).size(14.).color(NOTE));
}
fn main_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        Button::new(RichText::new(label).color(Color32::WHITE).strong())
            .fill(PRIMARY)
            .corner_radius(10),
    )
}
fn key(ui: &mut Ui, label: &str, c: &mut char) {
    ui.label(label);
    ui.label("Ctrl + Shift +");
    ComboBox::from_id_salt(label)
        .selected_text(c.to_string())
        .width(50.)
        .show_ui(ui, |ui| {
            for x in 'A'..='Z' {
                ui.selectable_value(c, x, x.to_string());
            }
        });
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.events(ctx);
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.config_open && self.busy {
                self.message = "Остановлено".into();
            }
            self.cancel()
        }
        if let Some(path) = ctx.input(|i| match i.raw.dropped_files.as_slice() {
            [file] => file.path.clone(),
            _ => None,
        }) {
            self.load_wav(path);
        }
        self.interface(ctx);
        if self.overlay {
            let status = self.status.clone();
            let level = self.level;
            let preview = if !self.voice.partial.is_empty() {
                self.voice.partial.chars().take(180).collect()
            } else if self.mode == Some(Mode::Dictate) {
                String::new()
            } else {
                self.output.chars().take(180).collect()
            };
            let width = 400.;
            let x = ctx.input(|i| {
                i.viewport()
                    .monitor_size
                    .map(|size| ((size.x - width) / 2.).max(0.))
                    .unwrap_or(24.)
            });
            let height = if preview.is_empty() { 82. } else { 152. };
            let viewport = ViewportBuilder::default()
                .with_title("Zero Model · голос")
                .with_inner_size([width, height])
                .with_position([x, 32.])
                .with_decorations(false)
                .with_taskbar(false)
                .with_active(false)
                .with_always_on_top()
                .with_mouse_passthrough(true);
            ctx.show_viewport_deferred(voice_overlay_id(), viewport, move |ctx, _| {
                CentralPanel::default()
                    .frame(Frame::new().fill(BASE).inner_margin(13))
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            orb(ui, 26.);
                            title(ui, APP_NAME);
                            ui.add(Label::new(&status).truncate());
                        });
                        ui.add(ProgressBar::new(level).fill(ACCENT).desired_height(4.));
                        if !preview.is_empty() {
                            ui.label(&preview);
                        }
                    });
            });
        }
    }
}
impl App {
    fn draft_tools(&mut self, ui: &mut Ui) {
        use crate::voice::Edit;
        if self.cfg.chat == Chat::Off {
            hint(
                ui,
                "Для правки и перевода выберите модель в разделе «Ассистент».",
            );
            return;
        }
        hint(ui,format!("По нажатию весь черновик получит {:?} / {}. Результат останется здесь. До 2400 символов.",self.cfg.chat,self.cfg.chat_model()));
        ui.horizontal_wrapped(|ui| {
            for (label, edit) in [
                ("Исправить ошибки", Edit::Cleanup),
                ("На русский", Edit::Russian),
                ("На английский", Edit::English),
            ] {
                if ui.button(label).clicked() {
                    self.edit_draft(edit);
                }
            }
            if self.voice.original.is_some() && ui.button("Вернуть оригинал").clicked()
            {
                if let Some(text) = self.voice.original.take() {
                    self.transcript = text;
                }
            }
        });
    }
    fn interface(&mut self, ctx: &Context) {
        CentralPanel::default()
            .frame(Frame::new().fill(BASE))
            .show(ctx, |ui| {
                backdrop(ui);
                let side = ((ui.available_width() - 736.) / 2.).max(16.);
                let area = ui.max_rect().shrink2(vec2(side, 14.));
                ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                    self.header(ui);
                    if !self.warning.is_empty() {
                        ui.colored_label(WARN, &self.warning);
                    }
                    if self.config_open {
                        self.settings_bar(ui);
                    }
                    ScrollArea::vertical()
                        .id_salt((
                            self.config_open,
                            self.settings_tab,
                            self.commands,
                            self.screen.open,
                        ))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_space(5.);
                            if self.config_open {
                                self.settings(ui)
                            } else {
                                self.home(ui)
                            }
                            ui.add_space(14.);
                        });
                });
            });
    }

    fn open_settings(&mut self, tab: SettingsTab) {
        self.cancel();
        self.draft = self.cfg.clone();
        self.models.clear();
        self.message.clear();
        self.config_open = true;
        self.settings_tab = tab;
        self.refresh_devices();
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            orb(ui, 29.);
            ui.label(
                RichText::new(if self.config_open {
                    "Настройки"
                } else {
                    APP_NAME
                })
                .size(20.)
                .color(INK),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.config_open {
                    if main_button(ui, "Сохранить").clicked() {
                        self.save();
                    }
                    if ui
                        .button("Назад")
                        .on_hover_text("Выйти без сохранения настроек")
                        .clicked()
                    {
                        self.cancel();
                        self.config_open = false;
                        self.status = "Готово".into();
                        self.services = Default::default();
                    }
                    return;
                }
                if ui
                    .add_enabled_ui(self.tray, |ui| pill(ui, Icon::Tray, "", false))
                    .inner
                    .on_hover_text("В трей · открыть снова по значку Zero Model")
                    .clicked()
                {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Visible(false));
                }
                let connected = self.screen.connected || self.screen.stream.is_some();
                let compact = ui.available_width() < if connected { 367. } else { 332. };
                if pill(
                    ui,
                    Icon::Settings,
                    if compact { "" } else { "Настройки" },
                    false,
                )
                .on_hover_text("Настройки")
                .clicked()
                {
                    self.open_settings(self.settings_tab);
                    return;
                }
                if pill(ui, Icon::Commands, "Команды", self.commands)
                    .on_hover_text("Примеры команд Windows")
                    .clicked()
                {
                    self.commands = !self.commands;
                }
                if pill(
                    ui,
                    Icon::Screen,
                    if connected {
                        "Экран · вкл"
                    } else {
                        "Экран"
                    },
                    self.screen.open,
                )
                .on_hover_text("Выбрать окно или монитор. Закрытие панели отключит экран.")
                .clicked()
                {
                    self.screen.open = !self.screen.open;
                    if self.screen.open {
                        self.list_sources();
                    } else {
                        self.cancel();
                        self.screen = Default::default();
                    }
                }
            });
        });
        if !self.config_open && self.can_stop() {
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Стоп · Esc").color(WARN)).clicked() {
                    self.cancel();
                }
                ui.add(Label::new(&self.status).truncate())
                    .on_hover_text(&self.status);
            });
        }
    }
    fn can_stop(&self) -> bool {
        self.recording
            || self.busy
            || self.screen.connected
            || self.screen.stream.is_some()
            || self.pending_commands.is_some()
            || self.offered.is_some()
            || self.speech_stop.is_some()
    }
    fn composer(&mut self, ui: &mut Ui) {
        glass_frame()
            .corner_radius(26)
            .fill(frost(178))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let placeholder = if self.screen.connected {
                        "Задайте вопрос по экрану…"
                    } else if self.cfg.chat == Chat::Off {
                        "Введите команду, например «Открой калькулятор»"
                    } else {
                        "Напишите вопрос или команду…"
                    };
                    let input = ui.add_sized(
                        [
                            ui.available_width() - BUTTON_HEIGHT - ui.spacing().item_spacing.x,
                            38.,
                        ],
                        TextEdit::singleline(&mut self.input)
                            .vertical_align(Align::Center)
                            .frame(false)
                            .font(FontId::proportional(18.))
                            .hint_text(RichText::new(placeholder).size(17.).color(NOTE)),
                    );
                    let send = pill(ui, Icon::Send, "", true).on_hover_text("Отправить · Enter");
                    if send.clicked()
                        || input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                    {
                        self.submit();
                    }
                });
                ui.separator();
                self.voice_controls(ui);
                self.permissions(ui);
            });
        self.connections(ui);
    }

    fn voice_controls(&mut self, ui: &mut Ui) {
        if let Some(t) = self.voice.metrics.filter(|_| !self.transcript.is_empty()) {
            hint(
                ui,
                format!(
                    "Аудио {:.1} с · распознавание {} мс",
                    self.voice.duration.as_secs_f32(),
                    t.as_millis()
                ),
            );
        }
        if let Some(pcm) = &self.voice.imported {
            hint(ui,format!("WAV · {:.1} с. Распознавание через {:?} / {}. Только в черновик. Облачный запрос может быть платным.",pcm.len() as f32/crate::audio::RATE as f32,self.cfg.speech,self.cfg.speech_model()));
            ui.horizontal_wrapped(|ui| {
                    if ui.button("Распознать WAV").on_hover_text("Передать выбранному распознавателю. Команды и автоматическая вставка отключены.").clicked() {
                        self.transcribe_file();
                    }
                    if ui.button("Отмена").clicked() {
                        self.cancel();
                    }
                });
        }
        if !self.voice.partial.is_empty() {
            hint(ui, format!("Предварительно · {}", self.voice.partial));
        }
        if self.voice.retry.is_some() && !self.busy {
            ui.horizontal_wrapped(|ui| {
                    if ui.button("Повторить в черновик").on_hover_text("Повторно отправить последнюю запись выбранному распознавателю. Внешнее поле не изменится.").clicked() {
                        self.retry_dictation();
                    }
                    if ui.button("Забыть запись").clicked() { self.voice.retry = None; }
                });
        }
        ui.horizontal_wrapped(|ui| {
                if self.recording && self.mode!=Some(Mode::Live){
                    if main_button(ui,"Закончить запись").clicked(){self.release()}
                }else if !self.recording{
                    if pill(ui,Icon::Mic,"Диктовка",false)
                        .on_hover_text("Записать текст в черновик без команд. Можно перетащить WAV PCM16 в окно.")
                        .clicked(){self.start(Mode::Dictate,None)}
                    if pill(ui,Icon::Chat,"Спросить",false).on_hover_text("Начать голосовую команду или вопрос").clicked(){self.start(Mode::Assistant,None)}
                    if pill(ui,Icon::Live,"Live",false)
                        .on_hover_text("Слушает непрерывно. Каждая фраза после паузы передаётся выбранному сервису. Команды только в предпросмотре.")
                        .clicked(){self.start(Mode::Live,None)}
                    let ready=self.keyphrase.as_ref().is_some_and(|(mic,_)| *mic==self.cfg.microphone);
                    if ui.add_enabled(ready && !self.busy,Button::new("По имени"))
                        .on_disabled_hover_text("Для активации откройте «Настройки → Речь» и запишите два обращения.")
                        .on_hover_text("Включить микрофон и отключить экран. Скажите обращение отдельно. Одна следующая фраза отправится выбранному распознавателю. Возможны ложные срабатывания. Esc выключает микрофон.")
                        .clicked(){self.start_standby()}
                }
                if self.speech_stop.is_some() && ui.button("Прервать озвучку").on_hover_text("Сохранить ответ и продолжить Live. Esc останавливает весь сеанс.").clicked(){self.stop_speaking()}

            });
        if self.cfg.tts || self.cfg.direct.provider != crate::realtime::Provider::Off {
            ui.add_enabled(!self.recording,Checkbox::new(&mut self.headphones,"Я в наушниках · озвучивать ответы в Live"))
                    .on_hover_text("Динамики могут запустить повторное распознавание собственного ответа. Для разговора с перебиванием используйте наушники.");
        }
        if self
            .keyphrase
            .as_ref()
            .is_some_and(|(mic, _)| *mic == self.cfg.microphone)
        {
            ui.add_enabled(!self.recording,Checkbox::new(&mut self.filter_voice,"Live · отсеивать голоса по образцу"))
                    .on_hover_text("Сравнивает высоту голоса до отправки фразы. Встречаются ошибки. Перебивание после конца фразы, предварительный текст выключен. В режиме «По имени» фильтр работает всегда.");
        }
        if self.recording && self.mode == Some(Mode::Live) {
            ui.colored_label(
                    WARN,
                    if self.live.direct {"Прямой Live · речь передаётся по мере произнесения. Для остановки нажмите Esc."}
                    else if self.voice.standby { "Микрофон открыт · обращение проверяется на ПК. После обращения одна фраза уходит на распознавание. Esc для выхода." }
                    else if self.cfg.wake { "Live · локально жду «Окей, Кинни» перед каждой просьбой. Esc завершает сеанс." }
                    else { "Микрофон открыт. Каждая фраза уходит на распознавание. Esc завершает сеанс." },
                );
        }
    }

    fn permissions(&mut self, ui: &mut Ui) {
        if !self.screen.connected {
            ui.horizontal_wrapped(|ui| {
                if ui.checkbox(&mut self.allow,"Разрешить команды Windows на этот сеанс")
                    .on_hover_text("Планы ИИ, цепочки до 4 шагов, громкость от 80%, включение звука, программы вне каталога и личные ярлыки требуют подтверждения. В Live доступен только предпросмотр.")
                    .changed() {
                    self.cancel();
                }
                if !self.allow || (self.recording && self.mode == Some(Mode::Live)) {
                    hint(ui, "Только предпросмотр");
                } else {
                    ui.colored_label(WARN, "Локальные команды могут выполняться сразу");
                }
            });
        }
    }
    fn connections(&mut self, ui: &mut Ui) {
        if !self.live.direct {
            let chat = Chat::OPTIONS
                .iter()
                .find(|x| x.0 == self.cfg.chat)
                .map_or("выключен", |x| x.1);
            let screen = if self.screen.connected {
                "Экран подключён · Esc отключает"
            } else if self.screen.stream.is_some() {
                "Экран только на этом ПК"
            } else {
                "Экран не передаётся"
            };
            ui.vertical_centered(|ui| {
                hint(
                    ui,
                    format!(
                        "Речь · {:?}      Чат · {chat}      {screen}",
                        self.cfg.speech
                    ),
                );
            });
        }
        if !self.can_stop()
            && self.cfg.chat == Chat::Off
            && self.transcript.is_empty()
            && ui
                .link(
                    RichText::new("Выбрать модель для вопросов")
                        .color(ACCENT)
                        .underline(),
                )
                .clicked()
        {
            self.open_settings(SettingsTab::Assistant);
        }
    }
    fn home(&mut self, ui: &mut Ui) {
        self.client_panel(ui);
        if self.groq_missing && self.cfg.uses_groq() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(WARN, "Для работы с Groq нужен ключ.");
                if ui
                    .link(RichText::new("Открыть ключи API").color(ACCENT).underline())
                    .clicked()
                {
                    self.open_settings(SettingsTab::Keys);
                }
            });
        }
        let idle = !self.commands
            && !self.screen.open
            && !self.board.open
            && self.voice.imported.is_none()
            && self.voice.retry.is_none()
            && self.output.is_empty()
            && self.transcript.is_empty()
            && self.client.is_none()
            && !self.can_stop()
            && !self.live.paused;
        if idle {
            let room = ui.available_height();
            ui.vertical_centered(|ui| {
                ui.add_space(((room - 405.) * 0.38).clamp(0., 170.));
                if room >= 395. {
                    orb(ui, if room < 465. { 42. } else { 88. });
                    ui.add_space(4.);
                }
                ui.label(
                    RichText::new("Чем могу помочь?")
                        .size(if room < 465. { 25. } else { 31. })
                        .color(INK),
                );
                ui.add_space(if room < 465. { 0. } else { 10. });
            });
        }
        if (!self.can_stop() && self.status != "Готово") || self.elapsed().is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&self.status).strong().color(ACCENT));
                if let Some(t) = self.elapsed() {
                    hint(ui, format!("{} мс", t.as_millis()));
                }
            });
        }
        if self.recording {
            ui.add(ProgressBar::new(self.level).desired_height(6.).fill(ACCENT));
        }
        self.composer(ui);
        if self.screen.open {
            self.screen_panel(ui);
        }
        if self.pending_commands.is_some() {
            card(ui, |ui| {
                title(ui, "Подтверждение действий");
                ui.label(&self.output);
                let mut ready = true;
                if let Some(pending) = &mut self.pending_commands {
                    for choice in &mut pending.applications {
                        ui.label(format!("Программа для «{}»", choice.query));
                        let mut selected = choice.selected;
                        for (i, label) in choice.labels().enumerate() {
                            ui.radio_value(&mut selected, Some(i), label);
                        }
                        choice.selected = selected;
                        ready &= choice.ready();
                    }
                }
                if !ready {
                    ui.colored_label(WARN, "Выберите нужную программу или отмените запрос.");
                }
                hint(
                    ui,
                    "При ошибке следующие шаги остановятся. Уже выполненные действия сохранятся.",
                );
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(ready, Button::new("Подтвердить и выполнить"))
                        .clicked()
                    {
                        self.confirm_commands();
                    }
                    if ui.button("Отменить · Esc").clicked() {
                        self.cancel();
                    }
                });
            });
        }
        if self.commands {
            card(ui, |ui| {
                title(ui, "Локальные команды");
                hint(ui,"Нажмите на пример, чтобы заполнить строку. Для выполнения включите команды в этом сеансе. Live показывает только план.");
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.command_filter)
                            .hint_text("Поиск по фразе или действию · RU / EN"),
                    );
                    if ui.button("Сбросить").clicked() {
                        self.command_filter.clear();
                    }
                });
                let filter = self.command_filter.trim().to_lowercase();
                ScrollArea::vertical().id_salt("command_catalog").max_height(260.).show(ui,|ui|{
                let mut count = 0;
                let mut previous = "";
                for tool in crate::intent::TOOLS
                    .iter()
                    .filter(|t| filter.is_empty() || t.contains(&filter))
                {
                    if previous != tool.action.group() {
                        previous = tool.action.group();
                        ui.add_space(6.);
                        ui.label(RichText::new(previous).color(ACCENT).strong());
                    }
                    count += 1;
                    let (phrase, tip) = tool.example(self.cfg.english);
                    let (other, alt) = tool.example(!self.cfg.english);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(phrase).on_hover_text(format!("{other} · {alt}")).clicked(){
                            self.input=phrase.into();
                            self.commands=false;
                        }
                        ui.label(tip);
                        if tool.action.needs_window(){
                            ui.colored_label(ACCENT,format!("Ctrl + Shift + {}",self.cfg.assistant_key))
                                .on_hover_text("Только голосом из исходного окна. Введённый текст покажет предпросмотр.");
                        }else if tool.action.confirmation(){
                            ui.colored_label(WARN,"Подтверждение");
                        }
                    });
                }
                if count == 0 {
                    hint(ui, "Совпадений нет. Попробуйте «громкость» или «tab».");
                }
                });
                hint(
                    ui,
                    r"Скажите «Открой» и название из меню «Пуск». Например, «Открой Стим» или «Открой Visual Studio Code». Если вариантов несколько, выберите программу. Для переносных приложений можно добавить .lnk в %LOCALAPPDATA%\ZeroModel\apps.",
                );
            });
        }
        let priority = self.recording
            || self.live.paused
            || self.offered.is_some()
            || self.live_preview.is_some();
        if priority {
            self.session_panel(ui);
        }
        if !self.transcript.is_empty() || !self.output.is_empty() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    title(
                        ui,
                        if self.mode == Some(Mode::Dictate) {
                            "Черновик"
                        } else {
                            "Вы"
                        },
                    );
                    if ui.button("Скопировать текст").clicked() {
                        ui.ctx().copy_text(self.transcript.clone());
                    }
                });
                let rows = self.transcript.lines().count().clamp(2, 8);
                ui.add(
                    TextEdit::multiline(&mut self.transcript)
                        .desired_rows(rows)
                        .desired_width(f32::INFINITY)
                        .interactive(!self.busy && self.pending_commands.is_none()),
                );
                if self.mode == Some(Mode::Dictate) && !self.busy && !self.recording {
                    self.draft_tools(ui);
                }
                if !self.output.is_empty() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        title(ui, "Kinny");
                        if ui.button("Скопировать ответ").clicked() {
                            ui.ctx().copy_text(self.output.clone());
                        }
                    });
                    ui.label(&self.output);
                }
            });
        }
        if !self.history.is_empty()
            || !self.transcript.is_empty()
            || !self.output.is_empty()
            || self.screen.connected
            || self.live.direct
        {
            ui.horizontal_wrapped(|ui| {
                let messages = if self.live.direct {
                    self.live.direct_history.len()
                } else if self.screen.connected {
                    self.screen.previous.as_ref().map_or(0, Vec::len)
                } else {
                    self.history.len()
                };
                hint(ui, format!("В памяти диалога · {messages}"));
                if ui.small_button("Очистить").clicked() {
                    self.cancel();
                    self.history.clear();
                    self.board.active_mut().last = None;
                    self.transcript.clear();
                    self.output.clear();
                    self.input.clear();
                }
            });
        }
        if !priority {
            self.session_panel(ui);
        }
        if idle {
            ui.vertical_centered(|ui| hint(ui,format!("Удерживайте Ctrl + Shift + {} для диктовки или Ctrl + Shift + {} для вопроса",self.cfg.dictate_key,self.cfg.assistant_key)));
        }
    }
    fn settings_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut self.draft.offline, "Только локальные серверы")
                .on_hover_text(
                    "Zero Model обращается к 127.0.0.1. Настройте сервер на локальные веса.",
                )
                .changed()
            {
                self.cancel();
                self.models.clear();
                self.message.clear();
            }
            if self.draft.offline {
                self.draft.direct.provider = crate::realtime::Provider::Off;
                if !self.draft.speech.local() {
                    self.draft.speech = Speech::Whisper;
                }
                if self.draft.chat.cloud() {
                    self.draft.chat = Chat::Off;
                }
                if self.draft.vision_provider.cloud() {
                    self.draft.vision_provider = Chat::Off;
                    self.draft.vision_model.clear();
                }
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4., 4.);
            ui.spacing_mut().button_padding =
                vec2(if ui.available_width() < 580. { 7. } else { 11. }, 5.);
            for (tab, label) in [
                (SettingsTab::General, "Общие"),
                (SettingsTab::Speech, "Речь"),
                (SettingsTab::Assistant, "Ассистент"),
                (SettingsTab::Vision, "Зрение"),
                (SettingsTab::Live, "Live"),
                (SettingsTab::Keys, "Ключи API"),
                (SettingsTab::Diagnostics, "Диагностика"),
            ] {
                let button = if self.settings_tab == tab {
                    Button::new(RichText::new(label).color(Color32::WHITE)).fill(PRIMARY)
                } else {
                    Button::new(label)
                };
                if ui.add(button.corner_radius(10)).clicked() {
                    self.settings_tab = tab;
                }
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(WARN, &self.message);
        }
    }
    fn settings(&mut self, ui: &mut Ui) {
        match self.settings_tab {
            SettingsTab::General => {
                card(ui, |ui| {
                    title(ui, "Профиль для игр");
                    ui.horizontal_wrapped(|ui| {
                if ui.button("Выбрать Groq")
                    .on_hover_text("Разрешить облако для речи, чата и отдельно подключаемого экрана. Отключить локальные подсказки во время речи и ожидание «Окей, Кинни».")
                    .clicked()
                {
                    self.cancel();
                    self.models.clear();
                    self.draft.use_groq();
                    self.message = "Выбран Groq. Запишите ключ, если он ещё не добавлен, и нажмите «Сохранить».".into();
                }
                if !self.draft.offline && self.draft.chat == Chat::Groq
                    && ui.add_enabled(!self.busy, Button::new("Проверить Groq"))
                        .on_hover_text("Запросить каталог через сохранённый ключ. Без аудио, снимков и истории чата.")
                        .clicked()
                {
                    self.fetch_models(false);
                }
            });
                    hint(ui, "Whisper Turbo для речи, GPT-OSS 120B для чата, Qwen для экрана. Groq получает аудио и запросы при использовании. Экран подключается отдельно. Действуют лимиты вашего тарифа.");
                });
                card(ui, |ui| {
                    title(ui, "Горячие клавиши");
                    ui.horizontal_wrapped(|ui| {
                        key(ui, "Диктовка", &mut self.draft.dictate_key);
                        key(ui, "Ассистент", &mut self.draft.assistant_key);
                    });
                });
            }
            SettingsTab::Speech => self.speech_settings(ui),
            SettingsTab::Assistant => self.assistant_settings(ui),
            SettingsTab::Vision => self.vision_settings(ui),
            SettingsTab::Live => self.session_settings(ui),
            SettingsTab::Keys => self.key_settings(ui),
            SettingsTab::Diagnostics => self.system_panel(ui),
        }
        if (self.settings_tab == SettingsTab::Assistant && self.draft.chat == Chat::Qwen)
            || (self.settings_tab == SettingsTab::Vision
                && self.draft.vision_provider == Chat::Qwen)
        {
            ui.label("Qwen · пространство Сингапура для чата, экрана и Live");
            ui.add(
                TextEdit::singleline(&mut self.draft.direct.workspace)
                    .char_limit(63)
                    .hint_text("ID пространства"),
            );
        }
    }
    fn speech_settings(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            title(ui, "Распознавание речи");
            ui.horizontal_wrapped(|ui| {
                if !self.draft.offline {
                    ui.selectable_value(&mut self.draft.speech, Speech::Groq, "Groq");
                    ui.selectable_value(&mut self.draft.speech, Speech::OpenRouter, "OpenRouter");
                    ui.selectable_value(
                        &mut self.draft.speech,
                        Speech::OpenAI,
                        "OpenAI · эксперимент",
                    );
                    ui.selectable_value(
                        &mut self.draft.speech,
                        Speech::Gemini,
                        "Gemini · эксперимент",
                    );
                }
                ui.selectable_value(
                    &mut self.draft.speech,
                    Speech::Whisper,
                    "Whisper · локально",
                );
                ui.selectable_value(&mut self.draft.speech, Speech::Ollama, "Ollama · локально");
                ui.selectable_value(
                    &mut self.draft.speech,
                    Speech::Local,
                    "Local STT · эксперимент",
                );
            });
            if self.draft.speech == Speech::Whisper {
                ui.checkbox(&mut self.draft.whisper_managed,"Запускать Whisper вместе с распознаванием")
                    .on_hover_text("Zero Model сам запускает установленный whisper.cpp при первом запросе и освобождает память при простое. Срок зависит от профиля нагрузки. Снимите флажок для своего сервера.");
            }
            if self.draft.speech == Speech::Whisper && self.draft.whisper_managed {
                ui.label("Whisper Large V3 Turbo · Q5 · русский и английский");
                ui.checkbox(&mut self.draft.whisper_cpu,"Только процессор")
                    .on_hover_text("Освободит видеопамять для игры или Ollama. Распознавание может занять больше времени.");
            } else {
                ui.horizontal(|ui| {
                    ui.label("Модель");
                    ui.text_edit_singleline(match self.draft.speech {
                        Speech::Local => &mut self.draft.local_api_stt,
                        Speech::OpenAI => &mut self.draft.openai_stt,
                        Speech::Gemini => &mut self.draft.gemini_stt,
                        Speech::Groq => &mut self.draft.groq_stt,
                        Speech::OpenRouter => &mut self.draft.router_stt,
                        Speech::Whisper => &mut self.draft.local_stt,
                        Speech::Ollama => &mut self.draft.ollama_stt,
                    });
                    if self.draft.speech == Speech::Local {
                        ui.label("Порт");
                        ui.add(DragValue::new(&mut self.draft.local_port).range(1..=65535));
                    } else if self.draft.speech == Speech::Whisper {
                        ui.label("Порт");
                        ui.add(DragValue::new(&mut self.draft.whisper_port).range(1..=65535));
                    } else if self.draft.speech == Speech::Ollama {
                        ui.label("Порт");
                        ui.add(DragValue::new(&mut self.draft.ollama_port).range(1..=65535));
                    }
                });
            }
            if self.draft.speech == Speech::Whisper && self.draft.whisper_managed {
                hint(ui, "Речь обрабатывается на этом ПК без ключей и квот. При первом запросе дождитесь загрузки модели.");
                if ui.add_enabled(!self.busy && !self.recording,Button::new("Загрузить Whisper в память"))
                    .on_hover_text("Запустить локальную модель заранее и проверить готовность сервера без доступа к микрофону. Файлы из сети не скачиваются.")
                    .clicked() {
                    self.check_audio_model();
                }
            } else if self.draft.speech == Speech::Whisper {
                hint(ui,"Запустите whisper-server из whisper.cpp с моделью на 127.0.0.1, маршрут /inference.");
            } else if self.draft.speech == Speech::Ollama {
                hint(ui,"Нужны локальная аудиомодель (например, gemma4:e4b) и Ollama с поддержкой /v1/audio/transcriptions. Порт общий с чатом.");
                if ui.add_enabled(!self.busy,Button::new("Проверить аудиомодель")).on_hover_text("Проверить возможности установленной модели через локальный API. Запись не требуется.").clicked(){
                    self.check_audio_model();
                }
            } else if self.draft.speech == Speech::Local {
                hint(ui,"Свой сервер на 127.0.0.1 с /v1/audio/transcriptions. Порт общий с Local для чата и экрана.");
            } else {
                if self.draft.speech == Speech::Gemini {
                    hint(ui,"Генеративная расшифровка может изменить текст. Планы команд требуют проверки.");
                }
                self.draft.wake = false;
                self.draft.partials = false;
                hint(ui, "Запись отправляется выбранному сервису распознавания.");
                if self.draft.speech == Speech::Groq {
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(
                            &mut self.draft.groq_stt,
                            GROQ_STT.into(),
                            "Turbo · быстрее",
                        );
                        ui.selectable_value(
                            &mut self.draft.groq_stt,
                            "whisper-large-v3".into(),
                            "Large V3 · точнее",
                        );
                    });
                    hint(ui, "Диктовка до 90 секунд занимает один запрос. В Live каждая фраза расходует квоту.");
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Язык");
                for (code, label) in [("ru", "Русский"), ("en", "English"), ("", "Авто")]
                {
                    ui.selectable_value(&mut self.draft.language, code.into(), label);
                }
            });
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("mic")
                    .width(320.)
                    .truncate()
                    .selected_text(if self.draft.microphone.is_empty() {
                        "Системный микрофон"
                    } else {
                        &self.draft.microphone
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.draft.microphone,
                            String::new(),
                            "Системный микрофон",
                        );
                        for name in &self.devices {
                            ui.selectable_value(&mut self.draft.microphone, name.clone(), name);
                        }
                    });
                if ui.button("Обновить").clicked() {
                    self.refresh_devices()
                }
            });
            if !matches!(self.draft.speech, Speech::OpenRouter | Speech::Gemini) {
                ui.add(
                    TextEdit::singleline(&mut self.draft.dictionary)
                        .hint_text("Словарь для распознавания · Kinny, Groq, Ollama")
                        .desired_width(f32::INFINITY),
                );
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!self.busy, Button::new("Проверить микрофон"))
                    .on_hover_text(
                        "5 секунд в памяти на этом компьютере без отправки распознавателю.",
                    )
                    .clicked()
                {
                    self.microphone_test();
                }
                if self.recording {
                    ui.add(
                        ProgressBar::new(self.level)
                            .desired_width(180.)
                            .fill(ACCENT),
                    );
                    if ui.button("Стоп").clicked() {
                        self.cancel();
                        self.message = "Проба отменена".into();
                    }
                } else if self.voice.sample.is_some()
                    && ui
                        .add_enabled(!self.busy, Button::new("Прослушать пробу"))
                        .clicked()
                {
                    self.play_sample();
                }
            });
        });
        card(ui, |ui| {
            title(ui, "Обращение по имени");
            hint(ui, "Нажмите «Проверить микрофон». За 5 секунд дважды скажите «Кинни» одинаково с паузой около секунды. Затем нажмите «Запомнить обращение» и сохраните настройки.");
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!self.busy && self.voice.sample.is_some(), Button::new("Запомнить обращение"))
                    .on_hover_text("Два образца сравниваются на ПК. После обучения звук удаляется из пробы. Признаки действуют до закрытия приложения.")
                    .clicked(){self.learn_keyphrase();}
                if self.keyphrase.is_some() && ui.button("Забыть обращение").clicked() {
                    self.keyphrase=None;
                    self.filter_voice=false;
                    self.message="Образец удалён из памяти".into();
                }
            });
            if self
                .keyphrase
                .as_ref()
                .is_some_and(|(mic, _)| *mic == self.draft.microphone)
            {
                ui.colored_label(
                    ACCENT,
                    "Образец готов · на главном экране доступна кнопка «По имени»",
                );
            }
            hint(ui, "Обращение произносится отдельно. Дождитесь статуса «Слушаю одну фразу». При совпадении следующая реплика может уйти в облако. Сходство голосов не гарантирует, кто говорит.");
        });
        card(ui, |ui| {
            title(ui, "Голос и нагрузка");
            self.power_settings(ui);
            ui.horizontal_wrapped(|ui| {
                ui.label("Пауза в конце фразы");
                ui.add(
                    Slider::new(&mut self.draft.pause_ms, 300..=1500)
                        .step_by(20.)
                        .suffix(" мс"),
                )
                .on_hover_text(
                    "Для Live и «По имени». Увеличьте, если Кинни отвечает до окончания вопроса.",
                );
            });
            ui.checkbox(&mut self.draft.preview,"Оставлять диктовку в черновике").on_hover_text("Снимите галочку для ввода по горячей клавише в поддерживаемых полях. Enter автоматически не отправляется.");
            ui.checkbox(&mut self.draft.paragraphs,"Преобразовывать «новая строка» и «новый абзац»").on_hover_text("Только при диктовке. Также работают «с новой строки», «на новой строке», «в новом абзаце», «с нового абзаца», new line и new paragraph. Остальные слова сохраняются. В неподдерживаемом поле останется черновик.");
            ui.checkbox(&mut self.draft.noisy_room,"Шумная комната").on_hover_text("Убирает низкочастотный гул и повышает порог активации Live. Для тихой речи отключите.");
            if self.draft.speech.local() {
                ui.checkbox(&mut self.draft.partials,"Предварительный текст во время речи").on_hover_text("В игровом режиме раз в 4 с передаются последние 4 с, в обычном раз в 2 с до 8 с речи. Только локально. Для действий используется итоговый текст.");
                ui.checkbox(&mut self.draft.wake,"Live · ждать «Окей, Кинни»").on_hover_text("Запустите Live. Локальный сервер распознаёт каждую фразу. В чат и зрение попадёт только запрос после обращения. Можно сказать OK Kinny. Предварительный текст в этом режиме выключен.");
            }
        });
    }
    fn assistant_settings(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            title(ui, "Ассистент");
            let old = self.draft.chat;
            ui.horizontal_wrapped(|ui| {
                for (kind, title) in [(Chat::Off, "Выкл.")].into_iter().chain(Chat::OPTIONS) {
                    if !self.draft.offline || !kind.cloud() {
                        ui.selectable_value(&mut self.draft.chat, kind, title);
                    }
                }
            });
            if old != self.draft.chat {
                self.cancel();
                self.models.clear();
                self.message.clear();
            }
            if self.draft.chat == Chat::Groq {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut self.draft.groq_chat,
                        GROQ_CHAT.into(),
                        "GPT-OSS 120B",
                    );
                    ui.selectable_value(
                        &mut self.draft.groq_chat,
                        GROQ_FAST.into(),
                        "GPT-OSS 20B · быстрее",
                    );
                });
            } else if self.draft.chat == Chat::OpenRouter {
                ui.selectable_value(&mut self.draft.router_chat, ROUTER_FREE.into(), "GPT-OSS 120B · Free")
                    .on_hover_text("Нужен отдельный ключ OpenRouter. Возможны очереди и ограничения бесплатного доступа.");
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Ответы");
                ui.selectable_value(&mut self.draft.english, false, "Русский");
                ui.selectable_value(&mut self.draft.english, true, "English");
                ui.checkbox(&mut self.draft.tts, "Озвучивать голосом Windows");
            });
            ui.horizontal_wrapped(|ui|{
                ui.label("Длина ответа в чате");
                ui.selectable_value(&mut self.draft.detailed_answers,false,"Коротко").on_hover_text("Просить модель уложиться в 1–3 предложения.");
                ui.selectable_value(&mut self.draft.detailed_answers,true,"Подробно").on_hover_text("Попросить объяснение с шагами и примером. Может увеличить задержку и расход токенов. Диктовка и экран не меняются.");
            });
            if self.draft.tts {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Голос Windows");
                    for (code, label) in
                        [("", "Системный"), ("ru", "Русский"), ("en", "English (US)")]
                    {
                        ui.selectable_value(&mut self.draft.tts_language, code.into(), label)
                            .on_hover_text(
                                "Нужен установленный голос Windows SAPI выбранного языка.",
                            );
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add(Slider::new(&mut self.draft.tts_rate, -10..=10).text("Темп"));
                    ui.add(
                        Slider::new(&mut self.draft.tts_volume, 0..=100).text("Громкость голоса"),
                    );
                });
                ui.checkbox(&mut self.draft.speaker_mode, "Live · отвечать через динамики").on_hover_text("По умолчанию звук микрофона отбрасывается на время ответа и ещё 380 мс. Esc работает всегда.");
                if self.draft.speaker_mode {
                    ui.checkbox(&mut self.draft.duplex,"Перебивать голосом через динамики · эксперимент")
                        .on_hover_text("Вычитает озвучку Кинни из микрофона. Может увеличить нагрузку и задержку до начала речи. Если Кинни слышит себя, отключите эту опцию или используйте наушники.");
                }
            }
            if self.draft.chat == Chat::Off {
                hint(
                    ui,
                    "Диктовка, локальные команды и отдельно настроенное зрение работают без чата.",
                );
                return;
            }
            ui.horizontal(|ui| {
                if matches!(self.draft.chat, Chat::Local | Chat::Ollama) {
                    ui.label("127.0.0.1");
                    let port = if self.draft.chat == Chat::Ollama {
                        &mut self.draft.ollama_port
                    } else {
                        &mut self.draft.local_port
                    };
                    ui.add(DragValue::new(port).range(1..=65535));
                }
                if ui
                    .add_enabled(!self.busy, Button::new("Получить модели"))
                    .on_hover_text(
                        "Проверяет доступность списка моделей. Не отправляет аудио или историю.",
                    )
                    .clicked()
                {
                    self.fetch_models(false)
                }
            });
            let model = self.draft.model_mut();
            ui.horizontal(|ui| {
                ui.label("Модель");
                ui.text_edit_singleline(model);
            });
            if !self.listing_vision && !self.models.is_empty() {
                ComboBox::from_id_salt("models")
                    .selected_text("Выбрать из списка")
                    .width(390.)
                    .show_ui(ui, |ui| {
                        ui.add(TextEdit::singleline(&mut self.filter).hint_text("Поиск"));
                        let filter = self.filter.to_lowercase();
                        for id in self
                            .models
                            .iter()
                            .filter(|s| s.to_lowercase().contains(&filter))
                        {
                            ui.selectable_value(model, id.clone(), id);
                        }
                    });
            }
        });
    }
    fn key_settings(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            title(ui, "Ключи API");
            hint(ui,"Запись и удаление действуют сразу. Ключи хранятся в диспетчере учётных данных Windows. Также поддерживаются переменные среды.");
            let field_width = (ui.available_width() - 320.).clamp(140., 340.);
            for (i, label, service) in [
                (0, "Groq", Service::Groq),
                (1, "OpenRouter", Service::OpenRouter),
                (2, "OpenAI", Service::OpenAI),
                (3, "Gemini", Service::Gemini),
                (4, "Qwen", Service::Qwen),
                (5, "Claude", Service::Anthropic),
                (6, "Kimi", Service::Kimi),
                (7, "Vercel", Service::Vercel),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.allocate_ui(vec2(100., 32.), |ui| {
                        ui.set_min_width(100.);
                        ui.label(label);
                    });
                    let key = &mut self.services[i];
                    ui.add(
                        TextEdit::singleline(key)
                            .password(true)
                            .desired_width(field_width)
                            .hint_text("Новый ключ"),
                    );
                    if ui.button("Записать").clicked() {
                        self.message = match service.write(key) {
                            Ok(()) => {
                                key.clear();
                                if matches!(service, Service::Groq) {
                                    self.groq_missing = false;
                                }
                                format!("{label} · ключ записан")
                            }
                            Err(e) => e.to_string(),
                        };
                    }
                    if ui
                        .button("Удалить")
                        .on_hover_text("Удалить сохранённый ключ из Windows")
                        .clicked()
                    {
                        self.message = match service.delete() {
                            Ok(()) => {
                                if matches!(service, Service::Groq) {
                                    self.groq_missing = service.read().is_err();
                                }
                                format!("{label} · ключ удалён")
                            }
                            Err(e) => e.to_string(),
                        };
                    }
                });
            }
        });
    }
}

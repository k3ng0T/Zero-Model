use super::*;
use crate::config::Power;
impl App {
    pub(super) fn client_panel(&mut self, ui: &mut Ui) {
        let Some(link) = self.client.clone() else {
            return;
        };
        use crate::bridge::Work;
        card(ui, |ui| {
            ui.colored_label(WARN, "Внешний клиент · CLI / MCP. Esc отзывает доступ.");
            if let Some(request) = link.pending() {
                ui.label(format!(
                    "Запрос {} · {}",
                    request.key,
                    request.work.description()
                ));
                if matches!(request.work, Work::Plan(_)) {
                    if !self.allow {
                        let mut grant = link.once_allowed();
                        if ui
                            .checkbox(
                                &mut grant,
                                "Разрешаю команды Windows только для этого плана",
                            )
                            .changed()
                        {
                            link.once(grant)
                        }
                    }
                    hint(ui,"Перед выполнением потребуется ещё одно подтверждение. Для отмены нажмите Esc.");
                }
                if matches!(
                    request.work,
                    Work::Task(_) | Work::Observe | Work::Point(..)
                ) {
                    ui.label(format!(
                        "Цель · {} · {:?}",
                        self.screen
                            .selected
                            .as_ref()
                            .map_or("не выбрана", |s| s.label()),
                        self.screen.mode
                    ));
                    if matches!(request.work, Work::Task(_)) {
                        let cfg = self.cfg.for_screen();
                        ui.label(format!(
                            "Кадры и запрос получит {:?} / {}",
                            cfg.chat,
                            cfg.chat_model()
                        ));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Разрешить этот запрос").clicked() {
                        self.accept_client(&request.key)
                    }
                    if ui.button("Отклонить").clicked() {
                        link.end("denied")
                    }
                });
            } else {
                hint(ui,"Клиент получает статусы своих запросов. Для передачи каждого снимка требуется отдельное согласие. Сначала настройте экран или команды, затем разрешите нужный режим.");
            }
            if ui.button("Отозвать доступ").clicked() {
                self.cancel()
            }
        });
    }
    pub(super) fn power_settings(&mut self, ui: &mut Ui) {
        let mut power = self.draft.power();
        ui.horizontal_wrapped(|ui| {
            for (profile, label) in [
                (Power::Game, "Игра"),
                (Power::Economy, "Экономия"),
                (Power::Balance, "Баланс"),
            ] {
                ui.selectable_value(&mut power, profile, label);
            }
        });
        self.draft.set_power(power);
        hint(ui,match power{
            Power::Game=>"Индикатор до 4 раз/с, предварительный текст раз в 4 с. В Live до 9 запросов речи Groq или прямого Live за минуту. До двух дополнительных кадров автоанализа.",
            Power::Economy=>"Только снимки по запросу. Частичная расшифровка приостановлена. Лимиты голоса как в игре.",
            Power::Balance=>"Полная частота индикатора. Предварительный текст раз в 2 с, до 6 дополнительных кадров автоанализа."
        });
        hint(ui,format!("Свой процесс Whisper освобождается через {} с простоя. Профиль не меняет модель и качество итогового распознавания.",crate::whisper::idle(power).as_secs()));
    }
    pub(super) fn system_panel(&mut self, ui: &mut Ui) {
        if ui.toggle_value(&mut self.metrics.open,"Диагностика и память").on_hover_text("Проверки конфигурации без обращения к сервисам. Обезличенные метрики за текущий сеанс.").clicked(){self.message.clear()}
        if !self.metrics.open {
            return;
        }
        card(ui, |ui| {
            title(ui, "ТЕКУЩИЙ ПРОФИЛЬ");
            let s = &self.cfg;
            let vision = s.for_screen();
            ui.label(format!(
                "Речь · {:?}   Чат · {:?}   Экран · {:?}   Прямой Live · {:?}",
                s.speech, s.chat, vision.chat, s.direct.provider
            ));
            if let Err(e) = s.check_speech() {
                ui.colored_label(WARN, e.to_string());
            }
            if let Err(e) = vision.check_image() {
                hint(ui, format!("Экран · {e}"))
            }
            hint(ui,"Проверка настроек не обращается к сети. Доступность моделей и ключей проверяйте отдельно.");
            for (title, series) in [
                ("До результата", &self.metrics.total),
                ("Первый текст", &self.metrics.first),
                ("Распознавание", &self.metrics.speech),
            ] {
                let (n, a, b) = series.percentiles();
                if let (Some(a), Some(b)) = (a, b) {
                    ui.label(format!("{title} · {n} замеров · p50 {a} мс · p95 {b} мс"));
                }
            }
            ui.label(format!(
                "Прерываний {} · ошибок запросов {}",
                self.metrics.cancelled, self.metrics.errors
            ));
            if let Some(sample) = &self.metrics.sample {
                let cpu = self.metrics.cpu.map_or(
                    "повторите замер спустя секунду".into(),
                    |p| format!("{p:.2}%"),
                );
                ui.label(format!(
                    "Частная память {:.1} МиБ · рабочий набор {:.1} МиБ · CPU {cpu}",
                    sample.private as f64 / 1048576.,
                    sample.working as f64 / 1048576.
                ));
            }
            ui.horizontal_wrapped(|ui|{
                if ui.button("Замерить процесс").on_hover_text("Два нажатия с интервалом от секунды дают средний CPU основного процесса. Без постоянного опроса, внешних серверов и GPU.").clicked(){
                    if let Err(e)=self.metrics.sample(){self.message=e.to_string()}
                }
                if ui.button("Экспорт JSON").on_hover_text("Локальный файл в %LOCALAPPDATA%\\ZeroModel\\metrics. Только агрегаты и профиль нагрузки.").clicked(){
                    self.message=match self.metrics.export(self.cfg.power()){Ok(path)=>format!("Отчёт сохранён · {}",path.display()),Err(e)=>e.to_string()};
                }
                if ui.button("Сбросить замеры").clicked(){self.metrics=Default::default();self.metrics.open=true;}
            });
            hint(ui,"До 256 последних замеров каждого вида. Сохранение настроек начинает новую серию. Данные не включают текст, ключи, звук, имена окон и кадры.");
            let mut models = vec![];
            if self.cfg.chat == Chat::Ollama {
                models.push(self.cfg.ollama.clone())
            }
            if self.cfg.speech == Speech::Ollama {
                models.push(self.cfg.ollama_stt.clone())
            }
            if vision.chat == Chat::Ollama {
                models.push(vision.ollama)
            }
            models.sort();
            models.dedup();
            if !models.is_empty() {
                hint(ui,"Выгрузка действует и на другие приложения этого сервера. Используйте для свободной модели. Следующий запрос загрузит её заново.");
                for name in models {
                    if ui
                        .add_enabled(
                            !self.busy,
                            Button::new(format!("Выгрузить из Ollama · {name}")),
                        )
                        .clicked()
                    {
                        self.release_ollama(name)
                    }
                }
            }
        });
    }
}

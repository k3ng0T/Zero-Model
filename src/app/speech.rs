use super::*;

impl App {
    pub(super) fn duplex_enabled(&self) -> bool {
        self.mode == Some(Mode::Live)
            && self.cfg.tts
            && self.cfg.speaker_mode
            && self.cfg.duplex
            && !self.headphones
    }
    pub fn learn_keyphrase(&mut self) {
        if self.recording || self.busy {
            return;
        }
        let Some(sample) = self.voice.sample.as_ref() else {
            return;
        };
        if self.voice.sampling_mic.as_ref() != Some(&self.draft.microphone) {
            self.message = "Микрофон изменился. Запишите новую пробу.".into();
            return;
        }
        self.message = match audio::Keyphrase::learn(sample) {
            Ok(template) => {
                self.keyphrase = Some((self.draft.microphone.clone(), template));
                self.voice.sample = None;
                "Образец готов до выхода из приложения. Сохраните настройки и нажмите «По имени»."
                    .into()
            }
            Err(err) => err.to_string(),
        };
    }
    pub(super) fn accept_audio(&mut self, pcm: &[i16]) -> bool {
        if self.voice.standby || self.filter_voice {
            let Some((_, template)) = self
                .keyphrase
                .as_ref()
                .filter(|(mic, _)| *mic == self.cfg.microphone)
            else {
                self.cancel();
                self.status = "Образец для выбранного микрофона недоступен".into();
                return false;
            };
            if self.voice.standby && !std::mem::take(&mut self.voice.armed_phrase) {
                if template.matches(pcm) {
                    self.invalidate();
                    self.voice.armed_until = Some(Instant::now() + Duration::from_secs(8));
                    self.status = "Обращение распознано · слушаю одну фразу 8 секунд".into();
                    self.bus.ctx.request_repaint_after(Duration::from_secs(8));
                }
                return false;
            }
            if !template.similar_voice(pcm) {
                if !self.busy {
                    self.voice.armed_phrase = false;
                    self.finish("Фраза пропущена · голос отличается от образца");
                }
                return false;
            }
        }
        if pcm.is_empty() {
            self.voice.armed_phrase = false;
            self.voice.stop_partial();
            self.finish("Шум пропущен · продолжаю слушать");
            return false;
        }
        if self.cfg.game_audio
            && self.cfg.speech == crate::config::Speech::Groq
            && !self.live_budget.take(Instant::now())
        {
            self.cancel();
            self.status="Live остановлен после 9 запросов речи за минуту. Подождите или используйте горячую клавишу.".into();
            return false;
        }
        true
    }
    pub fn check_audio_model(&mut self) {
        self.cancel();
        self.busy = true;
        self.message = if self.draft.speech == crate::config::Speech::Whisper {
            "Загружаю Whisper…"
        } else {
            "Проверяю модель в Ollama…"
        }
        .into();
        let (id, bus, api, config) = (
            self.id(),
            self.bus.clone(),
            self.api.clone(),
            self.draft.clone(),
        );
        self.handle = Some(self.runtime.spawn(async move {
            bus.send(match api.audio_model(&config).await {
                Ok(summary) => Event::Result(id, summary),
                Err(e) => Event::Error(
                    id,
                    format!("{:?} · {} · {e}", config.speech, config.speech_model()),
                ),
            });
        }));
    }
    pub fn load_wav(&mut self, path: std::path::PathBuf) {
        if self.recording || self.busy || self.config_open || self.screen.connected {
            return;
        }
        self.cancel();
        self.busy = true;
        self.status = "Читаю WAV локально".into();
        let (id, bus) = (self.id(), self.bus.clone());
        thread::spawn(move || {
            bus.send(match audio::import_wav(&path) {
                Ok(pcm) => Event::Imported(id, pcm),
                Err(err) => Event::Error(id, err.to_string()),
            })
        });
    }
    pub fn transcribe_file(&mut self) {
        if let Some(pcm) = self.voice.imported.take() {
            self.cancel();
            self.mode = Some(Mode::Dictate);
            self.begin_timing();
            self.recognize(pcm);
        }
    }
    pub fn microphone_test(&mut self) {
        self.cancel();
        self.message = "Проба 5 секунд · только на этом ПК. Esc отменяет запись.".into();
        self.stop = Arc::new(AtomicBool::new(false));
        self.recording = true;
        self.busy = true;
        let (id, cid, bus) = (self.id(), self.capture_id, self.bus.clone());
        let name = self.draft.microphone.clone();
        self.voice.sampling_mic = Some(name.clone());
        let stop = self.stop.clone();
        let opts = audio::Recording {
            diagnostic: true,
            noisy: self.draft.noisy_room,
            ..Default::default()
        };
        thread::spawn(move || {
            if let Err(e) = audio::record(
                &name,
                opts,
                stop,
                || {},
                |pcm| bus.send(Event::MicSample(id, pcm)),
                |level| bus.send(Event::Meter(cid, level)),
                |_| {},
            ) {
                bus.send(Event::Error(id, e.to_string()));
            }
        });
    }
    pub fn play_sample(&mut self) {
        if let Some(pcm) = self.voice.sample.clone() {
            self.busy = true;
            self.message = "Воспроизвожу пробу локально".into();
            let (id, bus) = (self.id(), self.bus.clone());
            let generation = self.gen.clone();
            thread::spawn(move || {
                bus.send(
                    match audio::play_test(pcm, || generation.load(Ordering::Acquire) != id) {
                        Ok(()) => Event::Result(id, "Воспроизведение завершено".into()),
                        Err(e) => Event::Error(id, e.to_string()),
                    },
                );
            });
        }
    }
    pub(super) fn preview_audio(&mut self, pcm: Vec<i16>) {
        if !self.cfg.partials
            || self.voice.standby
            || (self.mode == Some(Mode::Live) && self.filter_voice)
            || !self.cfg.speech.local()
            || self.busy
            || (self.mode == Some(Mode::Live) && self.cfg.wake)
            || self.voice.worker.as_ref().is_some_and(|h| !h.is_finished())
        {
            return;
        }
        let cfg = self.cfg.clone();
        let api = self.api.clone();
        let bus = self.bus.clone();
        let id = self.id();
        self.voice.worker = Some(self.runtime.spawn(async move {
            if let Ok(text) = api.transcribe(&cfg, &pcm).await {
                bus.send(Event::PartialText(id, text));
            }
        }));
    }

    pub(super) fn accept_transcript(&mut self, mut text: String) {
        self.voice.retry = None;
        let live = self.mode == Some(Mode::Live);
        if live && self.duplex_enabled() && self.voice.echo_text(&text, self.speech_stop.is_some())
        {
            self.voice.armed_phrase = false;
            self.finish("Эхо пропущено · продолжаю слушать");
            return;
        }
        if live && self.cfg.wake && !self.voice.standby {
            let armed = std::mem::take(&mut self.voice.armed_phrase)
                || self
                    .voice
                    .armed_until
                    .take()
                    .is_some_and(|until| Instant::now() < until);
            if let Some(tail) = voice::wake_prefix(&text) {
                if tail.is_empty() {
                    self.voice.armed_until = Some(Instant::now() + Duration::from_secs(8));
                    self.finish("Слушаю одну фразу · 8 секунд");
                    self.bus.ctx.request_repaint_after(Duration::from_secs(8));
                    return;
                }
                text = tail.to_owned();
            } else if !armed && voice::turn(&text) != voice::Turn::Stop {
                self.finish("Жду «Окей, Кинни»");
                return;
            }
        }
        if self.mode == Some(Mode::Assistant) || live {
            match voice::turn(&text) {
                voice::Turn::Stop => {
                    self.cancel();
                    return;
                }
                voice::Turn::Ignore => {
                    self.finish("Фоновая фраза пропущена");
                    return;
                }
                voice::Turn::Clarify => {
                    self.transcript = text;
                    self.output = if self.cfg.english {
                        "Please repeat the complete request with the final target or value."
                    } else {
                        "Повторите просьбу целиком с нужным названием или числом."
                    }
                    .into();
                    self.finish("Нужно уточнение · действий не было");
                    return;
                }
                voice::Turn::Ready => {}
            }
        }
        self.transcript = text;
        self.process();
    }

    pub fn retry_dictation(&mut self) {
        if self.busy || self.recording || self.mode != Some(Mode::Dictate) {
            return;
        }
        if let Some(pcm) = self.voice.retry.take() {
            let draft = std::mem::take(&mut self.transcript);
            self.invalidate();
            self.target = None;
            self.begin_timing();
            self.recognize(pcm);
            self.transcript = draft;
        }
    }

    pub fn edit_draft(&mut self, edit: voice::Edit) {
        if self.mode != Some(Mode::Dictate) || self.busy || self.recording {
            return;
        }
        self.invalidate();
        self.target = None;
        self.voice.retry = None;
        self.begin_timing();
        self.status = "Обрабатываю копию черновика".into();
        self.busy = true;
        let (api, cfg, bus, id) = (
            self.api.clone(),
            self.cfg.clone(),
            self.bus.clone(),
            self.id(),
        );
        let input = self.transcript.clone();
        self.handle = Some(self.runtime.spawn(async move {
            bus.send(match api.edit_draft(&cfg, &input, edit).await {
                Ok(text) => Event::Edited(id, text),
                Err(err) => Event::Error(id, err.to_string()),
            });
        }));
    }
}

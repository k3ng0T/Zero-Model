# Zero Model · карта кода и диагностика

Открой строку по симптому, перейди к указанной функции и запусти узкий тест. Пути ниже относятся к Rust-приложению в корне Zero-Model. [План и фактические проверки](../PLAN.md) · [Запуск и настройки](../README.md) · [Правила обновления карты](../AGENTS.md).

## Где искать по симптому

Если Windows CI показывает `chunks_exact_to_as_chunks` при отличающихся версиях Rust, проверь [audio.rs](../src/audio.rs) — `voiced` и `record`, [capture.rs](../src/capture.rs) — `full_hd_frame_is_downscaled_in_memory`. Используются полные блоки фиксированного размера. Хвост Live остаётся в буфере до следующей порции звука.

Версия в заголовке главного окна задаётся через `CARGO_PKG_VERSION` в [main.rs](../src/main.rs). Источник — [Cargo.toml](../Cargo.toml). Сверяйте с [историей изменений](../CHANGELOG.md) и [правилами публикации](../CONTRIBUTING.md).

В последнем столбце указан фильтр для `cargo test`. Если нужна ручная проверка, она помечена явно. Тесты с локальным HTTP-сервером и искусственными кадрами не подтверждают качество распознавания или работу с реальным окном.

| Симптом | Где смотреть сначала | Как проверить |
|---|---|---|
| Окно не открывается, интерфейс не реагирует на событие | [main.rs](../src/main.rs) — `main`, `Bus::send`, `Event` → [ui.rs](../src/ui.rs) — `App::update` → [app.rs](../src/app.rs) — `App::events`. После отправки события нужен запрос перерисовки | Вручную запустить EXE, свернуть в трей и открыть по значку |
| Не срабатывают горячие клавиши, Esc или трей | [hotkeys.rs](../src/hotkeys.rs) — `run`, `CHANGE`, `WATCH`, `WM_HOTKEY`, `WM_TIMER` → `App::events`. Проверить занятые сочетания, `config_open`, `overlay`, `watching` | Вручную проверить нажатие, отпускание и Esc. В тестовой сборке глобальные клавиши отключены |
| Миллисекунды от старого запроса или времени запуска | [app.rs](../src/app.rs) — `OperationTime`, `begin_timing`, `finish`, `invalidate` → [ui.rs](../src/ui.rs) — `home`. Для предпросмотра также [app/screen.rs](../src/app/screen.rs) — `preview_source`, `screen_update` | `timing_is_scoped_to_one_operation`, `failed_preview_and_probe_never_report_previous_duration` |
| После отпускания висит «Завершаю запись» | [audio.rs](../src/audio.rs) — `check_start`, `record` → [app.rs](../src/app.rs) — `release`, `Event::AudioError`. При остановке до запуска потока обычный выход без события оставлял `busy` включённым | `early_release_finishes_without_opening_the_microphone` |
| Микрофон не открывается, пропадают слоги, Live режет фразы | [config.rs](../src/config.rs) — `check_speech`, `Speech::check_key` → [audio.rs](../src/audio.rs) — `devices`, `stream`, `Converter::sample`, `Detector::push`, `voiced`. Моно 16 кГц, блок 20 мс, запас 300 мс, порог тишины 500 мс | `audio::tests`, затем вручную проверить устройство и начало фразы |
| Запись есть, текста нет | [app.rs](../src/app.rs) — `audio` → [audio.rs](../src/audio.rs) — `wav` → [api.rs](../src/api.rs) — `transcribe`, `checked`, `read_json` → `Event::Transcript` | `wav_dictation_stays_literal` |
| Диктовка запускает команду, не вставляет или меняет поле | [app.rs](../src/app.rs) — `start`, `process`, `target` → [desktop.rs](../src/desktop.rs) — `Target::snapshot`, `check`, `insert`, `safe_text`, `editor_name`. Проверить черновик, горячую клавишу, приложение, фокус, модификаторы | `never_send_return`, `wav_dictation_stays_literal`, вручную в пустом тестовом поле |
| Блокнот принял сообщение, но абзацы не появились | [desktop.rs](../src/desktop.rs) — `notepad_paragraphs`, `replace_selection`. Обычный EDIT без автопрокрутки может молча отказаться от длинной вставки. Сравнить позицию выделения до и после EM_REPLACESEL. Не повторять автоматически | `native_edit_keeps_long_unicode_paragraphs` на скрытом EDIT Windows. Реальный Блокнот проверяется отдельно |
| Оборвалась длинная запись, пропал кусок, нужна повторная попытка | [voice.rs](../src/voice.rs) — `chunks`, `dictate` → `App::recognize` → [app/speech.rs](../src/app/speech.rs) — `retry_dictation`. Проверить порог `audio::voiced`, сообщения `DictationProgress` и очистку `voice.retry` | `split_at_silence_preserves_pcm`, `retry_is_draft_only_and_edits_keep_original` |
| Нет активации, срабатывания от шума, пропал предварительный текст | [audio.rs](../src/audio.rs) — `Recording`, `Detector::push` → [app/speech.rs](../src/app/speech.rs) — `preview_audio`, `accept_transcript` → [voice.rs](../src/voice.rs) — `wake_prefix`, `Voice::stop_partial` | `activation_and_paragraphs`, `noisy_room_rejects_short_and_soft_bursts`, `partials_and_unaddressed_voice_cannot_dispatch` |
| Проба микрофона, воспроизведение или импорт WAV | [app/speech.rs](../src/app/speech.rs) — `microphone_test`, `play_sample`, `load_wav`, `transcribe_file` → [audio.rs](../src/audio.rs) — `record`, `play_test`, `import_wav`. Проба остаётся в памяти. Импорт ждёт отдельного клика | `wav_import_waits_for_confirmation_and_keeps_draft`, вручную проверить выбранный микрофон |
| Ошибка перевода, редактирования или абзацев | [ui.rs](../src/ui.rs) — `draft_tools` → `App::edit_draft` → `Api::edit_draft` → `Event::Edited`. Замена слов о переносах — отдельная настройка, `voice::paragraphs` | `retry_is_draft_only_and_edits_keep_original`, `activation_and_paragraphs` |
| Ollama отвечает на текст, но не на голос | [config.rs](../src/config.rs) — `Speech::Ollama`, `ollama_stt`, `check_speech` → [app/speech.rs](../src/app/speech.rs) — `check_audio_model` → [api.rs](../src/api.rs) — `audio_model` для метаданных, `transcribe` для WAV. Проверить версию сервера и общий порт | `ollama_speech_is_local_and_never_executes_dictation`, `quiet_live_continues_and_caps_are_checked`, отдельный `installed_ollama_smoke` |
| Live закрывается при тишине, не слышит обращение или отвечает на свой голос | [api.rs](../src/api.rs) — `NoSpeech` → [app.rs](../src/app.rs) — `Event::Quiet`, `SpeechStarted`, `answer` → [desktop.rs](../src/desktop.rs) — `speak`. Контролировать `armed_phrase`, `mute_input`, `headphones` и установленный голос SAPI. Темп и громкость относятся только к озвучке | `late_audio_and_expired_wake_do_not_start_new_requests`, `quiet_live_continues_and_caps_are_checked` |
| Команда не понята или осталась в предпросмотре | [intent.rs](../src/intent.rs) — `plan`, `parse`, `number`, `Action::needs_window` → `App::process` → [desktop.rs](../src/desktop.rs) — `execute`, `link`, `launch`. Проверить `allow`, Live, подключённый экран и исходное окно | `intent::tests`, `commands_are_previewed_by_default_even_with_chat` |
| Настройки не применились, отсутствует ключ, выбран чужой профиль | [ui.rs](../src/ui.rs) — `settings` → `App::save` → [config.rs](../src/config.rs) — `Settings::load`, `validate`, `save`, `for_screen`, `Service::read` | `config::tests`, `vision_never_uses_cloud_in_local_mode` |
| Список моделей пустой, чат обрывается, ошибка HTTP | `App::fetch_models` → [api.rs](../src/api.rs) — `request`, `models`, `reply`, `stream`, `StreamText::feed`, `checked`. Уточнить сервер, порт, модель и ответ HTTP | `chat_stream_and_catalog`, `failed_service_does_not_pollute_chat`, `api::tests` |
| Нет источника, чёрный кадр, окно сменилось | [ui/screen.rs](../src/ui/screen.rs) — `screen_panel` → [app/screen.rs](../src/app/screen.rs) — `list_sources`, `preview_source` → [capture.rs](../src/capture.rs) — `sources`, `Source::validate`, `take`, `encode` | `capture::tests`. Вручную снять Калькулятор с 0, затем с 7, закрыть окно и повторить захват |
| Предпросмотр есть, модель кадр не видит | [ui/screen.rs](../src/ui/screen.rs) — `vision_settings` → `App::test_vision` → [vision.rs](../src/vision.rs) — `probe`. Для запроса по окну проверить `App::see` → `Request::advance` → `Api::look` | `multi_step_vision_uses_fresh_frames_and_separate_profile`. Вручную «Проверить зрение» отправляет только цветные полосы |
| Метка смещена или шаг не предлагается | [vision.rs](../src/vision.rs) — `prompt`, `Step::parse`, `Request::advance` → [controls.rs](../src/controls.rs) — `locate`, `review` → `App::screen_update` → `screen_panel`. Для Guide координаты даёт модель, для подтверждения — границы элемента UI Automation | `guide_can_only_point_at_a_frame`, `approval_marks_the_target_only_on_the_current_frame`, `scope_and_action_limits` |
| Повтор нажатия, шаг без изменения окна, отказ подтверждения | [controls.rs](../src/controls.rs) — `sensitive`, `locate`, `review` → [vision.rs](../src/vision.rs) — `Job::active`, `Request::advance`. Сверить имя, роль, PID, окно, срок кадра, состояние и уникальность элемента | `unchanged_window_stops_before_another_upload`, `repeat_steps_are_blocked`, `restricted_controls` |
| После отмены возвращается старый ответ или продолжает звучать голос | [app.rs](../src/app.rs) — `cancel`, `reset_input`, `invalidate`, `answer`, `events` → [desktop.rs](../src/desktop.rs) — `speak`. В Live озвучивание требует режима наушников | `no_stale_events_after_cancel_or_barge_in`, `monitor_is_read_only_and_cancel_invalidates_consent` |

## Маршрут одного запроса

1. Текст входит через `App::submit`. Кнопка или горячая клавиша вызывает `App::start`. Обычная запись завершается через `release`, Live выдаёт отдельное событие `Audio` на фразу. Окончательная расшифровка и текст сходятся в `App::process`.
2. Порядок веток в `process` важен. Сначала диктовка с немедленным выходом, затем голосовой стоп Live, подключённый экран, локальный план, чат. Диктовка отключает экран и не отправляет Enter. До 16 000 символов, для одной строки — Unicode группами до 16 символов с проверкой фокуса перед каждой группой. Переносы разрешены в проверенном поле Блокнота. Вручную набранная команда не получает HWND чужого приложения.
3. Локальный план допускает до четырёх распознанных команд. Для связанных с окном действий нужна отдельная команда. Для экранного поручения предел другой — восемь шагов в одном окне. В Live поручение понижается до подсказок. Монитор доступен только для просмотра.
4. `Event::Delta` добавляет фрагменты, `Event::Answer` или `Update::Finished` завершает ответ. Обычный чат хранит до восьми пар с общим лимитом 24 000 байт. Экран держит только последнюю пару в `screen.previous`. После ошибки не добавляй частичный ответ в историю.

## Границы операций, которые легко сломать

- **Локальная речь.** Ollama принимает WAV через `/v1/audio/transcriptions` на общем порту с чатом, модель речи задаётся отдельно. Предварительные запросы только для Ollama и Whisper, не чаще одного раза за две секунды по последним восьми секундам, максимум один запрос в работе. Событие `PartialText` меняет только отображение. Итоговая запись отменяет предварительную. При включённой активации в Live предварительные запросы выключены.
- **Live.** При `wake` локальный распознаватель слышит все фразы в активном Live. Вызов ассистента проходит только по обращению в начале фразы либо по началу следующей фразы за восемь секунд после отдельного обращения. Голосовой стоп доступен без обращения. В режиме динамиков `mute_input` отбрасывает звук во время синтеза и ещё 380 мс. Режим наушников сохраняет перебивание. Это защита от самопрослушивания без вычитания акустического эха.
- **Длинный текст.** Диктовка до десяти минут. При достижении лимита `App::audio` отсоединяет внешнее поле и сохраняет PCM в `voice.imported` до подтверждения или отмены. Проверка — `dictation_limit_keeps_recording_until_confirmed`. После завершения идут последовательные запросы с разделением по минимуму энергии между 22 и 28 секундами. Только полный результат может пойти во внешнее поле. Если сервис недоступен, PCM остаётся в памяти до повтора, отмены, сброса ввода или явного удаления. Повтор и импорт WAV всегда идут в черновик. Правка и перевод отправляют только текст выбранному чату по кнопке, без истории и автоматического ввода.
- **Замер распознавания.** `App::recognize` задаёт `voice.recognition_started` и длительность входа, `Event::Transcript` фиксирует `voice.metrics` до вызова `process`. Включены подготовка WAV и все сетевые запросы распознавателю. Ожидание чата, озвучка и ввод измеряются отдельно от распознавания.

- **Отмена.** `gen` помечает запросы и шаги. `capture_id` помечает микрофон. `invalidate` отменяет текущий запрос, включая подтверждение, но сохраняет поток Live. `reset_input` также останавливает запись. `cancel` дополнительно отключает экран. Потоки ОС должны проверять актуальность сами, даже если задача Tokio прервана.
- **Время.** Раньше общий момент старта переживал смену статуса. Теперь переходы идут от `Idle` к `Running` через `begin_timing`, затем к `Finished` при первом `finish`. Отмена сбрасывает таймер. Точки отсчёта — отправка текста, отпускание кнопки, готовая фраза Live, отдельная операция экрана или настроек. Озвучка не продлевает время ответа. Промежуточный кадр подключённого экрана не завершает запрос. Время JPEG и модели под кадром поступает отдельно через `Update::Timing`.
- **Экран.** Предпросмотр остаётся в памяти. При подключении отправляется JPEG с длинной стороной до 1600 пикселей. Не расширяй захват при потере окна. Перед действием проверяются цель и одноразовое согласие, кадр действителен 45 секунд. Отсутствие видимых изменений после нажатия останавливает цепочку. Изменение картинки само по себе не гарантирует успех.
- **Профили.** `draft` действует в настройках, `cfg` — после сохранения. Файл — `%LOCALAPPDATA%\ZeroModel\settings.json`. Ключи меняются сразу в Windows Credential Manager, запасной источник — `GROQ_API_KEY` и `OPENROUTER_API_KEY`. Не записывай секреты, речь, текст запросов или снимки в диагностические отчёты. `vision_provider = Chat::Off` наследует профиль чата, отдельный профиль работает при выключенном чате.
- **Локальные сервисы.** По умолчанию Whisper на 8081 принимает WAV через `/inference`, Ollama на 11434 и Local на 1234 используют `/v1/models` и `/v1/chat/completions`. Порты настраиваются. Ключи облачных сервисов не нужны локальному распознавателю. [Описание подключений](PROVIDERS_RU.md) и [инструментов](TOOLS_RU.md) включают также будущие возможности.

## Проверка исправлений

Запускай из корня. Замени фильтр в первой команде именем теста из таблицы. В [flow_tests.rs](../src/flow_tests.rs) есть `app`, `drain`, `server`, `sequence`, `vision_request` и `fake_action`. Для тестов без рабочего стола доступны `capture::fixture` и локальные HTTP-ответы. Не используй личные окна или настоящие ключи в автотестах.

```powershell
cargo test --locked --offline -j 1 timing_is_scoped_to_one_operation -- --test-threads=1
cargo fmt --check
cargo clippy --locked --offline --all-targets -j 1 -- -D warnings
cargo test --release --locked --offline -j 1 -- --test-threads=1
cargo build --release --locked --offline -j 1
```

Для `--offline` нужны уже загруженные зависимости. Проверяй именно `target\release\zero-model.exe` после пересборки. Если меняется маршрут события, ограничение или способ проверки, обнови соответствующую строку и раздел карты вместе с кодом. Результат прогона запиши в [PLAN.md](../PLAN.md).

### Whisper и локальный голосовой ввод

| Симптом | Где проверить | Тест |
|---|---|---|
| Нет подключения при первом запросе | [ui.rs](../src/ui.rs) → [app/speech.rs](../src/app/speech.rs) — `check_audio_model` или обычная диктовка → [api.rs](../src/api.rs) — `audio_model`, `transcribe` → [whisper.rs](../src/whisper.rs) — `Manager::endpoint`, `Server::spawn`, `ready`. Проверить файлы из README, DLL и режим CPU. Только 127.0.0.1, динамический порт, уникальный префикс, `/health` до 60 с, затем `/inference` | `installed_whisper_smoke` |
| Перестал работать собственный сервер или режим «Авто» стал английским | [config.rs](../src/config.rs) — `whisper_managed` по умолчанию выключен, `whisper_port` и `local_stt` остаются для ручного запуска. [api.rs](../src/api.rs) — отправить `language=auto` явно, словарь в `prompt` | `external_whisper_profiles_keep_their_port_and_model`, `whisper_auto_language_and_vocabulary` |
| После работы занята видеопамять | [whisper.rs](../src/whisper.rs) — общий процесс для клонов API, Job Object завершает только своего потомка, таймер от последнего запроса 180 с. [app.rs](../src/app.rs) — `save` сбрасывает менеджер при смене режима или сервиса | `installed_whisper_smoke` и проверка списка процессов после выхода |

Используй те же два WAV, что для проверки Ollama ниже. Команда `cargo test --release --locked --offline -j 1 installed_whisper_smoke -- --ignored --nocapture --test-threads=1` распознаёт русский дважды, английский явно и с автоопределением. `ZERO_VERIFY_PROFILE=1` проверяет текущий профиль Whisper и Ollama. Без этой переменной используется тестовая конфигурация, для процессора задай `ZERO_TEST_CPU=1`. Прогон не меняет настройки.

В `installed_whisper_smoke` сравниваются все 15 слов по порядку. В отчёте выводится известная ошибка Turbo Q5 «капель» → «капел». Тест принимает точный результат или одно это расхождение. Другие ошибки приводят к отказу. Для проверки только Ollama на компьютере с выбранным Whisper оставь `ZERO_VERIFY_PROFILE` незаданной.

### Прогон с установленной Ollama

| Симптом | Где проверить | Тест |
|---|---|---|
| Теряется первый звук, особенно на границе частей | [api.rs](../src/api.rs) — `transcribe` принимает PCM для всех режимов. [audio.rs](../src/audio.rs) — `wav` добавляет 280 мс тишины в начале и 100 мс в конце только для Ollama. Не добавлять эти отсчёты в VAD, длительность или повтор | `ollama_edges_keep_original_pcm`, `wav_in_memory` |
| Прогрев CUDA длится больше 90 с | [api.rs](../src/api.rs) — `OLLAMA_INFERENCE_TIMEOUT` даёт локальному распознаванию, чату и зрению до 300 с. Проверить `ollama ps`, единственный слушающий процесс на 11434 и журнал `%LOCALAPPDATA%\Ollama\server.log`. Если Ollama уже в трее, второй `serve` не нужен | `installed_ollama_smoke` |

Тест `installed_ollama_smoke` запускается отдельно и только с тестовыми файлами. Он использует HTTP на 127.0.0.1:11434, проверяет наличие модели, два языка, перевод и изображение. По умолчанию модель `gemma4:e4b`, переменная `ZERO_TEST_MODEL` задаёт другой локальный тег. Сначала проверь `ollama list`. Файлы WAV в `target` не хранятся в Git.

1. Синтезируй локальным голосом Windows фразу “Open the calculator. The green notebook is on the table.” в `target/voice-test.wav` (PCM16, моно, 16 кГц). Тест проверяет слова calculator и green. Никаких команд не выполняет.
2. Для `target/ru-test.wav` использован [пример голоса Irina от Piper](https://huggingface.co/rhasspy/piper-voices/tree/main/ru/ru_RU/irina/medium/samples), файл `speaker_0.mp3`, преобразованный в WAV PCM16, моно, 16 кГц. Эталон из 15 слов записан в `src/flow_tests.rs`. Наличие слов не эквивалентно оценке WER.
3. Выполни `cargo test --release --locked --offline -j 1 installed_ollama_smoke -- --ignored --nocapture --test-threads=1` в окружении с доступом к локальному серверу. Не подставляй личные записи. Отдельно фиксируй первый запуск и повтор с прогретой моделью.
4. Чтобы проверить именно локальный профиль этой установки, задай `$env:ZERO_VERIFY_PROFILE='1'` перед тестом. Тест читает `Settings::load()`, проверяет режим без облака, черновик, язык ru, порт и модель для всех трёх ролей до передачи WAV. Настройки на диске не меняет. Для обычного прогона оставь переменную незаданной.

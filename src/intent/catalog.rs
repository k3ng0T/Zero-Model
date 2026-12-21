use super::{Action, Browser, Folder, Media};

/// Only exact phrases from this catalog and explicitly typed arguments are executable.
pub struct Tool {
    pub action: Action,
    pub ru: &'static str,
    pub en: &'static str,
    pub tip_ru: &'static str,
    pub tip_en: &'static str,
    pub aliases: &'static [&'static str],
}
impl Tool {
    pub fn matches(&self, text: &str) -> bool {
        let fields = [self.ru, self.en];
        fields
            .into_iter()
            .chain(self.aliases.iter().copied())
            .any(|phrase| {
                if text == phrase {
                    return true;
                }
                let Some(name) = phrase
                    .strip_prefix("открой ")
                    .or_else(|| phrase.strip_prefix("open "))
                else {
                    return false;
                };
                ["открой ", "запусти ", "open ", "launch ", "start "]
                    .iter()
                    .any(|verb| text.strip_prefix(verb) == Some(name))
            })
    }
    pub fn example(&self, english: bool) -> (&'static str, &'static str) {
        if english {
            (self.en, self.tip_en)
        } else {
            (self.ru, self.tip_ru)
        }
    }
    pub fn contains(&self, filter: &str) -> bool {
        [self.ru, self.en, self.tip_ru, self.tip_en]
            .into_iter()
            .chain(self.aliases.iter().copied())
            .any(|s| s.to_lowercase().contains(filter))
    }
}
pub const TOOLS: &[Tool] = &[
    Tool {
        action: Action::App("Notepad"),
        ru: "открой блокнот",
        en: "open notepad",
        tip_ru: "Системный Блокнот",
        tip_en: "Windows Notepad",
        aliases: &[],
    },
    Tool {
        action: Action::App("Calculator"),
        ru: "открой калькулятор",
        en: "open calculator",
        tip_ru: "Системный калькулятор",
        tip_en: "Windows Calculator",
        aliases: &[],
    },
    Tool {
        action: Action::App("Explorer"),
        ru: "открой проводник",
        en: "open file explorer",
        tip_ru: "Открыть Проводник",
        tip_en: "Open Windows File Explorer",
        aliases: &["open explorer"],
    },
    Tool {
        action: Action::App("Paint"),
        ru: "открой paint",
        en: "open paint",
        tip_ru: "Редактор Paint, если установлен",
        tip_en: "Launch Paint if installed",
        aliases: &["открой пейнт"],
    },
    Tool {
        action: Action::App("Steam"),
        ru: "открой стим",
        en: "open steam",
        tip_ru: "Найти Steam в приложениях Windows",
        tip_en: "Find Steam in Windows apps",
        aliases: &[],
    },
    Tool {
        action: Action::App("Telegram"),
        ru: "открой телеграм",
        en: "open telegram",
        tip_ru: "Найти Telegram в приложениях Windows",
        tip_en: "Find Telegram in Windows apps",
        aliases: &[
            "открой телеграмм",
            "открой телеграм десктоп",
            "open telegram desktop",
        ],
    },
    Tool {
        action: Action::App("Discord"),
        ru: "открой дискорд",
        en: "open discord",
        tip_ru: "Найти Discord в приложениях Windows",
        tip_en: "Find Discord in Windows apps",
        aliases: &[],
    },
    Tool {
        action: Action::App("Firefox"),
        ru: "открой фаерфокс",
        en: "open firefox",
        tip_ru: "Найти Firefox в приложениях Windows",
        tip_en: "Find Firefox in Windows apps",
        aliases: &["открой файрфокс", "открой мозилу", "open mozilla firefox"],
    },
    Tool {
        action: Action::App("Google Chrome"),
        ru: "открой хром",
        en: "open chrome",
        tip_ru: "Найти Google Chrome в приложениях Windows",
        tip_en: "Find Google Chrome in Windows apps",
        aliases: &["open google chrome", "открой гугл хром"],
    },
    Tool {
        action: Action::App("Microsoft Edge"),
        ru: "открой эдж",
        en: "open edge",
        tip_ru: "Найти Microsoft Edge в приложениях Windows",
        tip_en: "Find Microsoft Edge in Windows apps",
        aliases: &["open microsoft edge", "открой едж"],
    },
    Tool {
        action: Action::Folder(Folder::Downloads),
        ru: "открой загрузки",
        en: "open downloads",
        tip_ru: "Открыть папку текущего пользователя",
        tip_en: "Open this Windows user folder",
        aliases: &[],
    },
    Tool {
        action: Action::Folder(Folder::Documents),
        ru: "открой документы",
        en: "open documents",
        tip_ru: "Открыть папку текущего пользователя",
        tip_en: "Open this Windows user folder",
        aliases: &[],
    },
    Tool {
        action: Action::Folder(Folder::Pictures),
        ru: "открой изображения",
        en: "open pictures",
        tip_ru: "Открыть папку текущего пользователя",
        tip_en: "Open this Windows user folder",
        aliases: &[],
    },
    Tool {
        action: Action::Folder(Folder::Desktop),
        ru: "открой рабочий стол",
        en: "open desktop",
        tip_ru: "Открыть папку текущего пользователя",
        tip_en: "Open this Windows user folder",
        aliases: &[],
    },
    Tool {
        action: Action::Settings("sound"),
        ru: "открой настройки звука",
        en: "open sound settings",
        tip_ru: "Показать параметры Windows, не меняя их",
        tip_en: "Show Windows settings without changing them",
        aliases: &[],
    },
    Tool {
        action: Action::Settings("display"),
        ru: "открой настройки экрана",
        en: "open display settings",
        tip_ru: "Показать параметры Windows, не меняя их",
        tip_en: "Show Windows settings without changing them",
        aliases: &[],
    },
    Tool {
        action: Action::Site("https://www.youtube.com/"),
        ru: "открой ютуб",
        en: "open youtube",
        tip_ru: "Открыть www.youtube.com в браузере",
        tip_en: "Open www.youtube.com in your browser",
        aliases: &["открой ютьюб"],
    },
    Tool {
        action: Action::Site("https://www.google.com/"),
        ru: "открой гугл",
        en: "open google",
        tip_ru: "Открыть www.google.com в браузере",
        tip_en: "Open www.google.com in your browser",
        aliases: &[],
    },
    Tool {
        action: Action::Site("https://github.com/"),
        ru: "открой гитхаб",
        en: "open github",
        tip_ru: "Открыть github.com в браузере",
        tip_en: "Open github.com in your browser",
        aliases: &[],
    },
    Tool {
        action: Action::Site("https://www.wikipedia.org/"),
        ru: "открой википедию",
        en: "open wikipedia",
        tip_ru: "Открыть www.wikipedia.org в браузере",
        tip_en: "Open www.wikipedia.org in your browser",
        aliases: &[],
    },
    Tool {
        action: Action::Site("https://www.bing.com/"),
        ru: "открой бинг",
        en: "open bing",
        tip_ru: "Открыть www.bing.com в браузере",
        tip_en: "Open www.bing.com in your browser",
        aliases: &[],
    },
    Tool {
        action: Action::Site("https://www.twitch.tv/"),
        ru: "открой твич",
        en: "open twitch",
        tip_ru: "Открыть www.twitch.tv в браузере",
        tip_en: "Open www.twitch.tv in your browser",
        aliases: &[],
    },
    Tool {
        action: Action::Volume(35),
        ru: "громкость тридцать пять",
        en: "set volume to thirty five",
        tip_ru: "Задать от 0 до 100% и проверить уровень",
        tip_en: "Set and read back the level from 0 to 100%",
        aliases: &[],
    },
    Tool {
        action: Action::ReadVolume,
        ru: "какая громкость",
        en: "current volume",
        tip_ru: "Показать уровень звука и состояние отключения",
        tip_en: "Show current level and mute state",
        aliases: &[
            "уровень громкости",
            "show volume",
            "what is the volume",
            "какая сейчас громкость",
            "какая у меня громкость",
            "покажи громкость",
            "скажи громкость",
            "проверь громкость",
        ],
    },
    Tool {
        action: Action::Adjust(5),
        ru: "громче",
        en: "volume up",
        tip_ru: "Повысить на 5 процентных пунктов. От 80% нужно подтверждение",
        tip_en: "Raise by 5 percentage points. Levels of 80% or more require confirmation",
        aliases: &["сделай громче", "louder"],
    },
    Tool {
        action: Action::Adjust(-5),
        ru: "тише",
        en: "volume down",
        tip_ru: "Уменьшить на 5 процентных пунктов",
        tip_en: "Decrease by 5 percentage points",
        aliases: &["сделай тише", "quieter"],
    },
    Tool {
        action: Action::Mute(true),
        ru: "выключи звук",
        en: "mute",
        tip_ru: "Отключить звук без изменения уровня",
        tip_en: "Mute without changing volume",
        aliases: &["без звука"],
    },
    Tool {
        action: Action::Mute(false),
        ru: "включи звук",
        en: "unmute",
        tip_ru: "Включить звук на текущей громкости",
        tip_en: "Unmute at the current level",
        aliases: &[],
    },
    Tool {
        action: Action::Media(Media::Toggle),
        ru: "пауза",
        en: "play pause",
        tip_ru: "Переключить паузу или воспроизведение",
        tip_en: "Toggle play or pause",
        aliases: &[
            "pause",
            "продолжи музыку",
            "поставь на паузу",
            "resume music",
        ],
    },
    Tool {
        action: Action::Media(Media::Next),
        ru: "следующий трек",
        en: "next track",
        tip_ru: "Медиаклавиша следующего трека",
        tip_en: "Send next track media key",
        aliases: &["следующая песня"],
    },
    Tool {
        action: Action::Media(Media::Previous),
        ru: "предыдущий трек",
        en: "previous track",
        tip_ru: "Медиаклавиша предыдущего трека",
        tip_en: "Send previous track media key",
        aliases: &["предыдущая песня"],
    },
    Tool {
        action: Action::Media(Media::Stop),
        ru: "останови музыку",
        en: "stop music",
        tip_ru: "Остановить проигрывание",
        tip_en: "Send stop media key",
        aliases: &["stop playback"],
    },
    Tool {
        action: Action::Browser(Browser::Next),
        ru: "следующая вкладка",
        en: "next tab",
        tip_ru: "Браузер · Ctrl + Tab",
        tip_en: "Browser · Ctrl + Tab",
        aliases: &[],
    },
    Tool {
        action: Action::Browser(Browser::Previous),
        ru: "предыдущая вкладка",
        en: "previous tab",
        tip_ru: "Браузер · Ctrl + Shift + Tab",
        tip_en: "Browser · Ctrl + Shift + Tab",
        aliases: &[],
    },
    Tool {
        action: Action::Browser(Browser::New),
        ru: "новая вкладка",
        en: "new tab",
        tip_ru: "Браузер · Ctrl + T",
        tip_en: "Browser · Ctrl + T",
        aliases: &["открой новую вкладку", "open new tab"],
    },
    Tool {
        action: Action::Browser(Browser::First),
        ru: "первая вкладка",
        en: "first tab",
        tip_ru: "Браузер · Ctrl + 1",
        tip_en: "Browser · Ctrl + 1",
        aliases: &[],
    },
    Tool {
        action: Action::Browser(Browser::Last),
        ru: "последняя вкладка",
        en: "last tab",
        tip_ru: "Браузер · Ctrl + 9",
        tip_en: "Browser · Ctrl + 9",
        aliases: &[],
    },
    Tool {
        action: Action::Browser(Browser::Find),
        ru: "поиск на странице",
        en: "find on page",
        tip_ru: "Браузер · Ctrl + F",
        tip_en: "Browser · Ctrl + F",
        aliases: &[],
    },
    Tool {
        action: Action::Browser(Browser::Address),
        ru: "адресная строка",
        en: "address bar",
        tip_ru: "Браузер · Ctrl + L",
        tip_en: "Browser · Ctrl + L",
        aliases: &[],
    },
    Tool {
        action: Action::Browser(Browser::ZoomIn),
        ru: "увеличь масштаб",
        en: "zoom in",
        tip_ru: "Браузер · Ctrl + +",
        tip_en: "Browser · Ctrl + +",
        aliases: &[],
    },
    Tool {
        action: Action::Browser(Browser::ZoomOut),
        ru: "уменьши масштаб",
        en: "zoom out",
        tip_ru: "Браузер · Ctrl + −",
        tip_en: "Browser · Ctrl + −",
        aliases: &[],
    },
    Tool {
        action: Action::Browser(Browser::ResetZoom),
        ru: "сбрось масштаб",
        en: "reset zoom",
        tip_ru: "Браузер · Ctrl + 0",
        tip_en: "Browser · Ctrl + 0",
        aliases: &[],
    },
    Tool {
        action: Action::Scroll(-360),
        ru: "прокрути вниз",
        en: "scroll down",
        tip_ru: "Курсор должен быть над исходным окном",
        tip_en: "Keep the pointer over the original window",
        aliases: &["листай вниз"],
    },
    Tool {
        action: Action::Scroll(360),
        ru: "прокрути вверх",
        en: "scroll up",
        tip_ru: "Курсор должен быть над исходным окном",
        tip_en: "Keep the pointer over the original window",
        aliases: &["листай вверх"],
    },
];

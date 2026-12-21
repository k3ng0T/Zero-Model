#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Media {
    Toggle,
    Next,
    Previous,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Volume(u8),
    Mute(bool),
    Media(Media),
    App(String),
    Site(&'static str),
    Tab(bool),
    Scroll(i32),
}
impl Action {
    pub fn describe(&self) -> String {
        match self {
            Self::Volume(v) => format!("Громкость {v}%"),
            Self::Mute(v) => if *v {
                "Выключить звук"
            } else {
                "Включить звук"
            }
            .into(),
            Self::Media(Media::Next) => "Следующий трек".into(),
            Self::Media(Media::Previous) => "Предыдущий трек".into(),
            Self::Media(Media::Toggle) => "Пауза / воспроизведение".into(),
            Self::Site(url) => format!("Открыть {url}"),
            Self::App(name) => format!("Открыть {name}"),
            Self::Tab(next) => if *next {
                "Следующая вкладка"
            } else {
                "Предыдущая вкладка"
            }
            .into(),
            Self::Scroll(n) => if *n > 0 {
                "Прокрутить вверх"
            } else {
                "Прокрутить вниз"
            }
            .into(),
        }
    }
    pub fn needs_window(&self) -> bool {
        matches!(self, Self::Tab(_) | Self::Scroll(_))
    }
}
fn number(text: &str) -> Option<u8> {
    let value = text
        .trim_end_matches('%')
        .trim_end_matches(" процентов")
        .trim_end_matches(" процента")
        .trim_end_matches(" процент")
        .trim_end_matches(" percent")
        .trim();
    if let Ok(n) = value.parse::<u8>() {
        return (n <= 100).then_some(n);
    }
    let ru = [
        "ноль",
        "один",
        "два",
        "три",
        "четыре",
        "пять",
        "шесть",
        "семь",
        "восемь",
        "девять",
        "десять",
        "одиннадцать",
        "двенадцать",
        "тринадцать",
        "четырнадцать",
        "пятнадцать",
        "шестнадцать",
        "семнадцать",
        "восемнадцать",
        "девятнадцать",
    ];
    let tens = [
        "двадцать",
        "тридцать",
        "сорок",
        "пятьдесят",
        "шестьдесят",
        "семьдесят",
        "восемьдесят",
        "девяносто",
    ];
    if value == "сто" {
        return Some(100);
    }
    let digit = |word: &str| ru.iter().position(|s| *s == word).map(|v| v as u8);
    if let Some(n) = digit(value) {
        return Some(n);
    }
    let (a, b) = value.split_once(' ').unwrap_or((value, ""));
    let t = tens.iter().position(|s| *s == a)? as u8 + 2;
    let n = if b.is_empty() {
        0
    } else {
        digit(b).filter(|n| (1..10).contains(n))?
    };
    Some(t * 10 + n)
}
pub fn parse(text: &str) -> Option<Action> {
    let s = text.trim().to_lowercase();
    let s = s
        .trim_end_matches(['.', '!'])
        .trim_end_matches(" пожалуйста")
        .trim_end_matches(',')
        .trim();
    let s = s
        .strip_prefix("пожалуйста, ")
        .or_else(|| s.strip_prefix("please "))
        .unwrap_or(s);
    for prefix in [
        "громкость ",
        "поставь громкость ",
        "установи громкость ",
        "volume ",
        "set volume ",
    ] {
        if let Some(n) = s.strip_prefix(prefix) {
            return number(n.trim_start_matches("на ").trim_start_matches("to "))
                .map(Action::Volume);
        }
    }
    Some(match s {
        "выключи звук" | "без звука" | "mute" => Action::Mute(true),
        "включи звук" | "unmute" => Action::Mute(false),
        "пауза" | "продолжи музыку" | "play pause" | "pause" => {
            Action::Media(Media::Toggle)
        }
        "следующая песня" | "следующий трек" | "next track" => {
            Action::Media(Media::Next)
        }
        "предыдущая песня" | "предыдущий трек" | "previous track" => {
            Action::Media(Media::Previous)
        }
        "следующая вкладка" | "next tab" => Action::Tab(true),
        "предыдущая вкладка" | "previous tab" => Action::Tab(false),
        "прокрути вниз" | "scroll down" => Action::Scroll(-360),
        "прокрути вверх" | "scroll up" => Action::Scroll(360),
        _ => {
            let target = s
                .strip_prefix("открой ")
                .or_else(|| s.strip_prefix("запусти "))
                .or_else(|| s.strip_prefix("open "))?;
            match target {
                "youtube" | "ютуб" | "ютьюб" => Action::Site("https://www.youtube.com/"),
                "google" | "гугл" => Action::Site("https://www.google.com/"),
                "github" | "гитхаб" => Action::Site("https://github.com/"),
                "стим" | "steam" => Action::App("Steam".into()),
                "блокнот" | "notepad" => Action::App("Notepad".into()),
                "калькулятор" | "calculator" => Action::App("Calculator".into()),
                "телеграм" | "телеграмм" | "telegram" => {
                    Action::App("Telegram".into())
                }
                "дискорд" | "discord" => Action::App("Discord".into()),
                "фаерфокс" | "файрфокс" | "firefox" => {
                    Action::App("Firefox".into())
                }
                "хром" | "chrome" => Action::App("Google Chrome".into()),
                _ if !target.is_empty()
                    && target.len() < 80
                    && !target.contains(" и ")
                    && !target.contains(" and ")
                    && target
                        .chars()
                        .all(|c| c.is_alphanumeric() || " -_".contains(c)) =>
                {
                    Action::App(target.into())
                }
                _ => return None,
            }
        }
    })
}
/// Resolve the whole utterance before executing anything. Context-dependent
/// shortcuts are single commands only: a prior step might change their target.
pub fn plan(text: &str) -> Option<Vec<Action>> {
    let normalized = text
        .to_lowercase()
        .replace(" and then ", " и ")
        .replace(" and ", " и ")
        .replace(" затем ", " и ")
        .replace(" потом ", " и ");
    let actions = normalized
        .split(" и ")
        .map(|part| parse(part.trim().trim_end_matches(',')))
        .collect::<Option<Vec<_>>>()?;
    if actions.len() > 4 || (actions.len() > 1 && actions.iter().any(Action::needs_window)) {
        return None;
    }
    Some(actions)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entire_plan_must_match() {
        assert_eq!(
            plan("Открой Стим и поставь громкость тридцать пять."),
            Some(vec![Action::App("Steam".into()), Action::Volume(35)])
        );
        assert!(plan("открой стим и не меняй громкость").is_none());
        assert!(plan("открой стим и следующая вкладка").is_none());
        assert!(plan("mute and mute and mute and mute and mute").is_none());
    }
    #[test]
    fn exact() {
        assert_eq!(
            parse("Громкость тридцать пять процентов."),
            Some(Action::Volume(35))
        );
        assert_eq!(parse("set volume to 100%"), Some(Action::Volume(100)));
        assert_eq!(
            parse("Открой Стим, пожалуйста!"),
            Some(Action::App("Steam".into()))
        );
        for s in [
            "не открывай Steam",
            "объясни как открыть Steam",
            "печатай открой Steam",
            "открой ..\\file",
            "открой https://site.com",
            "громкость 110",
            "громкость тридцать нет двадцать",
            "открой стим и выключи звук",
        ] {
            assert_eq!(parse(s), None, "{s}")
        }
    }
}

mod catalog;
pub mod proposal;
pub use catalog::TOOLS;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Media {
    Toggle,
    Next,
    Previous,
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Browser {
    Next,
    Previous,
    New,
    First,
    Last,
    Address,
    Find,
    ZoomIn,
    ZoomOut,
    ResetZoom,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Folder {
    Downloads,
    Documents,
    Pictures,
    Desktop,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Volume(u8),
    ReadVolume,
    Adjust(i8),
    Mute(bool),
    Media(Media),
    App(&'static str),
    FindApp(String),
    Folder(Folder),
    Settings(&'static str),
    Site(&'static str),
    Browser(Browser),
    Scroll(i32),
}

impl Action {
    pub fn describe(&self) -> String {
        match self {
            Self::Volume(v) => format!("Громкость {v}%"),
            Self::FindApp(name) => format!("Открыть приложение «{name}»"),
            Self::Site(url) => format!("Открыть {url}"),
            Self::App(name) => format!("Открыть {name}"),
            _ => TOOLS
                .iter()
                .find(|t| t.action == *self)
                .map(|t| format!("{} · {}", t.ru, t.tip_ru))
                .unwrap_or_else(|| "Неизвестная команда".into()),
        }
    }
    pub fn group(&self) -> &'static str {
        match self {
            Self::Volume(_)
            | Self::ReadVolume
            | Self::Adjust(_)
            | Self::Mute(_)
            | Self::Media(_) => "Звук и музыка",
            Self::Browser(_) => "Браузер",
            Self::Scroll(_) => "Прокрутка",
            Self::App(_) | Self::FindApp(_) => "Программы",
            Self::Folder(_) | Self::Settings(_) => "Папки и Windows",
            Self::Site(_) => "Сайты",
        }
    }
    pub fn needs_window(&self) -> bool {
        matches!(self, Self::Browser(_) | Self::Scroll(_))
    }
    pub fn app_query(&self) -> Option<&str> {
        match self {
            Self::App("Calculator" | "Notepad" | "Paint" | "Explorer") => None,
            Self::App(name) => Some(name),
            Self::FindApp(name) => Some(name),
            _ => None,
        }
    }
    pub fn confirmation(&self) -> bool {
        matches!(
            self,
            Self::Volume(80..=100) | Self::Mute(false) | Self::FindApp(_)
        )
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
    let clean = value.replace('-', " ");
    let value = clean.as_str();
    let en = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    if matches!(value, "one hundred" | "a hundred" | "hundred") {
        return Some(100);
    }
    if let Some(n) = en.iter().position(|s| *s == value) {
        return Some(n as u8);
    }
    let (first, last) = value.split_once(' ').unwrap_or((value, ""));
    if let Some(n) = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ]
    .iter()
    .position(|s| *s == first)
    {
        let ones = if last.is_empty() {
            0
        } else {
            en.iter()
                .position(|s| *s == last)
                .filter(|n| (1..10).contains(n))?
        };
        return Some(((n + 2) * 10 + ones) as u8);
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
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let s = normalized.trim_end_matches(['.', '!', '?']).trim();
    let s = crate::voice::wake_prefix(s).unwrap_or_else(|| {
        ["кинни", "кини", "kinny", "kinney"]
            .iter()
            .find_map(|name| {
                let rest = s.strip_prefix(name)?;
                rest.starts_with([',', ' ', ':', '!', '.'])
                    .then(|| rest.trim_start_matches([',', ' ', ':', '!', '.']))
            })
            .unwrap_or(s)
    });
    let s = s
        .strip_prefix("пожалуйста, ")
        .or_else(|| s.strip_prefix("пожалуйста "))
        .or_else(|| s.strip_prefix("please "))
        .unwrap_or(s);
    let s = s
        .strip_suffix(" пожалуйста")
        .or_else(|| s.strip_suffix(" please"))
        .unwrap_or(s)
        .trim_end_matches(',');
    // Keep the entire object. Never execute a recognized prefix of a longer request.
    let rewritten;
    let s = if let Some(target) = [
        "открой мне ",
        "запусти мне ",
        "открой, пожалуйста, ",
        "запусти, пожалуйста, ",
    ]
    .iter()
    .find_map(|prefix| s.strip_prefix(prefix))
    {
        rewritten = format!("открой {target}");
        &rewritten
    } else {
        s
    };
    // Recognize fixed phrases such as "volume up" before consuming a numeric prefix.
    if let Some(tool) = TOOLS.iter().find(|tool| tool.matches(s)) {
        return Some(tool.action.clone());
    }
    for prefix in [
        "громкость ",
        "поставь громкость ",
        "установи громкость ",
        "сделай громкость ",
        "выстави громкость ",
        "поставь звук ",
        "установи звук ",
        "сделай звук ",
        "volume ",
        "set volume ",
    ] {
        if let Some(v) = s.strip_prefix(prefix) {
            return number(
                v.strip_prefix("на ")
                    .or_else(|| v.strip_prefix("to "))
                    .unwrap_or(v),
            )
            .map(Action::Volume);
        }
    }
    let target = s
        .strip_prefix("открой ")
        .or_else(|| s.strip_prefix("запусти "))
        .or_else(|| s.strip_prefix("open "))
        .or_else(|| s.strip_prefix("launch "))
        .or_else(|| s.strip_prefix("start "))?;
    if target.is_empty()
        || target.chars().count() > 80
        || !target.chars().any(char::is_alphanumeric)
        || target.starts_with('-')
        || target.split_whitespace().any(|w| {
            matches!(
                w,
                "и" | "and" | "then" | "потом" | "затем" | "не" | "not" | "или" | "or"
            )
        })
        || !target
            .chars()
            .all(|c| c.is_alphanumeric() || " -_+".contains(c))
    {
        return None;
    }
    Some(Action::FindApp(target.into()))
}
/// Resolve the whole utterance before executing anything. Context-dependent
/// shortcuts are single commands only: a prior step might change their target.
pub fn plan(text: &str) -> Option<Vec<Action>> {
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace(" и затем ", " и ")
        .replace(" и потом ", " и ")
        .replace(" and then ", " и ")
        .replace(" and ", " и ")
        .replace(" then ", " и ")
        .replace(" затем ", " и ")
        .replace(" потом ", " и ");
    let actions = normalized
        .split(" и ")
        .map(|part| parse(part.trim().trim_end_matches(',')))
        .collect::<Option<Vec<_>>>()?;
    valid_chain(&actions).then_some(actions)
}
fn valid_chain(actions: &[Action]) -> bool {
    (1..=4).contains(&actions.len())
        && (actions.len() == 1 || !actions.iter().any(Action::needs_window))
}
pub fn run(
    actions: &[Action],
    cancelled: impl Fn() -> bool,
    mut execute: impl FnMut(&Action) -> anyhow::Result<String>,
) -> anyhow::Result<String> {
    anyhow::ensure!(valid_chain(actions), "Недопустимая цепочка");
    let mut reports = Vec::new();
    for (i, action) in actions.iter().enumerate() {
        anyhow::ensure!(!cancelled(), "Отменено");
        match execute(action) {
            Ok(result) => reports.push(result),
            Err(err) => {
                reports.push(format!(
                    "Шаг {} «{}» остановлен. {err}",
                    i + 1,
                    action.describe()
                ));
                anyhow::bail!("{}", reports.join(" · "));
            }
        }
    }
    Ok(reports.join(" · "))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_round_trips_both_languages() {
        let mut seen = std::collections::HashSet::new();
        for tool in TOOLS {
            for phrase in [tool.ru, tool.en]
                .into_iter()
                .chain(tool.aliases.iter().copied())
            {
                assert!(seen.insert(phrase), "duplicate {phrase}");
                assert_eq!(plan(phrase), Some(vec![tool.action.clone()]), "{phrase}");
            }
            assert!(!tool.action.describe().contains("Неизвестная"));
            assert!(tool.contains(tool.ru));
        }
        assert_eq!(
            parse("set volume to ninety-nine percent"),
            Some(Action::Volume(99))
        );
        assert_eq!(parse("Открой YouTube."), parse("open youtube"));
        assert_eq!(parse("громкость сто"), Some(Action::Volume(100)));
        assert!(parse("set volume to twenty eleven").is_none());
        assert!(plan("mute and then new tab").is_none());
        assert!(plan("открой музыку и затем ничего не делай").is_none());
        assert_eq!(
            plan("Открой  Блокнот, и затем громкость 30.")
                .unwrap()
                .len(),
            2
        );
    }
    #[test]
    fn cancel_and_failure_stop_the_chain() {
        let actions = plan("громкость 20 и тише и пауза").unwrap();
        let count = std::cell::Cell::new(0);
        let result = run(
            &actions,
            || count.get() > 0,
            |a| {
                count.set(count.get() + 1);
                Ok(a.describe())
            },
        );
        assert!(result.is_err());
        assert_eq!(count.get(), 1);
        let mut seen = Vec::new();
        let err = run(
            &actions,
            || false,
            |a| {
                seen.push(a.clone());
                anyhow::ensure!(seen.len() < 2, "ошибка устройства");
                Ok(a.describe())
            },
        )
        .unwrap_err();
        assert_eq!(seen, actions[..2]);
        assert!(err.to_string().contains("Шаг 2"));
        assert!(run(
            &[Action::ReadVolume, Action::Scroll(360)],
            || false,
            |_| panic!()
        )
        .is_err());
    }
    #[test]
    fn addressed_voice_commands_keep_the_whole_request() {
        assert_eq!(
            plan("Кинни, открой мне калькулятор и сделай громкость на 35%."),
            Some(vec![Action::App("Calculator"), Action::Volume(35)])
        );
        assert_eq!(
            plan("Окей, Кинни! Открой, пожалуйста, YouTube."),
            Some(vec![Action::Site("https://www.youtube.com/")])
        );
        assert_eq!(
            plan("Kinny, please open calculator."),
            Some(vec![Action::App("Calculator")])
        );
        for text in [
            "Кинни, не открывай калькулятор",
            "Кинни, скажи как запустить Стим",
            "Кинни, открой мне Steam и не меняй звук",
            "Окей, Кинни, установи звук на 101%",
        ] {
            assert!(plan(text).is_none(), "{text}");
        }
    }

    #[test]
    fn entire_plan_must_match() {
        assert_eq!(
            plan("Открой Стим и поставь громкость тридцать пять."),
            Some(vec![Action::App("Steam"), Action::Volume(35)])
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
            Some(Action::App("Steam"))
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

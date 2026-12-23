use crate::{
    api::Api,
    audio::{self, RATE},
    config::{Settings, Speech},
};
use anyhow::{ensure, Result};
use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Instant,
};
use tokio::task::JoinHandle;

#[derive(Default)]
pub struct Voice {
    pub standby: bool,
    pub echo: audio::Echo,
    pub last_spoken: Option<(String, Instant)>,
    pub sampling_mic: Option<String>,
    pub duration: std::time::Duration,
    pub recognition_started: Option<Instant>,
    pub metrics: Option<std::time::Duration>,
    pub sample: Option<Arc<Vec<i16>>>,
    pub imported: Option<Arc<Vec<i16>>>,
    pub partial: String,
    pub worker: Option<JoinHandle<()>>,
    pub armed_until: Option<Instant>,
    pub armed_phrase: bool,
    pub mute_input: Arc<AtomicBool>,
    pub retry: Option<Arc<Vec<i16>>>,
    pub original: Option<String>,
}

impl Voice {
    pub fn echo_text(&self, text: &str, speaking: bool) -> bool {
        let Some((spoken, at)) = &self.last_spoken else {
            return false;
        };
        if !speaking && at.elapsed().as_secs() >= 5 {
            return false;
        }
        let clean = |s: &str| {
            s.split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
        };
        let heard = clean(text);
        if heard.is_empty() {
            return false;
        }
        let answer = clean(spoken);
        heard == answer
            || (heard.len() >= 3 && answer.windows(heard.len()).any(|part| part == heard))
    }

    pub fn stop_partial(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
        self.partial.clear();
    }
}

#[derive(Default)]
pub struct LiveBudget(std::collections::VecDeque<Instant>);

impl LiveBudget {
    // Reserve one request per minute for push-to-talk. No deferred sends.
    pub fn take(&mut self, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|t| now.duration_since(*t).as_secs() >= 60)
        {
            self.0.pop_front();
        }
        if self.0.len() >= 9 {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

#[derive(PartialEq, Debug)]
pub enum Turn {
    Stop,
    Ignore,
    Clarify,
    Ready,
}

/// Applies to final voice input only, before screen, local tools or chat.
pub fn turn(text: &str) -> Turn {
    let normalized = text.to_lowercase();
    let words = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let words = match words.as_slice() {
        ["окей" | "ок" | "ok" | "okay", "кинни" | "кини" | "kinny" | "kinney", rest @ ..]
        | ["кинни" | "кини" | "kinny" | "kinney", rest @ ..] => rest,
        all => all,
    };
    let phrase = words.join(" ");
    if matches!(
        phrase.as_str(),
        "стоп"
            | "остановись"
            | "отмена"
            | "хватит"
            | "stop"
            | "cancel"
            | "never mind"
            | "отмени"
            | "забудь"
            | "ничего не делай"
            | "отмени запрос"
    ) {
        return Turn::Stop;
    }
    if matches!(
        phrase.as_str(),
        "" | "э"
            | "эм"
            | "мм"
            | "м м"
            | "мг"
            | "ага"
            | "uh"
            | "um"
            | "hmm"
            | "музыка"
            | "аплодисменты"
            | "шум"
            | "спасибо за просмотр"
            | "продолжение следует"
            | "thanks for watching"
    ) {
        return Turn::Ignore;
    }
    let fragment = matches!(
        phrase.as_str(),
        "открой"
            | "запусти"
            | "громкость"
            | "поставь"
            | "сделай"
            | "установи"
            | "поставь громкость"
            | "установи громкость"
            | "сделай громкость"
            | "открой мне"
            | "open"
            | "launch"
            | "set volume"
            | "включи"
            | "выключи"
            | "подожди"
            | "стоп нет"
            | "нет"
            | "нет другой"
            | "the other one"
            | "второй"
            | "третий"
    );
    let correction = words.iter().enumerate().any(|(i, w)| {
        i > 0
            && matches!(
                *w,
                "нет"
                    | "точнее"
                    | "вернее"
                    | "отбой"
                    | "вместо"
                    | "передумал"
                    | "передумала"
                    | "instead"
                    | "rather"
                    | "scratch"
            )
    }) && (words.iter().any(|w| {
        w.bytes().any(|b| b.is_ascii_digit())
            || matches!(
                *w,
                "первый"
                    | "второй"
                    | "третий"
                    | "открой"
                    | "запусти"
                    | "громкость"
                    | "открыть"
                    | "включи"
                    | "выключи"
                    | "open"
                    | "launch"
                    | "volume"
                    | "second"
                    | "third"
            )
    }) || normalized.contains(", нет,")
        || normalized.contains("… нет,"));
    let incomplete = matches!(
        words.last(),
        Some(&("и" | "или" | "затем" | "потом" | "на" | "and" | "then" | "or" | "to"))
    );
    let ambiguous = matches!(
        words.first(),
        Some(
            &("открой"
                | "запусти"
                | "поставь"
                | "сделай"
                | "включи"
                | "выключи"
                | "open"
                | "launch"
                | "set")
        )
    ) && words.iter().any(|w| {
        matches!(
            *w,
            "или" | "or" | "не" | "not" | "этот" | "тот" | "это" | "другой" | "другую" | "other"
        )
    });
    if fragment
        || correction
        || incomplete
        || ambiguous
        || normalized.starts_with("нет,")
        || normalized.starts_with("no,")
    {
        Turn::Clarify
    } else {
        Turn::Ready
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Edit {
    Cleanup,
    Russian,
    English,
}
impl Edit {
    pub fn instruction(self) -> &'static str {
        match self {
            Self::Cleanup => {
                "Fix punctuation, spelling and capitalization only, keeping the original language."
            }
            Self::Russian => "Translate to Russian.",
            Self::English => "Translate to English.",
        }
    }
}

// Match whole words at the start only. Never search a conversation for a name in the middle.
pub fn wake_prefix(input: &str) -> Option<&str> {
    let sep = |c: char| c.is_whitespace() || ",.!?—:-".contains(c);
    let words = input.trim_start_matches(sep);
    let (first, rest) = words.split_once(sep)?;
    if !matches!(first.to_lowercase().as_str(), "окей" | "ок" | "ok" | "okay") {
        return None;
    }
    let rest = rest.trim_start_matches(sep);
    let (name, tail) = rest.split_once(sep).unwrap_or((rest, ""));
    matches!(
        name.to_lowercase().as_str(),
        "кинни" | "кини" | "kinny" | "kinney"
    )
    .then(|| tail.trim_start_matches(sep))
}

pub fn paragraphs(input: &str) -> String {
    let mut result = String::new();
    let key = |s: &str| {
        s.trim_matches(|c: char| ".,!?;:".contains(c))
            .to_lowercase()
    };
    for line in input.lines() {
        if !result.is_empty() {
            result.push('\n');
        }
        let mut words = line.split_whitespace();
        while let Some(word) = words.next() {
            // Look ahead without consuming a partial match. Only the explicit
            // formatting option calls this function, never the command parser.
            let mut rest = words.clone();
            let first = key(word);
            let second = rest.next().map(key).unwrap_or_default();
            let count = match (first.as_str(), second.as_str()) {
                ("новый", "абзац") | ("new", "paragraph") => 2,
                ("новая", "строка") | ("new", "line") => 1,
                ("в", "новом") if rest.next().map(key).as_deref() == Some("абзаце") => {
                    2
                }
                ("с", "нового") if rest.next().map(key).as_deref() == Some("абзаца") => {
                    2
                }
                ("на", "новой") if rest.next().map(key).as_deref() == Some("строке") => {
                    1
                }
                ("с", "новой") if rest.next().map(key).as_deref() == Some("строки") => {
                    1
                }
                _ => 0,
            };
            if count > 0 {
                words = rest;
                result.push_str(if count == 2 { "\n\n" } else { "\n" });
                continue;
            }
            if !result.is_empty() && !result.ends_with('\n') {
                result.push(' ');
            }
            result.push_str(word);
        }
    }
    if result.trim().is_empty() {
        input.to_owned()
    } else {
        result.trim().to_owned()
    }
}

// Select the quietest 100 ms near each boundary. Never overlap or drop PCM samples.
fn chunks(mut pcm: &[i16], speech: Speech) -> Vec<&[i16]> {
    // Fit the existing 90 s WAV budget, reducing Groq requests per long dictation.
    let limit = if speech == Speech::Groq {
        audio::LIMIT
    } else {
        RATE * 28
    };
    let mut out = Vec::new();
    while pcm.len() > limit {
        let start = limit - RATE * 6;
        let step = RATE / 10;
        let offset = pcm[start..limit]
            .chunks_exact(step)
            .enumerate()
            .min_by_key(|(_, block)| block.iter().map(|&x| i64::from(x).pow(2)).sum::<i64>())
            .map(|(i, _)| i * step + step / 2)
            .unwrap_or(0);
        let (head, tail) = pcm.split_at(start + offset);
        out.push(head);
        pcm = tail;
    }
    if !pcm.is_empty() {
        out.push(pcm);
    }
    out
}

pub async fn dictate(
    api: &Api,
    cfg: &Settings,
    pcm: &[i16],
    mut progress: impl FnMut(String),
) -> Result<String> {
    let parts = chunks(pcm, cfg.speech);
    let mut text = String::new();
    for part in parts.iter().filter(|p| audio::voiced(p)) {
        let piece = api.transcribe(cfg, part).await?;
        ensure!(
            text.len() + piece.len() <= 128_000,
            "Текст слишком длинный. Частичный результат в черновике."
        );
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&piece);
        if parts.len() > 1 {
            progress(text.clone());
        }
    }
    ensure!(!text.is_empty(), "Речь не обнаружена");
    Ok(if cfg.paragraphs {
        paragraphs(&text)
    } else {
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrections_and_fragments_do_not_launch_tasks() {
        for text in [
            "второй… нет, третий",
            "Открой Telegram, нет, Discord!",
            "громкость 35, нет 20",
            "Открой калькулятор и",
            "open Steam or Discord",
            "Открой этот",
            "Открой",
            "Нет, не надо",
        ] {
            assert_eq!(turn(text), Turn::Clarify, "{text}");
        }
        assert_eq!(turn("отмена!"), Turn::Stop);
        assert_eq!(turn("Окей, Кинни, стоп!"), Turn::Stop);
        assert_eq!(turn("Кинни, открой"), Turn::Clarify);
        assert_eq!(turn("Спасибо за просмотр!"), Turn::Ignore);
        for text in [
            "Скажи подробнее",
            "Почему нет звука?",
            "не открывай настройки, объясни как",
            "громкость 35 процентов",
        ] {
            assert_eq!(turn(text), Turn::Ready, "{text}");
        }
    }
    #[test]
    fn game_budget_is_rolling_and_never_enqueues_retries() {
        let mut budget = LiveBudget::default();
        let now = Instant::now();
        for _ in 0..9 {
            assert!(budget.take(now));
        }
        assert!(!budget.take(now + std::time::Duration::from_secs(59)));
        assert!(budget.take(now + std::time::Duration::from_secs(60)));
        assert_eq!(budget.0.len(), 1);
    }
    #[test]
    fn activation_and_paragraphs() {
        assert_eq!(
            wake_prefix("Окей, Кинни! Сколько времени?"),
            Some("Сколько времени?")
        );
        assert_eq!(wake_prefix("OK Kinny."), Some(""));
        assert_eq!(wake_prefix("мы сказали окей кинни"), None);
        assert_eq!(wake_prefix("ok kinnyish"), None);
        assert_eq!(
            paragraphs("Начало. Новый абзац, Открой Steam new line 123"),
            "Начало.\n\nОткрой Steam\n123"
        );
    }
    #[test]
    fn paragraph_variants_keep_non_markers_and_commands_literal() {
        assert_eq!(
            paragraphs(
                "Синий карандаш. В новом абзаце напиши 42. С новой строки Открой калькулятор"
            ),
            "Синий карандаш.\n\nнапиши 42.\nОткрой калькулятор"
        );
        assert_eq!(
            paragraphs("А на новой строке Б с нового абзаца В"),
            "А\nБ\n\nВ"
        );
        let literal = "В новом доме с новой дверью на новой улице с нового года";
        assert_eq!(paragraphs(literal), literal);
    }
    #[test]
    fn split_at_silence_preserves_pcm() {
        let mut pcm = vec![800; RATE * 70];
        pcm[RATE * 24..RATE * 25].fill(0);
        let parts = chunks(&pcm, Speech::Whisper);
        assert!((RATE * 24..RATE * 25).contains(&parts[0].len()));
        assert!(parts.iter().all(|p| p.len() <= RATE * 28));
        assert_eq!(parts.concat(), pcm);
    }
    #[test]
    fn groq_reduces_requests_without_losing_samples() {
        let pcm = vec![700; audio::DICTATION_LIMIT];
        assert_eq!(chunks(&pcm[..audio::LIMIT], Speech::Groq).len(), 1);
        let parts = chunks(&pcm, Speech::Groq);
        assert!((7..=8).contains(&parts.len()));
        assert!(parts
            .iter()
            .all(|part| !part.is_empty() && part.len() <= audio::LIMIT));
        assert_eq!(parts.iter().map(|p| p.len()).sum::<usize>(), pcm.len());
        for speech in [Speech::Ollama, Speech::OpenRouter, Speech::Whisper] {
            assert_eq!(chunks(&pcm[..RATE * 29], speech).len(), 2);
        }
    }
}

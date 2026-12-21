use crate::{
    api::Api,
    audio::{self, RATE},
    config::Settings,
};
use anyhow::{ensure, Result};
use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Instant,
};
use tokio::task::JoinHandle;

#[derive(Default)]
pub struct Voice {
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
    pub fn stop_partial(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
        self.partial.clear();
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
        let mut words = line.split_whitespace().peekable();
        while let Some(word) = words.next() {
            if let Some(second) = words.peek() {
                let count = match (key(word).as_str(), key(second).as_str()) {
                    ("новый", "абзац") | ("new", "paragraph") => 2,
                    ("новая", "строка") | ("new", "line") => 1,
                    _ => 0,
                };
                if count > 0 {
                    words.next();
                    for _ in 0..count {
                        result.push('\n');
                    }
                    continue;
                }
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
fn chunks(mut pcm: &[i16]) -> Vec<&[i16]> {
    let mut out = Vec::new();
    while pcm.len() > RATE * 28 {
        let start = RATE * 22;
        let step = RATE / 10;
        let offset = pcm[start..RATE * 28]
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
    let parts = chunks(pcm);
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
    fn split_at_silence_preserves_pcm() {
        let mut pcm = vec![800; RATE * 70];
        pcm[RATE * 24..RATE * 25].fill(0);
        let parts = chunks(&pcm);
        assert!((RATE * 24..RATE * 25).contains(&parts[0].len()));
        assert!(parts.iter().all(|p| p.len() <= RATE * 28));
        assert_eq!(parts.concat(), pcm);
    }
}

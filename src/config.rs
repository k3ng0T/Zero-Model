use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{env, fs, path::PathBuf};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::Security::Credentials::*,
};

pub const GROQ_STT: &str = "whisper-large-v3-turbo";
pub const GROQ_CHAT: &str = "openai/gpt-oss-120b";
pub const GROQ_FAST: &str = "openai/gpt-oss-20b";
pub const GROQ_VISION: &str = "qwen/qwen3.8-27b";
pub const ROUTER_FREE: &str = "openai/gpt-oss-120b:free";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Speech {
    OpenAI,
    Gemini,
    Local,
    Groq,
    OpenRouter,
    Whisper,
    Ollama,
}
impl Speech {
    pub fn local(self) -> bool {
        matches!(self, Self::Whisper | Self::Ollama | Self::Local)
    }
    pub fn check_key(self) -> Result<()> {
        let service = match self {
            Self::Groq => Service::Groq,
            Self::OpenRouter => Service::OpenRouter,
            Self::OpenAI => Service::OpenAI,
            Self::Gemini => Service::Gemini,
            Self::Whisper | Self::Ollama | Self::Local => return Ok(()),
        };
        service.read().map(drop)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Chat {
    OpenAI,
    Gemini,
    Anthropic,
    Qwen,
    Kimi,
    Vercel,
    Off,
    Groq,
    OpenRouter,
    Ollama,
    Local,
}

impl Chat {
    pub const OPTIONS: [(Self, &'static str); 10] = [
        (Self::Groq, "Groq"),
        (Self::OpenRouter, "OpenRouter"),
        (Self::Ollama, "Ollama"),
        (Self::Local, "Local / LM Studio / vLLM"),
        (Self::OpenAI, "OpenAI Responses · эксперимент"),
        (Self::Gemini, "Gemini · эксперимент"),
        (Self::Anthropic, "Claude · эксперимент"),
        (Self::Qwen, "Qwen · эксперимент"),
        (Self::Kimi, "Kimi · эксперимент"),
        (Self::Vercel, "Vercel AI Gateway · эксперимент"),
    ];
    pub fn cloud(self) -> bool {
        !matches!(self, Self::Off | Self::Ollama | Self::Local)
    }
    pub fn service(self) -> Option<Service> {
        Some(match self {
            Self::Groq => Service::Groq,
            Self::OpenRouter => Service::OpenRouter,
            Self::OpenAI => Service::OpenAI,
            Self::Gemini => Service::Gemini,
            Self::Anthropic => Service::Anthropic,
            Self::Qwen => Service::Qwen,
            Self::Kimi => Service::Kimi,
            Self::Vercel => Service::Vercel,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Power {
    Balance,
    Economy,
    Game,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub economy: bool,
    pub local_api_stt: String,
    pub openai_stt: String,
    pub gemini_stt: String,
    pub openai_chat: String,
    pub gemini_chat: String,
    pub anthropic_chat: String,
    pub qwen_chat: String,
    pub kimi_chat: String,
    pub vercel_chat: String,
    pub live_minutes: u16,
    pub live_turns: u16,
    pub direct: crate::realtime::Profile,
    pub speech: Speech,
    pub chat: Chat,
    /// Off inherits the chat endpoint and model. Choosing a provider is explicit.
    pub vision_provider: Chat,
    pub vision_model: String,
    pub groq_stt: String,
    pub router_stt: String,
    pub local_stt: String,
    pub whisper_managed: bool,
    pub whisper_cpu: bool,
    pub ollama_stt: String,
    pub partials: bool,
    pub wake: bool,
    pub noisy_room: bool,
    pub speaker_mode: bool,
    pub duplex: bool,
    pub game_audio: bool,
    pub pause_ms: u16,
    pub paragraphs: bool,
    pub groq_chat: String,
    pub router_chat: String,
    pub ollama: String,
    pub local_chat: String,
    pub whisper_port: u16,
    pub ollama_port: u16,
    pub local_port: u16,
    pub language: String,
    pub english: bool,
    pub detailed_answers: bool,
    pub dictionary: String,
    pub microphone: String,
    pub preview: bool,
    pub tts: bool,
    pub tts_language: String,
    pub tts_rate: i32,
    pub tts_volume: u16,
    pub offline: bool,
    pub dictate_key: char,
    pub assistant_key: char,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            economy: false,
            local_api_stt: "whisper-1".into(),
            openai_stt: "gpt-transcribe".into(),
            gemini_stt: "gemini-2.5-flash".into(),
            openai_chat: "gpt-4.1-mini".into(),
            gemini_chat: "gemini-2.5-flash".into(),
            anthropic_chat: "claude-sonnet-4-6".into(),
            qwen_chat: "qwen3-vl-plus".into(),
            kimi_chat: "kimi-k2.5".into(),
            vercel_chat: "openai/gpt-4.1-mini".into(),
            live_minutes: 30,
            live_turns: 60,
            direct: Default::default(),
            speech: Speech::Groq,
            chat: Chat::Off,
            vision_provider: Chat::Off,
            vision_model: String::new(),
            groq_stt: GROQ_STT.into(),
            router_stt: "openai/whisper-1".into(),
            local_stt: "whisper-1".into(),
            whisper_managed: false,
            whisper_cpu: false,
            ollama_stt: "gemma4:e4b".into(),
            partials: false,
            wake: false,
            noisy_room: false,
            speaker_mode: false,
            duplex: false,
            game_audio: true,
            pause_ms: 500,
            paragraphs: false,
            groq_chat: GROQ_CHAT.into(),
            router_chat: ROUTER_FREE.into(),
            ollama: "gemma4:e4b".into(),
            local_chat: "local-model".into(),
            whisper_port: 8081,
            ollama_port: 11434,
            local_port: 1234,
            language: "ru".into(),
            english: false,
            detailed_answers: false,
            dictionary: String::new(),
            microphone: String::new(),
            preview: true,
            tts: false,
            tts_language: String::new(),
            tts_rate: 0,
            tts_volume: 90,
            offline: false,
            dictate_key: 'M',
            assistant_key: 'K',
        }
    }
}
impl Settings {
    pub fn power(&self) -> Power {
        if self.economy {
            Power::Economy
        } else if self.game_audio {
            Power::Game
        } else {
            Power::Balance
        }
    }
    pub fn set_power(&mut self, profile: Power) {
        self.game_audio = profile != Power::Balance;
        self.economy = profile == Power::Economy;
    }
    pub fn check_image(&self) -> Result<()> {
        self.check_chat()?;
        let model = self.chat_model().trim().to_ascii_lowercase();
        ensure!(
            !model.contains("gpt-oss-")
                && !model.contains("whisper")
                && !model.contains("transcribe")
                && !model.contains("embedding")
                && !model.contains("llama-3.1-8b-instant")
                && !model.contains("llama-3.3-70b-versatile"),
            "У модели нет входа для изображений. Выберите отдельную модель для экрана."
        );
        Ok(())
    }
    /// Only applied on explicit selection. Connecting a screen is a separate action.
    pub fn use_groq(&mut self) {
        self.direct.provider = crate::realtime::Provider::Off;
        self.set_power(Power::Game);
        self.offline = false;
        self.speech = Speech::Groq;
        self.groq_stt = GROQ_STT.into();
        self.wake = false;
        self.partials = false;
        self.chat = Chat::Groq;
        self.groq_chat = GROQ_CHAT.into();
        self.vision_provider = Chat::Groq;
        self.vision_model = GROQ_VISION.into();
    }

    pub fn uses_groq(&self) -> bool {
        self.speech == Speech::Groq || self.chat == Chat::Groq || self.vision_provider == Chat::Groq
    }

    pub fn missing_groq_models(&self, available: &[String]) -> Vec<&str> {
        [
            (self.speech == Speech::Groq, self.groq_stt.as_str()),
            (self.chat == Chat::Groq, self.groq_chat.as_str()),
            (
                self.vision_provider == Chat::Groq,
                self.vision_model.as_str(),
            ),
        ]
        .into_iter()
        .filter_map(|(enabled, model)| enabled.then_some(model.trim()))
        .filter(|model| !available.iter().any(|id| id == model))
        .collect()
    }

    pub fn for_screen(&self) -> Self {
        let mut profile = self.clone();
        if self.vision_provider != Chat::Off {
            profile.chat = self.vision_provider;
            *profile.model_mut() = self.vision_model.trim().to_owned();
        }
        profile
    }
    pub fn model_mut(&mut self) -> &mut String {
        match self.chat {
            Chat::OpenAI => &mut self.openai_chat,
            Chat::Gemini => &mut self.gemini_chat,
            Chat::Anthropic => &mut self.anthropic_chat,
            Chat::Qwen => &mut self.qwen_chat,
            Chat::Kimi => &mut self.kimi_chat,
            Chat::Vercel => &mut self.vercel_chat,
            Chat::Groq => &mut self.groq_chat,
            Chat::OpenRouter => &mut self.router_chat,
            Chat::Local => &mut self.local_chat,
            Chat::Ollama => &mut self.ollama,
            Chat::Off => unreachable!("model editor requires an active provider"),
        }
    }
    pub fn speech_model(&self) -> &str {
        match self.speech {
            Speech::OpenAI => &self.openai_stt,
            Speech::Gemini => &self.gemini_stt,
            Speech::Local => &self.local_api_stt,
            Speech::Groq => &self.groq_stt,
            Speech::OpenRouter => &self.router_stt,
            Speech::Whisper if self.whisper_managed => crate::whisper::MODEL,
            Speech::Whisper => &self.local_stt,
            Speech::Ollama => &self.ollama_stt,
        }
    }
    pub fn chat_model(&self) -> &str {
        match self.chat {
            Chat::OpenAI => &self.openai_chat,
            Chat::Gemini => &self.gemini_chat,
            Chat::Anthropic => &self.anthropic_chat,
            Chat::Qwen => &self.qwen_chat,
            Chat::Kimi => &self.kimi_chat,
            Chat::Vercel => &self.vercel_chat,
            Chat::Groq => &self.groq_chat,
            Chat::OpenRouter => &self.router_chat,
            Chat::Ollama => &self.ollama,
            Chat::Local => &self.local_chat,
            Chat::Off => "",
        }
    }
    pub fn check_speech(&self) -> Result<()> {
        ensure!(
            (300..=1500).contains(&self.pause_ms),
            "Пауза Live должна быть от 300 до 1500 мс"
        );
        ensure!(
            !self.offline || self.speech.local(),
            "Облачное распознавание отключено"
        );
        ensure!(
            !self.speech_model().trim().is_empty(),
            "Укажите модель речи"
        );
        ensure!(
            self.speech != Speech::Ollama || !self.ollama_stt.to_lowercase().contains("cloud"),
            "Для распознавания в Ollama выберите локальную аудиомодель"
        );
        ensure!(
            !self.wake || self.speech.local(),
            "Для голосовой активации нужен локальный распознаватель"
        );
        Ok(())
    }
    pub fn check_chat(&self) -> Result<()> {
        ensure!(
            self.chat != Chat::Off,
            "Чат выключен. Выберите модель в настройках или используйте локальные команды."
        );
        ensure!(!self.offline || !self.chat.cloud(), "Облачный чат отключён");
        ensure!(!self.chat_model().trim().is_empty(), "Укажите модель чата");
        if self.chat == Chat::Qwen {
            self.direct.qwen_host()?;
        }
        if self.offline && self.chat == Chat::Ollama {
            ensure!(
                !self.ollama.to_lowercase().contains("cloud"),
                "Выберите локальную модель Ollama"
            )
        }
        Ok(())
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=180).contains(&self.live_minutes) && (1..=300).contains(&self.live_turns),
            "Проверьте лимиты Live"
        );
        self.check_speech()?;
        ensure!(
            matches!(self.tts_language.as_str(), "" | "ru" | "en")
                && (-10..=10).contains(&self.tts_rate)
                && self.tts_volume <= 100,
            "Проверьте параметры озвучивания"
        );
        if self.chat != Chat::Off {
            self.check_chat()?
        }
        if self.vision_provider != Chat::Off {
            self.for_screen()
                .check_chat()
                .context("Проверьте модель для экрана")?;
        }
        ensure!(
            matches!(self.language.as_str(), "" | "ru" | "en"),
            "Выберите язык речи"
        );
        ensure!(
            self.dictate_key.is_ascii_uppercase()
                && self.assistant_key.is_ascii_uppercase()
                && self.dictate_key != self.assistant_key,
            "Нужны разные клавиши A–Z"
        );
        ensure!(
            self.whisper_port > 0 && self.local_port > 0 && self.ollama_port > 0,
            "Порт не может быть 0"
        );
        Ok(())
    }
    fn path() -> Result<PathBuf> {
        Ok(
            PathBuf::from(env::var_os("LOCALAPPDATA").context("Нет LOCALAPPDATA")?)
                .join("ZeroModel/settings.json"),
        )
    }
    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let s: Self = serde_json::from_slice(&fs::read(path)?)?;
        s.validate()?;
        Ok(s)
    }
    pub fn save(&self) -> Result<()> {
        self.validate()?;
        let path = Self::path()?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum Service {
    Kimi,
    Vercel,
    Anthropic,
    OpenAI,
    Gemini,
    Qwen,
    Groq,
    OpenRouter,
}
impl Service {
    fn target(self) -> HSTRING {
        HSTRING::from(format!("ZeroModel/{}", self.env_name()))
    }
    fn env_name(self) -> &'static str {
        match self {
            Self::Kimi => "MOONSHOT_API_KEY",
            Self::Vercel => "AI_GATEWAY_API_KEY",
            Self::Anthropic => "ANTHROPIC_API_KEY",
            Self::OpenAI => "OPENAI_API_KEY",
            Self::Gemini => "GEMINI_API_KEY",
            Self::Qwen => "DASHSCOPE_API_KEY",
            Self::Groq => "GROQ_API_KEY",
            Self::OpenRouter => "OPENROUTER_API_KEY",
        }
    }
    pub fn read(self) -> Result<String> {
        let mut ptr = std::ptr::null_mut();
        unsafe {
            if CredReadW(&self.target(), CRED_TYPE_GENERIC, 0, &mut ptr).is_ok() {
                let entry = &*ptr;
                let key = if entry.CredentialBlobSize == 0 {
                    None
                } else {
                    String::from_utf8(
                        std::slice::from_raw_parts(
                            entry.CredentialBlob,
                            entry.CredentialBlobSize as usize,
                        )
                        .to_vec(),
                    )
                    .ok()
                };
                CredFree(ptr.cast());
                if let Some(key) = key {
                    return Ok(key);
                }
            }
        }
        env::var(self.env_name())
            .ok()
            .filter(|k| !k.trim().is_empty())
            .with_context(|| {
                format!(
                    "Добавьте ключ в «Настройки → Ключи API» или задайте переменную {}.",
                    self.env_name()
                )
            })
    }
    pub fn write(self, key: &str) -> Result<()> {
        let name = self.target();
        let mut bytes = key.trim().as_bytes().to_vec();
        ensure!(
            !bytes.is_empty() && bytes.len() <= 2400,
            "Проверьте длину ключа"
        );
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_ptr().cast_mut()),
            CredentialBlob: bytes.as_mut_ptr(),
            CredentialBlobSize: bytes.len() as u32,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&entry, 0)? };
        Ok(())
    }
    pub fn delete(self) -> Result<()> {
        unsafe { CredDeleteW(&self.target(), CRED_TYPE_GENERIC, 0)? };
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groq_profile_replaces_local_inference_only_on_request() {
        let mut s = Settings {
            speech: Speech::Whisper,
            whisper_managed: true,
            offline: true,
            chat: Chat::Ollama,
            ollama: "local-custom".into(),
            wake: true,
            partials: true,
            preview: false,
            microphone: "Realtek".into(),
            groq_chat: "old-id".into(),
            groq_stt: "old-stt".into(),
            ..Default::default()
        };
        assert!(!s.uses_groq());
        s.use_groq();
        let s: Settings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        s.validate().unwrap();
        assert!(s.uses_groq() && !s.offline && !s.partials && !s.wake);
        assert_eq!(s.speech, Speech::Groq);
        assert_eq!(s.speech_model(), GROQ_STT);
        assert_eq!(s.chat, Chat::Groq);
        assert_eq!(s.chat_model(), GROQ_CHAT);
        assert_eq!(s.for_screen().chat, Chat::Groq);
        assert_eq!(s.for_screen().chat_model(), GROQ_VISION);
        assert!(s.whisper_managed && !s.preview);
        assert_eq!(s.ollama, "local-custom");
        assert_eq!(s.microphone, "Realtek");
    }

    #[test]
    fn groq_catalog_only_checks_selected_services() {
        let mut s = Settings::default();
        s.use_groq();
        assert_eq!(
            s.missing_groq_models(&[GROQ_CHAT.into()]),
            [GROQ_STT, GROQ_VISION]
        );
        s.speech = Speech::Whisper;
        s.vision_provider = Chat::Off;
        assert!(s.missing_groq_models(&[GROQ_CHAT.into()]).is_empty());
    }

    #[test]
    fn live_defaults_are_compatible_and_pause_is_bounded() {
        let mut s: Settings =
            serde_json::from_str(r#"{"speech":"Whisper","speaker_mode":true}"#).unwrap();
        assert!(s.game_audio && !s.duplex && !s.wake && s.pause_ms == 500);
        assert_eq!((s.live_minutes, s.live_turns), (30, 60));
        assert_eq!(s.direct.provider, crate::realtime::Provider::Off);
        for (minutes, turns) in [(0, 1), (181, 1), (1, 0), (1, 301)] {
            let invalid = Settings {
                live_minutes: minutes,
                live_turns: turns,
                ..s.clone()
            };
            assert!(invalid.validate().is_err());
        }
        for pause in [0, 299, 1501] {
            s.pause_ms = pause;
            assert!(s.check_speech().is_err());
        }
        s.pause_ms = 800;
        s.game_audio = false;
        s.use_groq();
        assert!(s.game_audio && !s.partials && !s.wake && s.pause_ms == 800);
        assert!(s.validate().is_ok());
    }
    #[test]
    fn all_adapters_obey_local_only_and_power_migration() {
        let mut s = Settings {
            offline: true,
            speech: Speech::Whisper,
            ..Default::default()
        };
        s.direct.workspace = "demo".into();
        for (kind, _) in Chat::OPTIONS {
            s.chat = kind;
            assert_eq!(s.check_chat().is_err(), kind.cloud());
            assert_eq!(kind.service().is_some(), kind.cloud());
        }
        s.offline = false;
        s.chat = Chat::Groq;
        assert!(s.check_chat().is_ok() && s.check_image().is_err());
        s.vision_provider = Chat::Groq;
        s.vision_model = GROQ_VISION.into();
        assert!(s.for_screen().check_image().is_ok());
        for (p, secs) in [
            (Power::Game, 30),
            (Power::Economy, 10),
            (Power::Balance, 180),
        ] {
            s.set_power(p);
            assert_eq!(s.power(), p);
            assert_eq!(crate::whisper::idle(p).as_secs(), secs);
            assert_eq!(s.groq_chat, GROQ_CHAT);
            assert_eq!(s.speech, Speech::Whisper);
        }
        let old: Settings = serde_json::from_str(r#"{"game_audio":false}"#).unwrap();
        assert_eq!(old.power(), Power::Balance);
    }
    #[test]
    fn offline_cannot_select_cloud() {
        let mut s = Settings {
            offline: true,
            ..Default::default()
        };
        assert!(s.validate().is_err());
        s.speech = Speech::Whisper;
        assert!(s.validate().is_ok());
        s.chat = Chat::Groq;
        assert!(s.check_chat().is_err());
        s.chat = Chat::Ollama;
        assert!(s.check_chat().is_ok());
    }
    #[test]
    fn external_whisper_profiles_keep_their_port_and_model() {
        let mut s: Settings = serde_json::from_str(
            r#"{"speech":"Whisper","local_stt":"my-model","whisper_port":9444}"#,
        )
        .unwrap();
        assert!(!s.whisper_managed);
        assert_eq!(s.speech_model(), "my-model");
        s.whisper_managed = true;
        assert_eq!(s.speech_model(), crate::whisper::MODEL);
        assert_eq!(s.whisper_port, 9444);
        assert_eq!(s.local_stt, "my-model");
    }
    #[test]
    fn config_roundtrip() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(!s.detailed_answers);
        assert!(s.validate().is_ok());
        assert!(!serde_json::to_string(&s).unwrap().contains("API_KEY"));
    }
}

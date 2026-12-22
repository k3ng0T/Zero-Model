//! Bounded, in-memory counters. No command, window, key, user or model names.
use crate::config::{Power, Settings};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::FILETIME,
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

const CAP: usize = 256;
#[derive(Default)]
pub struct Series(VecDeque<u64>);
impl Series {
    pub fn add(&mut self, d: Duration) {
        if self.0.len() == CAP {
            self.0.pop_front();
        }
        self.0.push_back(d.as_millis() as u64)
    }
    pub fn percentiles(&self) -> (usize, Option<u64>, Option<u64>) {
        let mut values = self.0.iter().copied().collect::<Vec<_>>();
        values.sort_unstable();
        let n = values.len();
        let at = |p: usize| values.get((n * p).div_ceil(100).saturating_sub(1)).copied();
        (n, at(50), at(95))
    }
    fn summary(&self) -> Value {
        let (n, p50, p95) = self.percentiles();
        json!({"n":n,"p50_ms":p50,"p95_ms":p95})
    }
}

#[derive(Default)]
pub struct Metrics {
    pub total: Series,
    pub first: Series,
    pub speech: Series,
    age: Series,
    prepare: Series,
    vision: Series,
    pub cancelled: u64,
    pub errors: u64,
    pub first_seen: bool,
    frames: u64,
    bytes: u64,
    pub sample: Option<Sample>,
    pub cpu: Option<f64>,
    pub open: bool,
}

pub struct Sample {
    at: Instant,
    cpu_ticks: u64,
    pub private: u64,
    pub working: u64,
}
impl Sample {
    fn read() -> Result<Self> {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        let len = std::mem::size_of_val(&memory) as u32;
        memory.cb = len;
        // The EX structure extends PROCESS_MEMORY_COUNTERS and includes PrivateUsage.
        unsafe {
            let process = GetCurrentProcess();
            K32GetProcessMemoryInfo(process, std::ptr::from_mut(&mut memory).cast(), len).ok()?;
            GetProcessTimes(
                process,
                &mut FILETIME::default(),
                &mut FILETIME::default(),
                &mut kernel,
                &mut user,
            )?;
        }
        Ok(Self {
            at: Instant::now(),
            cpu_ticks: ticks(kernel) + ticks(user),
            private: memory.PrivateUsage as u64,
            working: memory.WorkingSetSize as u64,
        })
    }
}
impl Metrics {
    pub fn sample(&mut self) -> Result<()> {
        let next = Sample::read()?;
        let cores = std::thread::available_parallelism().map_or(1, usize::from) as f64;
        self.cpu = self.sample.as_ref().and_then(|old| {
            let seconds = next.at.duration_since(old.at).as_secs_f64();
            (seconds >= 1.).then(|| {
                ((next.cpu_ticks.saturating_sub(old.cpu_ticks) as f64 / 1000.) / (cores * seconds))
                    .round()
                    / 100.
            })
        });
        self.sample = Some(next);
        Ok(())
    }
    pub fn image(&mut self, age: Duration, prep: Duration, reply: Duration, bytes: usize) {
        self.frames += 1;
        self.bytes += bytes as u64;
        self.age.add(age);
        self.prepare.add(prep);
        self.vision.add(reply);
    }
    pub fn report(&self, profile: Power) -> Value {
        json!({"schema":1,"version":env!("CARGO_PKG_VERSION"),"profile":profile,
        "total":self.total.summary(),"first_text":self.first.summary(),"speech":self.speech.summary(),
        "image_age":self.age.summary(),"image_prepare":self.prepare.summary(),"vision":self.vision.summary(),
        "frames":self.frames,"jpeg_bytes":self.bytes,"cancelled":self.cancelled,"errors":self.errors,
        "private_bytes":self.sample.as_ref().map(|s|s.private),
        "working_set_bytes":self.sample.as_ref().map(|s|s.working),"cpu_percent":self.cpu})
    }
    pub fn export(&self, profile: Power) -> Result<PathBuf> {
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Нет LOCALAPPDATA")?)
            .join("ZeroModel")
            .join("metrics");
        std::fs::create_dir_all(&dir)?;
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis();
        let path = dir.join(format!("metrics-{id}.json"));
        let file = std::fs::File::create_new(&path)?;
        serde_json::to_writer_pretty(file, &self.report(profile))?;
        Ok(path)
    }
}
pub fn doctor(s: &Settings) -> Value {
    let screen = s.for_screen();
    json!({"version":env!("CARGO_PKG_VERSION"),"offline":s.offline,"profile":s.power(),
        "speech":s.speech,"chat":s.chat,"vision":screen.chat,"direct":s.direct.provider,
        "speech_configured":s.check_speech().is_ok(),"chat_configured":s.check_chat().is_ok(),
        "image_configured":screen.check_image().is_ok(),"network_tested":false})
}
pub fn compare(base: &str, candidate: &str) -> Result<Value> {
    fn read(path: &str) -> Result<Value> {
        use std::io::Read;
        let mut data = vec![];
        std::fs::File::open(path)?
            .take(65537)
            .read_to_end(&mut data)?;
        anyhow::ensure!(data.len() <= 65536, "Слишком большой отчёт");
        Ok(serde_json::from_slice(&data)?)
    }
    compare_reports(&read(base)?, &read(candidate)?)
}
fn compare_reports(base: &Value, candidate: &Value) -> Result<Value> {
    anyhow::ensure!(
        base["schema"] == 1
            && candidate["schema"] == 1
            && base["profile"] == candidate["profile"]
            && matches!(
                base["profile"].as_str(),
                Some("Game" | "Balance" | "Economy")
            ),
        "Разные профили или версия отчёта"
    );
    let mut out = json!({"verdict":"manual_review_required"});
    for name in [
        "total",
        "first_text",
        "speech",
        "image_age",
        "image_prepare",
        "vision",
    ] {
        let a = &base[name];
        let b = &candidate[name];
        if a["n"].as_u64().unwrap_or(0) < 100 || b["n"].as_u64().unwrap_or(0) < 100 {
            continue;
        }
        if let (Some(old), Some(new)) = (a["p95_ms"].as_u64(), b["p95_ms"].as_u64()) {
            if old > 0 {
                out[name] = json!({"baseline_p95_ms":old,"candidate_p95_ms":new,"change_percent":((new as f64/old as f64-1.)*1000.).round()/10.})
            }
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_are_bounded_and_exclude_user_content() {
        let mut metrics = Metrics::default();
        let s = Settings {
            microphone: "private".into(),
            groq_chat: "private".into(),
            dictionary: "private".into(),
            ..Default::default()
        };
        assert!(!doctor(&s).to_string().contains("private"));
        assert!(metrics.report(s.power())["first_text"]["p95_ms"].is_null());
        for n in 1..=100 {
            metrics.total.add(Duration::from_millis(n));
        }
        assert_eq!(metrics.total.percentiles(), (100, Some(50), Some(95)));
        for _ in 0..7200 {
            metrics.total.add(Duration::from_millis(3));
            metrics.image(Duration::ZERO, Duration::ZERO, Duration::ZERO, 42)
        }
        let report = metrics.report(s.power());
        assert_eq!(report["total"]["n"], 256);
        assert_eq!(report["total"]["p95_ms"], 3);
        assert_eq!(report["jpeg_bytes"], 302400);
        assert!(!report.to_string().contains("private\""));
        assert!(report.to_string().len() < 1024);
    }
    #[test]
    fn comparisons_skip_small_samples_and_mixed_profiles() {
        let a = json!({"schema":1,"profile":"Game","total":{"n":100,"p95_ms":200}});
        let mut b = a.clone();
        b["total"]["p95_ms"] = json!(150);
        assert_eq!(
            compare_reports(&a, &b).unwrap()["total"]["change_percent"],
            -25.
        );
        b["total"]["n"] = json!(99);
        assert!(compare_reports(&a, &b).unwrap()["total"].is_null());
        b["profile"] = json!("Balance");
        assert!(compare_reports(&a, &b).is_err());
    }
}

//! App-owned whisper.cpp. External whisper-server profiles bypass this module.
use anyhow::{bail, ensure, Context, Result};
use reqwest::Client;
use std::{
    net::TcpListener,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use windows::{
    core::GUID,
    Win32::{
        Foundation::HANDLE,
        System::{JobObjects::*, Threading::CREATE_NO_WINDOW},
    },
};

pub const MODEL: &str = "ggml-large-v3-turbo-q5_0";
pub fn idle(profile: crate::config::Power) -> Duration {
    use crate::config::Power;
    Duration::from_secs(match profile {
        Power::Balance => 180,
        Power::Game => 30,
        Power::Economy => 10,
    })
}
/// An in-flight transcription owns a lease even if it outlasts the idle timer.
pub struct Lease {
    pub url: String,
    _active: Arc<()>,
}
impl Server {
    fn lease(&mut self) -> Lease {
        self.last_request = Instant::now();
        Lease {
            url: format!("{}/inference", self.base),
            _active: self.active.clone(),
        }
    }
}

#[derive(Clone, Default)]
pub struct Manager(Arc<Mutex<Option<Server>>>);

struct Server {
    child: Child,
    // Closing the last handle terminates our process even if the app exits abruptly.
    _job: OwnedHandle,
    base: String,
    cpu: bool,
    last_request: Instant,
    active: Arc<()>,
    idle: Duration,
}

fn own_process(child: &Child) -> Result<OwnedHandle> {
    // SAFETY: the new non-inheritable job handle is moved exactly once into
    // OwnedHandle. The child handle is borrowed only for AssignProcessToJobObject.
    unsafe {
        let job = CreateJobObjectW(None, None)?;
        let owned = OwnedHandle::from_raw_handle(job.0);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )?;
        AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()))?;
        Ok(owned)
    }
}

impl Server {
    fn spawn(cpu: bool) -> Result<Self> {
        let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Нет LOCALAPPDATA")?)
            .join("ZeroModel/Whisper");
        let exe = root.join("b5907/Release/whisper-server.exe");
        let model = root.join(format!("{MODEL}.bin"));
        ensure!(
            exe.is_file() && model.is_file(),
            "Не найдены whisper-server или модель в {}. См. README · локальный Whisper.",
            root.display()
        );
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        let path = format!("/zero-{:?}", GUID::new()?);
        let mut cmd = Command::new(&exe);
        cmd.current_dir(exe.parent().unwrap())
            .arg("--model")
            .arg(model)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--request-path",
                &path,
                "--language",
                "auto",
                "--threads",
                "4",
                "--no-timestamps",
            ])
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if cpu {
            cmd.arg("--no-gpu");
        }
        let mut child = cmd.spawn().context("Не удалось запустить whisper-server")?;
        let job = own_process(&child).inspect_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
        })?;
        Ok(Self {
            child,
            _job: job,
            base: format!("http://127.0.0.1:{port}{path}"),
            cpu,
            last_request: Instant::now(),
            active: Arc::new(()),
            idle: Duration::ZERO,
        })
    }

    async fn ready(&mut self, client: &Client) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(status) = self.child.try_wait()? {
                bail!("Whisper завершился при запуске ({status}). Проверьте модель и попробуйте «Только процессор».");
            }
            if let Ok(res) = client
                .get(format!("{}/health", self.base))
                .timeout(Duration::from_millis(600))
                .send()
                .await
            {
                if res.status().is_success() && self.child.try_wait()?.is_none() {
                    return Ok(());
                }
            }
            ensure!(
                Instant::now() < deadline,
                "Whisper не загрузился за минуту. Попробуйте режим «Только процессор»."
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

impl Manager {
    pub async fn endpoint(
        &self,
        client: &Client,
        cpu: bool,
        profile: crate::config::Power,
    ) -> Result<Lease> {
        let idle = idle(profile);
        let mut slot = self.0.lock().await;
        if let Some(s) = slot.as_mut() {
            if s.cpu == cpu && s.child.try_wait()?.is_none() {
                s.idle = idle;
                return Ok(s.lease());
            }
        }
        *slot = None;
        let mut server = Server::spawn(cpu)?;
        server.ready(client).await?;
        server.idle = idle;
        let lease = server.lease();
        let pid = server.child.id();
        *slot = Some(server);
        let weak = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            let mut delay = idle;
            loop {
                tokio::time::sleep(delay).await;
                let Some(manager) = weak.upgrade() else {
                    return;
                };
                let mut slot = manager.lock().await;
                let Some(current) = slot.as_ref().filter(|s| s.child.id() == pid) else {
                    return;
                };
                delay = if Arc::strong_count(&current.active) > 1 {
                    current.idle
                } else {
                    current.idle.saturating_sub(current.last_request.elapsed())
                };
                if delay.is_zero() {
                    *slot = None;
                    return;
                }
            }
        });
        Ok(lease)
    }
}

use super::*;
use crate::bridge::{Link, Work};
use anyhow::{ensure, Context, Result};
impl App {
    pub fn attach_client(&mut self, link: Link) {
        link.attach(self.bus.ctx.clone());
        self.client = Some(link)
    }
    pub(super) fn dispatch_id(&self) -> u64 {
        // A stop on the stdio thread can invalidate the job between checking
        // consent and spawning the executor. Never adopt the newer generation.
        self.client
            .as_ref()
            .and_then(Link::bound_id)
            .unwrap_or_else(|| self.id())
    }
    pub(super) fn command_permission(&self) -> bool {
        self.allow || self.client.as_ref().is_some_and(Link::running_plan)
    }
    pub(super) fn client_pending(&self) -> bool {
        self.client.as_ref().is_some_and(Link::active)
    }
    pub fn client_end(&self, status: &'static str) {
        if let Some(link) = &self.client {
            link.end(status)
        }
    }
    fn client_idle(&self) -> bool {
        !self.busy
            && !self.recording
            && !self.config_open
            && !self.dnd
            && self.pending_commands.is_none()
            && self.screen.pending.is_none()
            && self.offered.is_none()
            && self.screen.follow.is_none()
    }
    pub(super) fn poll_client(&mut self, ctx: &egui::Context) {
        let Some(link) = self.client.clone() else {
            return;
        };
        let (closed, stop) = link.tick(ctx);
        if closed || stop {
            if closed || link.active() {
                self.cancel()
            }
            if closed {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close)
            }
            return;
        }
        if let Some(p) = link.pending() {
            let now = Instant::now();
            if now >= p.until {
                link.end("expired")
            } else if !self.client_idle() {
                link.end("busy")
            } else {
                ctx.request_repaint_after(p.until.duration_since(now));
            }
        } else if link.running()
            && !self.busy
            && self.pending_commands.is_none()
            && self.screen.pending.is_none()
        {
            link.end("stopped")
        }
    }
    pub fn accept_client(&mut self, key: &str) {
        let Some(link) = self.client.clone() else {
            return;
        };
        if !self.client_idle() {
            link.end("busy");
            return;
        }
        let Some(work) = link.claim(key) else { return };
        if let Err(e) = self.perform_client(&link, key, work) {
            self.status = e.to_string();
            link.end("denied");
        }
    }
    fn perform_client(&mut self, link: &Link, key: &str, work: Work) -> Result<()> {
        match work {
            Work::Mode(mode) => {
                link.revoke();
                link.grant(mode);
                link.end("granted")
            }
            Work::Plan(text) => {
                ensure!(
                    self.command_permission()
                        && !self.screen.connected
                        && self.screen.stream.is_none(),
                    "Нет разрешения на команды либо подключён экран"
                );
                let actions = crate::session::routine(&text).context("План недоступен")?;
                self.start_client_turn(text);
                link.bind(self.gen.clone(), self.id())?;
                self.route_commands(actions, CommandSource::Model);
            }
            Work::Task(text) => {
                ensure!(
                    self.screen.connected
                        && self.screen.selected.is_some()
                        && !self.screen.continuous,
                    "Подключите источник вручную без автоанализа"
                );
                self.cfg.for_screen().check_image()?;
                ensure!(
                    !self.board.share,
                    "Отключите передачу полей задачи для внешнего клиента"
                );
                self.start_client_turn(text);
                link.bind(self.gen.clone(), self.id())?;
                self.screen.previous = None;
                self.see();
            }
            Work::Observe | Work::Point(..) => {
                let frame = self
                    .screen
                    .displayed
                    .as_ref()
                    .context("Нет кадра для показа")?;
                let source = self
                    .screen
                    .selected
                    .as_ref()
                    .context("Выберите источник вручную")?;
                ensure!(
                    self.screen.open
                        && !self.screen.cropping
                        && self.screen.picture.is_some()
                        && frame.time.elapsed() < Duration::from_secs(5)
                        && !self.screen.hide_preview,
                    "Нужен видимый свежий кадр"
                );
                ensure!(
                    self.screen.region.is_none_or(|r| r == frame.region),
                    "Изменилась область"
                );
                source.validate()?;
                ensure!(
                    frame.caption == source.caption()? && source.size_matches(frame.region.size),
                    "Источник изменился"
                );
                if let Work::Point(x, y) = work {
                    self.screen.point = Some((x, y));
                    link.end("marked");
                } else {
                    let frame = frame.encoded()?;
                    ensure!(
                        frame.time.elapsed() < Duration::from_secs(5),
                        "Кадр устарел"
                    );
                    link.image(key, &frame.jpeg)?;
                    link.end("image_ready");
                }
            }
        }
        Ok(())
    }
    fn start_client_turn(&mut self, text: String) {
        // Retain ownership while revoking the preceding local generation.
        let link = self.client.take();
        self.reset_input();
        self.client = link;
        self.mode = Some(Mode::Assistant);
        self.transcript = text;
        self.output.clear();
        self.begin_timing();
    }
}

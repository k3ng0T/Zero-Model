use super::*;
use crate::config::Speech;
use std::{
    io::{Read, Write},
    net::TcpListener,
};

fn app() -> App {
    let mut app = App::new(
        egui::Context::default(),
        Api::new().unwrap(),
        Handle::current(),
    );
    app.cfg = Settings {
        offline: true,
        speech: Speech::Whisper,
        chat: Chat::Ollama,
        ..Default::default()
    };
    app
}

fn server(status: u16, body: &'static str) -> (u16, thread::JoinHandle<Vec<u8>>) {
    let (port, requests) = sequence(status, vec![body.to_string()]);
    (
        port,
        thread::spawn(move || requests.join().unwrap().remove(0)),
    )
}

fn sequence(status: u16, responses: Vec<String>) -> (u16, thread::JoinHandle<Vec<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for body in responses {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut bytes = vec![];
            let mut chunk = [0; 4096];
            loop {
                let n = socket.read(&mut chunk).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&chunk[..n]);
                if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
                    let len: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .unwrap_or("0")
                        .parse()
                        .unwrap();
                    if bytes.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            write!(
                socket,
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            requests.push(bytes);
        }
        requests
    });
    (port, handle)
}
async fn drain(app: &mut App) {
    let ctx = app.bus.ctx.clone();
    for _ in 0..300 {
        app.events(&ctx);
        if !app.busy {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("workflow did not finish: {}", app.status);
}
#[tokio::test]
async fn approval_without_a_current_marked_frame_is_discarded() {
    let mut a = app();
    a.screen.connected = true;
    a.screen.mode = vision::Mode::Drive;
    let job = vision_request(&a, vision::Mode::Drive).job;
    for marked in [false, true] {
        let (accept, mut rx) = tokio::sync::oneshot::channel();
        job.notify(vision::Update::Picture(capture::fixture(1)));
        a.events(&a.bus.ctx.clone());
        if marked {
            a.screen.point = Some((100, 200));
            a.screen.submitted = Some(Instant::now() - Duration::from_secs(1));
        }
        job.notify(vision::Update::Confirm(vision::Approval {
            description: "Old".into(),
            accept,
        }));
        a.events(&a.bus.ctx.clone());
        assert!(a.screen.pending.is_none());
        assert_eq!(
            rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        );
    }
}
#[tokio::test]
async fn mcp_one_shot_command_requires_review_and_stop_revokes_it() {
    use crate::bridge::{Access, Link, Work};
    let mut a = app();
    let link = Link::default();
    a.attach_client(link.clone());
    link.grant(Access::Commands);
    let cmd = || Work::Plan("громкость 35".into());
    link.queue("denied", cmd()).unwrap();
    a.accept_client("denied");
    assert!(!link.active() && a.pending_commands.is_none());
    link.queue("once", cmd()).unwrap();
    link.once(true);
    a.accept_client("once");
    assert!(link.running() && a.pending_commands.is_some() && !a.allow);
    let id = a.id();
    link.stop(false);
    assert_ne!(a.id(), id);
    assert_eq!(a.dispatch_id(), id);
    a.bus.send(Event::Result(id, "old".into()));
    a.events(&a.bus.ctx.clone());
    assert!(!a.allow && a.pending_commands.is_none() && !link.active());
    assert!(!a.status.contains("old"));
    assert!(link.queue("no", cmd()).is_err());
    link.grant(Access::Screen);
    link.queue("noimage", Work::Observe).unwrap();
    a.accept_client("noimage");
    assert!(!link.active() && a.screen.displayed.is_none() && !a.busy);
}
#[tokio::test]
async fn mcp_screen_task_never_enables_capture_or_escalates_live() {
    use crate::bridge::{Access, Link, Work};
    let mut a = app();
    let l = Link::default();
    a.attach_client(l.clone());
    l.grant(Access::Screen);
    l.queue("task", Work::Task("открой калькулятор".into()))
        .unwrap();
    a.accept_client("task");
    assert!(!a.screen.connected && !a.busy && a.pending_commands.is_none());
    simulated_live(&mut a, false);
    l.queue("mode", Work::Mode(Access::Commands)).unwrap();
    a.events(&a.bus.ctx.clone());
    assert!(!l.active() && a.recording);
    assert!(l.queue("act", Work::Plan("громкость 60".into())).is_err());
}
#[tokio::test]
async fn adapters_use_the_expected_transport_and_no_implicit_tools() {
    for provider in [
        Chat::OpenAI,
        Chat::Anthropic,
        Chat::Gemini,
        Chat::Vercel,
        Chat::Qwen,
        Chat::Kimi,
    ] {
        let mut a = app();
        a.cfg.chat = provider;
        a.cfg.offline = false;
        a.cfg.direct.workspace = "test".into();
        let (path,response)=match provider{
            Chat::OpenAI=>("responses",concat!("data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n","data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n").to_string()),
            Chat::Anthropic=>("messages",concat!("data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n","data: {\"type\":\"message_stop\"}\n\n").to_string()),
            _=>("chat/completions",reply_sse("ok")),
        };
        let (port, server) = sequence(200, vec![response.clone(), response]);
        a.api.groq_test_port = Some(port);
        let result = a
            .api
            .reply(&a.cfg, "привет", &[], |_| {})
            .await
            .unwrap()
            .into_text()
            .unwrap();
        assert_eq!(result, "ok");
        assert_eq!(
            a.api
                .look(&a.cfg, "test", "image", &[1, 2, 3], |_| {})
                .await
                .unwrap(),
            "ok"
        );
        let reqs = server.join().unwrap();
        for req in &reqs {
            let body = String::from_utf8_lossy(req);
            assert!(body.starts_with(&format!("POST /{path} ")));
            assert!(!body.contains("\"tools\""));
        }
        let image = String::from_utf8_lossy(&reqs[1]);
        assert!(image.contains("AQID"));
        assert!(image.contains(match provider {
            Chat::OpenAI => "input_image",
            Chat::Anthropic => "media_type",
            _ => "image_url",
        }));
    }
}
#[tokio::test]
async fn extra_speech_profiles_send_audio_once_and_never_route_offline_to_cloud() {
    for speech in [Speech::Gemini, Speech::OpenAI, Speech::Local] {
        let mut a = app();
        a.cfg.speech = speech;
        let gemini = speech == Speech::Gemini;
        let (port, server) = server(
            200,
            if gemini {
                r#"{"choices":[{"message":{"content":"test"},"finish_reason":"stop"}]}"#
            } else {
                r#"{"text":"test"}"#
            },
        );
        a.cfg.local_port = port;
        a.api.groq_test_port = Some(port);
        if !speech.local() {
            assert!(a.api.transcribe(&a.cfg, &[0; 320]).await.is_err());
            a.cfg.offline = false;
        }
        assert_eq!(a.api.transcribe(&a.cfg, &[0; 320]).await.unwrap(), "test");
        let req = server.join().unwrap();
        let data = String::from_utf8_lossy(&req);
        assert!(data.contains(if gemini {
            "input_audio"
        } else {
            "audio/transcriptions"
        }));
        if speech.local() {
            assert!(!data.to_lowercase().contains("authorization:"))
        }
    }
}
#[tokio::test]
async fn unload_checks_residency_before_sending_keep_alive_zero() {
    let a = app();
    let (port, server) = sequence(
        200,
        vec![
            r#"{"models":[]}"#.into(),
            r#"{"models":[{"name":"q:test"}]}"#.into(),
            r#"{"done":true,"done_reason":"unload"}"#.into(),
        ],
    );
    assert!(a.api.release_model(port, "q:cloud").await.is_err());
    assert!(a
        .api
        .release_model(port, "q:test")
        .await
        .unwrap()
        .contains("не загружена"));
    assert!(a
        .api
        .release_model(port, "q:test")
        .await
        .unwrap()
        .contains("подтвердила"));
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(String::from_utf8_lossy(&requests[2]).contains("\"keep_alive\":0"));
}
fn simulated_live(a: &mut App, direct: bool) {
    a.mode = Some(Mode::Live);
    a.recording = true;
    a.live.start(direct, false);
}

#[tokio::test]
async fn spoken_notes_are_local_and_dictation_stays_literal() {
    let mut a = app();
    a.mode = Some(Mode::Dictate);
    let phrase = "Заметка: Открой Блокнот!";
    a.accept_transcript(phrase.into());
    assert!(a.board.active().notes.is_empty());
    assert_eq!(a.transcript, phrase);
    a.cancel();
    simulated_live(&mut a, false);
    a.screen.connected = true;
    a.accept_transcript(phrase.into());
    a.accept_transcript("OK Kinny, note: Mail 42".into());
    assert_eq!(a.board.active().notes, "Открой Блокнот!\nMail 42");
    assert!(a.screen.previous.is_none() && a.history.is_empty() && !a.busy);
    assert!(a.pending_commands.is_none() && a.live_preview.is_none());
}

#[tokio::test]
async fn typed_live_correction_discards_pending_microphone_audio() {
    let mut a = app();
    simulated_live(&mut a, false);
    let ctx = a.bus.ctx.clone();
    a.bus.send(Event::SpeechStarted(a.capture_id));
    a.events(&ctx);
    a.input = "note follow-up".into();
    a.submit();
    a.bus.send(Event::Audio(a.capture_id, vec![44; 8000]));
    a.events(&ctx);
    assert_eq!(a.board.active().notes, "follow-up");
    assert!(!a.busy && a.live.turns == 1 && a.recording);
    a.bus.send(Event::SpeechStarted(a.capture_id));
    a.events(&ctx);
    assert!(!a.live.ignore_utterance);
}

#[tokio::test]
async fn live_two_clarifications_send_scoped_screen_history_only() {
    let mut a = app();
    simulated_live(&mut a, false);
    a.history.push(("private-chat".into(), "hidden".into()));
    a.screen.connected = true;
    let (port, server) = sequence(
        200,
        vec![
            reply_sse("первая"),
            reply_sse("вторая"),
            reply_sse("третья"),
        ],
    );
    a.cfg.ollama_port = port;
    for phrase in ["первый запрос", "уточни выбор", "а второй из них?"]
    {
        a.invalidate();
        a.transcript = phrase.into();
        let mut r = vision_request(&a, vision::Mode::Ask);
        r.question = phrase.into();
        r.previous = a.screen.previous.clone();
        r.advance(|| std::future::ready(Ok(capture::fixture(1))), fake_action)
            .await
            .unwrap();
        a.events(&a.bus.ctx.clone());
    }
    let requests = server.join().unwrap();
    let last = String::from_utf8_lossy(&requests[2]);
    for part in [
        "первый запрос",
        "первая",
        "уточни выбор",
        "вторая",
        "а второй из них?",
    ] {
        assert!(last.contains(part), "{part}")
    }
    assert!(!last.contains("private-chat"));
    assert_eq!(a.screen.previous.as_ref().unwrap().len(), 3);
    assert_eq!(a.history.len(), 1);
    a.cancel();
    assert!(a.screen.previous.is_none());
}

#[tokio::test]
async fn switching_tasks_revokes_live_authority_and_preserves_only_own_chat() {
    let mut a = app();
    a.allow = true;
    a.board.share = true;
    a.board.cards.push(crate::session::Card {
        name: "другая".into(),
        ..Default::default()
    });
    for i in 1..=10 {
        a.transcript = format!("не менять имя {i}");
        a.answer(format!("ответ {i}"));
        if [2, 5, 10].contains(&i) {
            assert_eq!(a.history.len(), i)
        }
    }
    simulated_live(&mut a, true);
    a.screen.connected = true;
    a.screen.selected = Some(vision_request(&a, vision::Mode::Ask).source);
    a.direct_frame = true;
    let old = a.id();
    let cid = a.capture_id;
    a.switch_task(1);
    a.bus.send(Event::Answer(old, "late".into()));
    a.bus
        .send(Event::DirectDone(old, "past".into(), "past".into()));
    a.bus.send(Event::Audio(cid, vec![1; 500]));
    a.bus
        .send(Event::Proposal(old, vec![intent::Action::Volume(10)]));
    a.events(&a.bus.ctx.clone());
    assert!(a.history.is_empty() && a.output.is_empty() && !a.recording && !a.allow);
    assert!(a.screen.selected.is_none() && !a.screen.connected && !a.direct_frame);
    assert!(!a.board.share && a.pending_commands.is_none() && a.live.direct_history.is_empty());
    a.input = "Заметка Открой Блокнот".into();
    a.submit();
    assert_eq!(a.board.active().notes, "Открой Блокнот");
    assert!(!a.busy && a.history.is_empty());
    a.switch_task(0);
    assert_eq!(a.history.len(), 10);
    assert_eq!(a.history[9].0, "не менять имя 10");
    assert!(a.board.active().notes.is_empty());
}

#[tokio::test]
async fn routine_and_live_handoff_always_stop_for_confirmation() {
    let mut a = app();
    a.allow = true;
    a.board.active_mut().routines.push("громкость 35".into());
    a.run_routine(0);
    assert!(a.pending_commands.is_some() && !a.busy);
    a.cancel();
    simulated_live(&mut a, false);
    a.input = "Открой калькулятор и покажи, где настройки".into();
    a.submit();
    a.events(&a.bus.ctx.clone());
    assert!(a.live_preview.is_some() && a.pending_commands.is_none() && a.recording);
    let old = a.id();
    a.review_live();
    assert!(a.pending_commands.is_some() && !a.recording && !a.screen.connected);
    assert_eq!(a.guide_request.as_deref(), Some("Покажи где настройки"));
    let receipt = || crate::launch::Receipt {
        status: "test".into(),
        source: capture::Source::Window {
            handle: 0,
            pid: 0,
            created: 0,
            title: "mock".into(),
        },
    };
    a.bus.send(Event::Guided(old, receipt()));
    a.events(&a.bus.ctx.clone());
    assert!(a.offered.is_none());
    a.pending_commands = None;
    a.bus.send(Event::Guided(a.id(), receipt()));
    a.events(&a.bus.ctx.clone());
    assert!(a.offered.is_some() && !a.screen.connected && !a.busy);
    a.offered.as_mut().unwrap().1 = Instant::now();
    a.accept_guide();
    assert!(a.offered.is_none() && !a.screen.connected && !a.busy);
}

#[tokio::test]
async fn live_screen_action_becomes_only_a_draft_and_forgets_authority() {
    let mut a = app();
    simulated_live(&mut a, false);
    a.screen.connected = true;
    a.screen.mode = vision::Mode::Drive;
    a.transcript = "введи пример".into();
    a.live.action_ready = true;
    a.prepare_screen_action();
    assert!(!a.screen.connected && !a.recording && !a.busy);
    assert_eq!(a.input, "введи пример");
    assert!(a.screen.pending.is_none());
}

#[tokio::test]
async fn pause_budget_and_dnd_close_mic_without_replaying_requests() {
    let mut a = app();
    let ctx = a.bus.ctx.clone();
    simulated_live(&mut a, false);
    a.voice.standby = true;
    a.cfg.live_turns = 1;
    a.input = "note first".into();
    a.submit();
    a.input = "note second".into();
    a.submit();
    assert!(a.live.paused && !a.recording && a.last_standby);
    assert_eq!(a.board.active().notes, "first");
    a.dnd = true;
    a.start(Mode::Live, None);
    assert!(!a.recording && a.status.contains("Не беспокоить"));
    a.dnd = false;
    simulated_live(&mut a, false);
    a.live.started = Some(Instant::now() - Duration::from_secs(61));
    a.cfg.live_minutes = 1;
    a.poll_session(&ctx);
    assert!(a.live.paused && !a.recording);
    simulated_live(&mut a, false);
    a.input = "пауза диалога".into();
    a.submit();
    assert!(a.live.paused && !a.recording);
}

#[tokio::test]
async fn direct_cancel_disconnect_reconnect_and_stale_audio_are_isolated() {
    let mut a = app();
    let ctx = a.bus.ctx.clone();
    a.cfg.direct.provider = crate::realtime::Provider::OpenAI;
    assert!(a.check_direct(true).is_err());
    a.cfg.offline = false;
    a.screen.connected = true;
    a.screen.selected = Some(vision_request(&a, vision::Mode::Ask).source);
    assert!(a.check_direct(false).is_err());
    a.screen.mode = vision::Mode::Drive;
    assert!(a.check_direct(true).is_err());
    a.cancel();
    simulated_live(&mut a, true);
    let stop = Arc::new(AtomicBool::new(false));
    a.speech_stop = Some(stop.clone());
    let old = a.id();
    a.bus.send(Event::SpeechStarted(a.capture_id));
    a.events(&ctx);
    assert!(stop.load(Ordering::Acquire));
    a.interrupt_turn();
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    a.bus.send(Event::DirectInput(a.capture_id, rx));
    a.bus
        .send(Event::DirectDone(old, "old".into(), "old".into()));
    a.events(&ctx);
    assert!(tx.is_closed() && !a.busy && a.live.turns == 0 && a.recording);
    let interrupted = a.id();
    a.bus.send(Event::Error(interrupted, "обрыв".into()));
    a.events(&ctx);
    assert!(!a.recording && a.live.paused && !a.screen.connected);
    simulated_live(&mut a, true);
    a.bus
        .send(Event::DirectDone(interrupted, "old".into(), "old".into()));
    a.bus.send(Event::Proposal(
        interrupted,
        vec![intent::Action::Volume(10)],
    ));
    a.bus
        .send(Event::DirectDone(a.id(), "new".into(), "now".into()));
    a.events(&ctx);
    assert_eq!(a.live.direct_history, vec![("new".into(), "now".into())]);
    assert!(a.pending_commands.is_none() && a.history.is_empty() && a.live_preview.is_none());
}
#[tokio::test]
async fn replan_needs_a_changed_frame_and_never_replays_a_sent_step() {
    let mut a = app();
    let (port, requests) = sequence(
        200,
        [
            r#"{"action":"press","name":"Old"}"#,
            r#"{"action":"toggle","name":"Option"}"#,
            r#"{"action":"done","text":"Checked"}"#,
        ]
        .map(reply_sse)
        .to_vec(),
    );
    a.cfg.ollama_port = port;
    a.screen.connected = true;
    a.screen.mode = vision::Mode::Background;
    let mut n = 0;
    vision_request(&a, vision::Mode::Background)
        .advance(
            || {
                n += 1;
                std::future::ready(Ok(capture::fixture(n)))
            },
            |_, step, job, _| {
                assert_eq!(job.mode, vision::Mode::Background);
                match step.target().unwrap() {
                    "Old" => Ok(crate::controls::Outcome::Moved),
                    "Option" => Ok(crate::controls::Outcome::Applied(None)),
                    _ => panic!("unexpected action"),
                }
            },
        )
        .await
        .unwrap();
    a.events(&a.bus.ctx.clone());
    assert_eq!(a.screen.log.len(), 1);
    assert!(a.output.contains("Windows подтвердила") && a.output.ends_with("Checked"));
    let sent = requests.join().unwrap();
    assert_eq!(sent.len(), 3);
    let req = std::str::from_utf8(&sent[1]).unwrap();
    let body: serde_json::Value =
        serde_json::from_str(req.split_once("\r\n\r\n").unwrap().1).unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(body["messages"][1]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        payload["targets_changed_before_dispatch"],
        serde_json::json!(["old"])
    );
    assert_eq!(payload["acknowledged_steps"], serde_json::json!([]));
}

#[tokio::test]
async fn no_progress_and_unknown_results_stop_the_planner() {
    for moved in [true, false] {
        let mut a = app();
        let (port, requests) =
            sequence(200, vec![reply_sse(r#"{"action":"press","name":"Next"}"#)]);
        a.cfg.ollama_port = port;
        let mut n = 0;
        let op: fn(
            &capture::Source,
            vision::Step,
            &vision::Job,
            &capture::Frame,
        ) -> anyhow::Result<crate::controls::Outcome> = if moved {
            |_, _, _, _| Ok(crate::controls::Outcome::Moved)
        } else {
            |_, _, _, _| anyhow::bail!("Исход неизвестен")
        };
        let err = vision_request(&a, vision::Mode::Background)
            .advance(
                || {
                    n += 1;
                    std::future::ready(Ok(capture::fixture(1)))
                },
                op,
            )
            .await
            .unwrap_err();
        assert_eq!(requests.join().unwrap().len(), 1);
        assert_eq!(n, if moved { 2 } else { 1 });
        assert!(err.to_string().contains(if moved {
            "Нет нового состояния"
        } else {
            "Исход неизвестен"
        }));
    }
}

#[tokio::test]
async fn cancelled_or_mismatched_mode_stops_before_capture() {
    for mode in [vision::Mode::Background, vision::Mode::Drive] {
        let mut a = app();
        let mut req = vision_request(&a, mode);
        req.job.mode = vision::Mode::Guide;
        assert!(req
            .advance(|| async { panic!("no capture") }, fake_action)
            .await
            .is_err());
        let req = vision_request(&a, mode);
        assert!(req
            .run(None, Some(capture::fixture(0)), 1600, None)
            .await
            .is_err());
        let req = vision_request(&a, mode);
        a.cancel();
        assert!(req
            .advance(|| async { panic!("no capture") }, fake_action)
            .await
            .is_err());
    }
}

#[tokio::test]
async fn drive_never_accepts_monitor_crop_live_or_expired_consent() {
    for mode in [vision::Mode::Background, vision::Mode::Drive] {
        let mut a = app();
        assert_eq!(mode.effective(true), vision::Mode::Guide);
        assert_eq!(mode.effective(false), mode);
        let req = vision_request(&a, mode);
        let crop = capture::Region {
            size: [100, 100],
            edges: [1, 1, 40, 40],
        };
        assert!(req.run(Some(crop), None, 1600, None).await.is_err());
        let mut req = vision_request(&a, mode);
        req.source = capture::Source::Monitor {
            handle: 0,
            bounds: Default::default(),
            name: String::new(),
        };
        assert!(req
            .advance(|| async { panic!("no capture") }, fake_action)
            .await
            .is_err());
        let req = vision_request(&a, mode);
        let mut stale = capture::fixture(1);
        Arc::get_mut(&mut stale).unwrap().time = Instant::now() - Duration::from_secs(46);
        let err = crate::controls::review(
            &req.source,
            vision::Step::Press {
                name: "Next".into(),
            },
            &req.job,
            &stale,
        )
        .unwrap_err();
        assert!(err.to_string().contains("истекло"));
        a.screen.mode = mode;
        a.screen.connected = true;
        a.mode = Some(Mode::Live);
        let (accept, mut rx) = tokio::sync::oneshot::channel();
        a.screen_update(
            &a.bus.ctx.clone(),
            vision::Update::Confirm(vision::Approval {
                description: "Never".into(),
                accept,
            }),
        );
        assert!(a.screen.pending.is_none());
        assert_eq!(
            rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        );
    }
}

#[tokio::test]
async fn risky_proposals_and_screenshot_text_never_reach_drive() {
    for raw in [
        r#"{"action":"press","name":"Оплатить"}"#,
        r#"{"action":"fill","name":"Search","value":"from screenshot"}"#,
        r#"{"action":"click","x":20,"y":20}"#,
    ] {
        let mut a = app();
        let (port, requests) = sequence(200, vec![reply_sse(raw)]);
        a.cfg.ollama_port = port;
        let r = vision_request(&a, vision::Mode::Drive)
            .advance(
                || std::future::ready(Ok(capture::fixture(1))),
                |_, _, _, _| panic!("must reject before UI automation"),
            )
            .await;
        assert!(r.is_err());
        assert_eq!(requests.join().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn cancel_during_review_never_runs_the_following_step() {
    let mut a = app();
    let (port, requests) = sequence(200, vec![reply_sse(r#"{"action":"press","name":"Next"}"#)]);
    a.cfg.ollama_port = port;
    let mut n = 0;
    let result = vision_request(&a, vision::Mode::Drive)
        .advance(
            || {
                n += 1;
                std::future::ready(Ok(capture::fixture(1)))
            },
            |_, _, job, _| {
                job.generation.fetch_add(1, Ordering::AcqRel);
                Ok(crate::controls::Outcome::Applied(None))
            },
        )
        .await;
    assert!(result.is_err());
    assert_eq!(n, 1);
    assert_eq!(requests.join().unwrap().len(), 1);
    a.events(&a.bus.ctx.clone());
    assert!(a.screen.picture.is_none() && a.screen.log.is_empty());
}

#[tokio::test]
async fn simulated_stream_clears_stale_points_and_stops_on_source_loss() {
    let mut a = app();
    let ctx = a.bus.ctx.clone();
    let (stream, feed) = capture::Stream::simulated();
    a.screen.stream = Some(stream);
    a.screen.connected = true;
    a.screen.continuous = true;
    a.screen.mode = vision::Mode::Guide;
    a.screen.hide_preview = true;
    a.screen.follow = Some(vision::Follow::new(Instant::now()));
    let base = Instant::now();
    let frame = |index, ms| {
        let mut p = capture::fixture(index);
        Arc::get_mut(&mut p).unwrap().time = base + Duration::from_millis(ms);
        p
    };
    let original = frame(1, 0);
    feed(Some(original.clone()));
    a.poll_screen(&ctx);
    assert!(a.screen.picture.is_none());
    a.screen_update(&ctx, vision::Update::Picture(original));
    a.busy = true;
    a.screen.follow.as_mut().unwrap().ready = base;
    feed(Some(frame(2, 1)));
    feed(Some(frame(3, 2)));
    a.poll_screen(&ctx);
    assert!(a.screen.picture.is_none());
    assert_eq!(
        a.screen.displayed.as_ref().unwrap().time,
        base + Duration::from_millis(2)
    );
    let follow = a.screen.follow.as_ref().unwrap();
    assert!(follow.waiting());
    assert_eq!(follow.remaining, 6);
    a.screen_update(&ctx, vision::Update::Point(500, 500));
    assert!(a.screen.point.is_none() && a.screen.guide.is_none());

    // The screen reverted while the previous request was in flight.
    let before = a.id();
    feed(Some(frame(1, 3)));
    a.busy = false;
    a.screen.hide_preview = false;
    a.poll_screen(&ctx);
    assert!(a.screen.picture.is_some());
    assert!(!a.screen.follow.as_ref().unwrap().waiting());
    assert_eq!(a.id(), before);
    assert!(!a.busy && a.handle.is_none());

    a.screen.hide_preview = true;
    a.poll_screen(&ctx);
    assert!(a.screen.picture.is_none());
    feed(None);
    a.poll_screen(&ctx);
    assert_ne!(a.id(), before);
    assert!(!a.screen.connected && a.screen.stream.is_none());
    assert!(a.screen.follow.is_none() && a.screen.displayed.is_none());
    assert!(a.status.contains("Источник закрыт"));
}

#[tokio::test]
async fn dry_run_preview_does_not_grant_execution() {
    let mut a = app();
    let (port, request) = sequence(
        200,
        vec![reply_sse(
            r#"{"action":"plan","steps":["Open Settings","Read the volume"]}"#,
        )],
    );
    a.cfg.ollama_port = port;
    a.screen.connected = true;
    a.screen.mode = vision::Mode::DryRun;
    a.allow = true;
    a.mode = Some(Mode::Assistant);
    vision_request(&a, vision::Mode::DryRun)
        .advance(
            || std::future::ready(Ok(capture::fixture(2))),
            |_, _, _, _| panic!("Dry-run must never run an action"),
        )
        .await
        .unwrap();
    a.events(&a.bus.ctx.clone());
    assert_eq!(a.output, "1. Open Settings\n2. Read the volume");
    assert_eq!(request.join().unwrap().len(), 1);
    for mode in [vision::Mode::Guide, vision::Mode::DryRun] {
        a.screen.mode = mode;
        let job = vision_request(&a, mode).job;
        let fake = vision_request(&a, mode).source;
        let err = crate::controls::review(
            &fake,
            vision::Step::Press { name: "OK".into() },
            &job,
            &capture::fixture(1),
        )
        .unwrap_err();
        assert!(err.to_string().contains("только в поручении"));
        let (accept, mut receiver) = tokio::sync::oneshot::channel();
        a.screen_update(
            &a.bus.ctx.clone(),
            vision::Update::Confirm(vision::Approval {
                description: "blocked".into(),
                accept,
            }),
        );
        assert!(a.screen.pending.is_none());
        assert_eq!(
            receiver.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        );
        a.run_commands(vec![], CommandSource::Local);
        assert!(!a.busy && a.status.contains("отключены"));
    }
}

#[tokio::test]
async fn screen_consent_and_auto_updates_expire_on_cancel() {
    let mut a = app();
    a.screen.connected = true;
    a.screen.continuous = true;
    a.screen.follow = Some(vision::Follow::new(Instant::now()));
    a.screen.selected = Some(vision_request(&a, vision::Mode::Guide).source);
    let old = a.id();
    a.cancel();
    a.bus.send(Event::Screen(
        old,
        vision::Update::Picture(capture::fixture(1)),
    ));
    a.bus
        .send(Event::Screen(old, vision::Update::Locate("Volume".into())));
    a.events(&a.bus.ctx.clone());
    assert!(!a.screen.connected && !a.screen.continuous && a.screen.follow.is_none());
    assert!(a.screen.displayed.is_none() && a.screen.picture.is_none() && a.screen.guide.is_none());
}

#[tokio::test]
async fn timing_is_scoped_to_one_operation() {
    let mut a = app();
    let ctx = a.bus.ctx.clone();
    assert_eq!(a.elapsed(), None);
    a.finish("Нет запроса");
    assert_eq!(a.elapsed(), None);

    a.input = "Громкость 50".into();
    a.submit();
    assert!(matches!(a.timer, OperationTime::Running(_)));
    a.events(&ctx);
    let first = a.elapsed().unwrap();
    a.bus.send(Event::Result(a.id(), "Ответ готов".into()));
    a.events(&ctx);
    assert_eq!(a.elapsed(), Some(first));

    let old_id = a.id();
    a.cancel();
    a.bus.send(Event::Error(old_id, "Старая ошибка".into()));
    a.events(&ctx);
    assert_eq!(a.elapsed(), None);
    assert_eq!(a.status, "Остановлено");
    a.begin_timing();
    a.screen_update(&ctx, vision::Update::Sources(vec![]));
    assert!(a.elapsed().is_some());
    a.begin_timing();
    assert!(a.elapsed().is_none());
    a.screen_update(&ctx, vision::Update::Picture(capture::fixture(1)));
    assert!(a.elapsed().is_some());

    a.mode = Some(Mode::Live);
    a.bus.send(Event::SpeechStarted(a.capture_id));
    a.events(&ctx);
    assert!(a.elapsed().is_none());
    a.begin_timing();
    a.screen.connected = true;
    a.screen_update(&ctx, vision::Update::Picture(capture::fixture(2)));
    assert!(matches!(a.timer, OperationTime::Running(_)));
}

#[tokio::test]
async fn external_cancellation_stress_drops_old_input_and_keeps_history_bounded() {
    use crate::bridge::{Access, Link, Work};
    let mut a = app();
    a.board.cards.push(crate::session::Card {
        name: "test".into(),
        ..Default::default()
    });
    let ctx = a.bus.ctx.clone();
    for session in 0..8 {
        let link = Link::default();
        a.attach_client(link.clone());
        for step in 0..900 {
            let key = format!("op{session}_{step}");
            let id = a.id();
            link.grant(Access::Commands);
            link.queue(&key, Work::Plan("громкость 35".into())).unwrap();
            link.once(true);
            a.accept_client(&key);
            assert!(a.pending_commands.is_some());
            link.stop(false);
            a.bus.send(Event::Answer(id, "expired".into()));
            a.events(&ctx);
            a.switch_task(step % 2);
            assert!(!link.active() && a.pending_commands.is_none() && !a.recording && !a.busy);
            assert!(a.output.is_empty() && a.history.is_empty());
        }
    }
}
#[tokio::test]
async fn failed_preview_and_probe_never_report_previous_duration() {
    let mut a = app();
    let old = Duration::from_secs(300);
    a.timer = OperationTime::Finished(old);
    a.screen.selected = Some(vision_request(&a, vision::Mode::Ask).source);
    a.preview_source();
    assert_eq!(a.elapsed(), None);
    drain(&mut a).await;
    assert!(a.status.contains("Окно закрыто"));
    assert!(a.elapsed().unwrap() < old);

    a.config_open = true;
    a.timer = OperationTime::Finished(old);
    let (port, request) = server(401, "{}");
    a.cfg.ollama_port = port;
    a.test_vision(a.cfg.clone());
    assert_eq!(a.elapsed(), None);
    drain(&mut a).await;
    request.join().unwrap();
    assert!(a.message.contains("ключ"));
    assert_eq!(a.metrics.errors, 2);
    assert_eq!(a.metrics.total.percentiles().0, 0);
    assert!(a.elapsed().unwrap() < old);
    a.cancel();
    assert_eq!(a.elapsed(), None);
}

#[tokio::test]
async fn early_release_finishes_without_opening_the_microphone() {
    let mut a = app();
    a.mode = Some(Mode::Dictate);
    a.recording = true;
    a.release();
    assert!(a.busy && a.stop.load(Ordering::Acquire));
    let error = audio::record(
        "",
        Default::default(),
        a.stop.clone(),
        || panic!(),
        |_| panic!(),
        |_| panic!(),
        |_| panic!(),
    )
    .unwrap_err();
    a.bus
        .send(Event::AudioError(a.capture_id, error.to_string()));
    a.events(&a.bus.ctx.clone());
    assert!(!a.busy && !a.recording);
    assert!(a.status.contains("до запуска микрофона"));
    assert!(a.transcript.is_empty());
    assert!(a.elapsed().is_none());
}

#[tokio::test]
async fn hotkey_without_foreground_window_still_releases() {
    let mut a = app();
    // An invalid local-only profile stops before opening the microphone.
    a.cfg.speech = Speech::Groq;
    let ctx = a.bus.ctx.clone();
    a.bus.send(Event::Press(Mode::Dictate, 0));
    a.events(&ctx);
    assert!(!a.recording && a.target.is_none());
    // Simulate an active stream, with no window available for insertion.
    a.recording = true;
    a.stop = Default::default();
    a.bus.send(Event::Release);
    a.events(&ctx);
    assert!(a.stop.load(Ordering::Acquire) && !a.recording);
    a.cancel();
    a.recording = true;
    a.mode = Some(Mode::Dictate);
    a.bus.send(Event::Release);
    a.events(&ctx);
    assert!(
        a.recording,
        "a button recording must ignore hotkey releases"
    );
}

#[tokio::test]
async fn wav_dictation_stays_literal() {
    let mut a = app();
    let (port, request) = server(200, r#"{"text":"Открой Steam"}"#);
    a.mode = Some(Mode::Dictate);
    a.allow = true;
    a.cfg.whisper_port = port;
    a.audio(vec![900; audio::RATE]);
    drain(&mut a).await;
    assert_eq!(a.transcript, "Открой Steam");
    assert!(a.output.is_empty());
    assert!(a.history.is_empty());
    assert_eq!(a.status, "Текст готов · черновик");
    let req = request.join().unwrap();
    assert!(req.starts_with(b"POST /inference "));
    assert!(req.windows(4).any(|w| w == b"RIFF"));
    assert!(!String::from_utf8_lossy(&req)
        .to_lowercase()
        .contains("authorization:"));
}
#[tokio::test]
async fn chat_stream_and_catalog() {
    let mut a = app();
    let (port, request) = server(
        200,
        "data: {\"choices\":[{\"delta\":{\"content\":\"Привет\"}}]}\n\ndata: [DONE]\n\n",
    );
    a.cfg.ollama_port = port;
    a.input = "Как дела?".into();
    a.submit();
    drain(&mut a).await;
    assert_eq!(a.output, "Привет");
    assert_eq!(a.history.len(), 1);
    let req = request.join().unwrap();
    assert!(req.starts_with(b"POST /v1/chat/completions "));
    assert!(String::from_utf8_lossy(&req).contains("Как дела?"));
    let (port, request) = server(200, r#"{"data":[{"id":"local-b"},{"id":"local-a"}]}"#);
    a.draft = a.cfg.clone();
    a.draft.ollama_port = port;
    a.fetch_models(false);
    drain(&mut a).await;
    assert_eq!(a.models, ["local-a", "local-b"]);
    assert!(request.join().unwrap().starts_with(b"GET /v1/models "));
}
#[tokio::test]
async fn reply_style_only_changes_chat_and_keeps_stream_text() {
    let mut a = app();
    for detailed in [false, true] {
        let body="data: {\"choices\":[{\"delta\":{\"content\":\"Часть \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"два\"}}]}\n\ndata: [DONE]\n\n";
        let (port, requests) = sequence(200, vec![body.into(), body.into()]);
        a.cfg.ollama_port = port;
        a.cfg.detailed_answers = detailed;
        let mut partial = String::new();
        let text = a
            .api
            .reply(&a.cfg, "Расскажи о луне", &[], |t| {
                partial.push_str(&t)
            })
            .await
            .unwrap();
        let text = text.into_text().unwrap();
        assert_eq!(text, "Часть два");
        assert_eq!(text, partial);
        a.api
            .edit_draft(&a.cfg, "фраза", voice::Edit::Cleanup)
            .await
            .unwrap();
        let reqs = requests.join().unwrap();
        let decode = |r: &[u8]| {
            let i = r.windows(4).position(|p| p == b"\r\n\r\n").unwrap();
            serde_json::from_slice::<serde_json::Value>(&r[i + 4..]).unwrap()
        };
        let reply = decode(&reqs[0]);
        let draft = decode(&reqs[1]);
        assert_eq!(reply["max_tokens"], if detailed { 2048 } else { 1024 });
        assert_eq!(draft["max_tokens"], 1024);
        assert!(reply["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains(if detailed {
                "detailed answer"
            } else {
                "one to three sentences"
            }));
        assert!(!draft["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("detailed answer"));
    }
}
#[tokio::test]
async fn voice_stop_preserves_live_and_ignores_old_completion() {
    let mut a = app();
    let ctx = a.bus.ctx.clone();
    a.output = "Готовый ответ".into();
    a.history.push(("Вопрос".into(), a.output.clone()));
    a.mode = Some(Mode::Live);
    a.recording = true;
    a.busy = true;
    let stop = Arc::new(AtomicBool::new(false));
    a.speech_stop = Some(stop.clone());
    let id = a.id();
    a.stop_speaking();
    assert!(stop.load(Ordering::Acquire));
    a.bus.send(Event::Spoken(id, "Готово".into()));
    a.events(&ctx);
    assert!(a.recording && !a.busy && a.speech_stop.is_none());
    assert_eq!(a.output, "Готовый ответ");
    assert_eq!(a.history.len(), 1);
    a.cancel();
    a.bus.send(Event::Spoken(id, "Устарело".into()));
    a.events(&ctx);
    assert_eq!(a.status, "Остановлено");
}
#[tokio::test]
async fn interrupted_stream_has_no_history_or_actions() {
    for body in [
        "data: {bad json}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Открой Steam\"}}]}\n\n",
        "data: {\"error\":{\"message\":\"failure\"}}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Часть\"},\"finish_reason\":\"error\"}]}\n\ndata: [DONE]\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Часть\"},\"finish_reason\":\"content_filter\"}]}\n\n",
    ] {
        let mut a = app();
        let (port, req) = server(200, body);
        a.cfg.ollama_port = port;
        a.allow = true;
        a.input = "Что ты умеешь?".into();
        a.submit();
        drain(&mut a).await;
        req.join().unwrap();
        assert!(!a.busy && a.history.is_empty() && a.pending_commands.is_none());
        assert!(!a.status.contains("Ответ готов"));
    }
}
#[tokio::test]
async fn failed_service_does_not_pollute_chat() {
    for code in [401, 429, 500] {
        let mut a = app();
        let (port, request) = server(code, "{}");
        a.cfg.ollama_port = port;
        a.input = "тест".into();
        a.submit();
        drain(&mut a).await;
        assert!(a.history.is_empty() && !a.busy && !a.status.is_empty());
        request.join().unwrap();
    }
}
#[tokio::test]
async fn no_stale_events_after_cancel_or_barge_in() {
    let mut a = app();
    let id = a.id();
    let ctx = a.bus.ctx.clone();
    a.mode = Some(Mode::Live);
    a.busy = true;
    a.bus.send(Event::SpeechStarted(a.capture_id));
    a.bus.send(Event::Answer(id, "old answer".into()));
    a.events(&ctx);
    assert!(!a.busy);
    assert!(a.history.is_empty());
    let id = a.id();
    a.cancel();
    a.bus.send(Event::Transcript(id, "Открой Steam".into()));
    a.bus.send(Event::Delta(id, "late".into()));
    a.events(&ctx);
    assert!(a.output.is_empty() && a.transcript.is_empty());
}
#[tokio::test]
async fn local_approval_expires_and_never_leaks_into_live() {
    let mut a = app();
    a.allow = true;
    for phrase in ["громкость 85", "включи звук", "тише и пауза"] {
        a.input = phrase.into();
        a.submit();
        assert!(a.pending_commands.is_some() && !a.busy);
        a.cancel();
        assert!(a.pending_commands.is_none());
    }
    a.input = "громкость 90".into();
    a.submit();
    a.pending_commands.as_mut().unwrap().expires = Instant::now();
    a.confirm_commands();
    assert!(a.pending_commands.is_none() && !a.busy && a.status.contains("недействительно"));
    a.mode = Some(Mode::Live);
    a.transcript = "mute and then next track".into();
    a.process();
    drain(&mut a).await;
    assert!(a.pending_commands.is_none() && a.status.contains("Предпросмотр"));
    assert!(a.history.is_empty());
}
#[tokio::test]
async fn volume_up_reviews_the_exact_high_level_without_changing_audio() {
    let mut a = app();
    a.allow = true;
    a.mode = Some(Mode::Assistant);
    let ctx = a.bus.ctx.clone();
    for (phrase, current, target, review) in [
        ("громче", 74, 79, false),
        ("volume up", 75, 80, true),
        ("сделай громче", 99, 100, true),
    ] {
        let mut actions = intent::plan(phrase).unwrap();
        desktop::resolve_increase(&mut actions, || Ok(current)).unwrap();
        assert_eq!(actions, [intent::Action::Volume(target)]);
        assert_eq!(actions.iter().any(intent::Action::confirmation), review);
        if review {
            a.bus.send(Event::ReviewCommands(a.id(), actions, vec![]));
            a.events(&ctx);
            assert_eq!(a.output, format!("Громкость {target}%"));
            let pending = a.pending_commands.as_mut().unwrap();
            assert_eq!(pending.actions, [intent::Action::Volume(target)]);
            pending.expires = Instant::now();
            a.confirm_commands();
            assert!(a.pending_commands.is_none() && !a.busy);
        }
    }
    for phrase in ["тише", "громкость 30 и громче", "volume up and volume up"] {
        let mut actions = intent::plan(phrase).unwrap();
        let original = actions.clone();
        desktop::resolve_increase(&mut actions, || panic!("unexpected read")).unwrap();
        assert_eq!(actions, original);
    }
    let mut actions = intent::plan("громче").unwrap();
    assert!(desktop::resolve_increase(&mut actions, || anyhow::bail!("нет устройства")).is_err());
}

#[tokio::test]
async fn program_previews_and_cancelled_lookups_never_dispatch() {
    let mut a = app();
    a.input = "Открой Telegram".into();
    a.submit();
    drain(&mut a).await;
    assert!(a.output.contains("Telegram") && a.status.contains("Предпросмотр"));
    assert!(a.pending_commands.is_none() && a.history.is_empty());
    a.allow = true;
    let id = a.id();
    let ctx = a.bus.ctx.clone();
    a.cancel();
    a.bus.send(Event::ReviewCommands(
        id,
        vec![intent::Action::App("Telegram")],
        vec![],
    ));
    a.events(&ctx);
    assert!(a.pending_commands.is_none() && !a.busy);
    assert_eq!(a.status, "Остановлено");
}
#[tokio::test]
async fn unresolved_program_cannot_be_confirmed() {
    let mut a = app();
    a.allow = true;
    a.mode = Some(Mode::Assistant);
    let ctx = a.bus.ctx.clone();
    let choices = crate::programs::Catalog::example_choices();
    a.bus.send(Event::ReviewCommands(
        a.id(),
        intent::plan("открой мой ярлык").unwrap(),
        choices,
    ));
    a.events(&ctx);
    let pending = a.pending_commands.as_ref().unwrap();
    assert!(!pending.applications[0].ready());
    assert_eq!(pending.applications[0].labels().count(), 2);
    a.confirm_commands();
    assert!(a.pending_commands.is_none() && !a.busy && a.status.contains("недействительно"));
    assert!(a.history.is_empty());
}
#[tokio::test]
async fn typed_browser_command_has_no_window_and_cannot_dispatch() {
    let mut a = app();
    a.allow = true;
    a.input = "new tab".into();
    a.submit();
    drain(&mut a).await;
    assert!(a.status.contains("Предпросмотр") && a.output.contains("Ctrl + T"));
    assert!(a.pending_commands.is_none() && a.history.is_empty());
}
#[tokio::test]
async fn commands_are_previewed_by_default_even_with_chat() {
    let mut a = app();
    a.input = "Громкость 50".into();
    a.submit();
    drain(&mut a).await;
    assert_eq!(a.output, "Громкость 50%");
    assert!(a.history.is_empty());
}

fn vision_request(a: &App, mode: vision::Mode) -> vision::Request {
    vision::Request {
        api: a.api.clone(),
        settings: a.cfg.for_screen(),
        mode,
        source: capture::Source::Window {
            handle: 0,
            pid: 0,
            created: 0,
            title: "Private window title".into(),
        },
        question: "Найди настройки".into(),
        previous: None,
        job: vision::Job {
            mode,
            id: a.id(),
            generation: a.gen.clone(),
            bus: a.bus.clone(),
        },
    }
}

fn reply_sse(text: &str) -> String {
    let data = serde_json::json!({"choices":[{"delta":{"content":text}}]});
    format!("data: {data}\n\ndata: [DONE]\n\n")
}

fn proposal_sse(args: &str) -> String {
    use serde_json::json;
    let mut result = String::new();
    for function in [
        json!({"name":intent::proposal::NAME, "arguments":""}),
        json!({"arguments": &args[..1]}),
        json!({"arguments": &args[1..]}),
    ] {
        let delta = json!({"tool_calls":[{"index":0,"type":"function","function":function}]});
        let chunk = json!({"choices":[{"delta":delta,"finish_reason":null}]});
        result.push_str(&format!("data: {chunk}\n\n"));
    }
    result.push_str(
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n",
    );
    result
}

#[tokio::test]
async fn groq_command_from_voice_requires_review_and_ignores_stale_events() {
    let mut a = app();
    a.cfg.use_groq();
    a.allow = true;
    a.mode = Some(Mode::Assistant);
    let (port, requests) = sequence(
        200,
        vec![
            r#"{"text":"Сколько у меня процентов звука сейчас?"}"#.into(),
            proposal_sse(r#"{"steps":[{"command":"current volume"}]}"#),
        ],
    );
    a.api.groq_test_port = Some(port);
    a.audio(vec![1200; audio::RATE]);
    drain(&mut a).await;
    assert!(a.history.is_empty() && !a.busy);
    assert_eq!(
        a.pending_commands.as_ref().unwrap().actions,
        [intent::Action::ReadVolume]
    );
    let reqs = requests.join().unwrap();
    let body = String::from_utf8_lossy(&reqs[1]);
    assert!(body.contains(intent::proposal::NAME) && body.contains("open calculator"));
    assert!(!body.contains("no access to the desktop"));
    let id = a.id();
    a.cancel();
    a.mode = Some(Mode::Assistant);
    a.bus
        .send(Event::Proposal(id, vec![intent::Action::ReadVolume]));
    a.events(&a.bus.ctx.clone());
    assert!(a.pending_commands.is_none() && !a.busy);
}

#[tokio::test]
async fn groq_proposal_respects_preview_and_live() {
    let mut a = app();
    a.cfg.use_groq();
    let response = proposal_sse(
        r#"{"steps":[{"command":"open calculator"},{"command":"set volume","percent":35}]}"#,
    );
    let (port, requests) = sequence(200, vec![response.clone(), response]);
    a.api.groq_test_port = Some(port);
    a.input = "Можно калькулятор и звук на 35%?".into();
    a.submit();
    drain(&mut a).await;
    assert!(
        a.status.contains("включите")
            && a.output.contains("Calculator")
            && a.output.contains("35%")
    );
    assert!(a.pending_commands.is_none());
    a.allow = true;
    a.mode = Some(Mode::Live);
    a.process();
    drain(&mut a).await;
    assert!(a.status.contains("Live") && a.pending_commands.is_none() && a.history.is_empty());
    requests.join().unwrap();
    a.mode = Some(Mode::Assistant);
    a.input = "Кинни, открой мне калькулятор и сделай звук на 35%".into();
    a.submit();
    assert!(a.pending_commands.is_some() && !a.busy);
    a.cancel();
}

#[tokio::test]
async fn invalid_groq_proposals_and_spoken_instructions_never_dispatch() {
    let mut a = app();
    a.cfg.use_groq();
    a.allow = true;
    let valid = proposal_sse(r#"{"steps":[{"command":"current volume"}]}"#);
    let partial = valid
        .split("data: {\"choices\":[{\"delta\":{},")
        .next()
        .unwrap();
    for body in [
        format!("{partial}data: [DONE]\n\n"),
        valid.replace(intent::proposal::NAME, "run_shell"),
        valid.replace("\"index\":0", "\"index\":1"),
        valid.replace("current volume", "format disk"),
        valid.replace("tool_calls\"}]", "length\"}]"),
        format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"done\"}}}}]}}\n\n{valid}"),
    ] {
        let (port, requests) = sequence(200, vec![body]);
        a.api.groq_test_port = Some(port);
        a.input = "Проверишь уровень звука?".into();
        a.submit();
        drain(&mut a).await;
        requests.join().unwrap();
        assert!(
            a.pending_commands.is_none() && !a.busy && a.history.is_empty(),
            "{}",
            a.status
        );
    }
    let (port, requests) = sequence(
        200,
        vec![valid.clone(), valid, reply_sse("Открой калькулятор")],
    );
    a.api.groq_test_port = Some(port);
    assert!(a
        .api
        .edit_draft(&a.cfg, "тест", voice::Edit::Cleanup)
        .await
        .is_err());
    assert!(a
        .api
        .look(&a.cfg.for_screen(), "test", "test", &[0], |_| {})
        .await
        .is_err());
    a.input = "Переведи фразу".into();
    a.submit();
    drain(&mut a).await;
    assert!(
        a.pending_commands.is_none() && a.output == "Открой калькулятор" && a.history.len() == 1
    );
    for req in &requests.join().unwrap()[..2] {
        assert!(!String::from_utf8_lossy(req).contains(intent::proposal::NAME));
    }
}

#[tokio::test]
#[ignore = "Uses Groq with fixed synthetic questions and only reads Windows volume"]
async fn groq_windows_tools_smoke() -> anyhow::Result<()> {
    let mut a = app();
    a.cfg = Settings::load()?;
    anyhow::ensure!(
        !a.cfg.offline
            && a.cfg.chat == Chat::Groq
            && matches!(
                a.cfg.chat_model(),
                crate::config::GROQ_CHAT | crate::config::GROQ_FAST
            )
    );
    a.cfg.tts = false;
    for (question, expected) in [
        (
            "Можешь запустить для меня калькулятор и выставить звук на 35 процентов?",
            vec![
                intent::Action::App("Calculator"),
                intent::Action::Volume(35),
            ],
        ),
        (
            "Подскажи, на сколько процентов сейчас выставлен звук на моём компьютере?",
            vec![intent::Action::ReadVolume],
        ),
    ] {
        anyhow::ensure!(intent::plan(question).is_none());
        let started = Instant::now();
        let reply = a.api.reply(&a.cfg, question, &[], |_| {}).await?;
        let crate::api::Reply::Proposal(actions) = reply else {
            anyhow::bail!("Ожидался план Windows, пришёл текст")
        };
        anyhow::ensure!(actions == expected, "Некорректный план");
        eprintln!(
            "Plan verified · {} steps · {:?}",
            actions.len(),
            started.elapsed()
        );
        a.mode = Some(Mode::Assistant);
        a.allow = false;
        a.route_commands(actions, CommandSource::Model);
        a.events(&a.bus.ctx.clone());
        anyhow::ensure!(a.status.contains("Предпросмотр") && a.pending_commands.is_none());
    }
    // Only this fixed, read-only operation can reach the OS.
    a.allow = true;
    a.route_commands(vec![intent::Action::ReadVolume], CommandSource::Model);
    anyhow::ensure!(a.pending_commands.is_some());
    a.confirm_commands();
    drain(&mut a).await;
    anyhow::ensure!(
        a.status.starts_with("Громкость ") && a.status.contains('%'),
        "Windows не вернула состояние звука"
    );
    eprintln!("Read-only Windows command completed");
    Ok(())
}

fn fake_action(
    _: &capture::Source,
    _: vision::Step,
    job: &vision::Job,
    _: &capture::Frame,
) -> anyhow::Result<crate::controls::Outcome> {
    assert!(job.active());
    Ok(crate::controls::Outcome::Applied(None))
}

#[tokio::test]
async fn multi_step_vision_uses_fresh_frames_and_separate_profile() {
    let (port, requests) = sequence(
        200,
        [
            r#"{"action":"press","name":"Настройки"}"#,
            r#"{"action":"toggle","name":"Звук"}"#,
            r#"{"action":"done","text":"Звук включён"}"#,
        ]
        .map(reply_sse)
        .to_vec(),
    );
    let mut a = app();
    a.cfg.chat = Chat::Off;
    a.cfg.vision_provider = Chat::Local;
    a.cfg.vision_model = "test-vision".into();
    a.cfg.local_port = port;
    a.screen.connected = true;
    let mut frames = 0;
    vision_request(&a, vision::Mode::Background)
        .advance(
            || {
                frames += 1;
                std::future::ready(Ok(capture::fixture(frames)))
            },
            fake_action,
        )
        .await
        .unwrap();
    a.events(&a.bus.ctx.clone());
    assert_eq!(frames, 3);
    assert_eq!(a.screen.log.len(), 2);
    assert!(a.screen.timing.as_ref().unwrap().contains("Кадр 3"));
    assert!(a.output.contains("Звук включён") && a.output.contains("проверьте"));
    assert!(a.history.is_empty());
    let requests = requests.join().unwrap();
    let mut images = std::collections::HashSet::new();
    for (index, req) in requests.iter().enumerate() {
        let text = std::str::from_utf8(req).unwrap();
        assert!(!text.contains("Private window title"));
        assert!(!text.to_lowercase().contains("authorization:"));
        let body: serde_json::Value =
            serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["model"], "test-vision");
        let parts = &body["messages"][1]["content"];
        let user: serde_json::Value =
            serde_json::from_str(parts[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(user["acknowledged_steps"].as_array().unwrap().len(), index);
        let url = parts[1]["image_url"]["url"].as_str().unwrap();
        assert!(url.starts_with("data:image/jpeg;base64,/9j/"));
        assert!(images.insert(url.to_owned()));
    }
}

#[tokio::test]
async fn approval_marks_the_target_only_on_the_current_frame() {
    let mut a = app();
    a.screen.connected = true;
    a.screen.mode = vision::Mode::Background;
    let job = vision_request(&a, vision::Mode::Background).job;
    let (accept, mut rx) = tokio::sync::oneshot::channel();
    job.notify(vision::Update::Picture(capture::fixture(1)));
    job.notify(vision::Update::Point(300, 420));
    job.notify(vision::Update::Confirm(vision::Approval {
        description: "test".into(),
        accept,
    }));
    a.events(&a.bus.ctx.clone());
    assert_eq!(a.screen.point, Some((300, 420)));
    assert!(a.screen.scroll_to_approval);
    assert_eq!(
        rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    );
    a.screen
        .pending
        .take()
        .unwrap()
        .accept
        .send(crate::controls::Grant::Background)
        .unwrap();
    assert_eq!(rx.try_recv(), Ok(crate::controls::Grant::Background));
    job.notify(vision::Update::Picture(capture::fixture(2)));
    a.events(&a.bus.ctx.clone());
    assert!(a.screen.point.is_none());
}

#[tokio::test]
async fn unchanged_window_stops_before_another_upload() {
    let mut a = app();
    let (port, requests) = sequence(200, vec![reply_sse(r#"{"action":"press","name":"Next"}"#)]);
    a.cfg.ollama_port = port;
    let mut frames = 0;
    let err = vision_request(&a, vision::Mode::Background)
        .advance(
            || {
                frames += 1;
                std::future::ready(Ok(capture::fixture(1)))
            },
            fake_action,
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("не изменилось"));
    assert_eq!(frames, 3);
    assert_eq!(requests.join().unwrap().len(), 1);
    a.events(&a.bus.ctx.clone());
    assert_eq!(a.screen.log.len(), 1);
}

#[tokio::test]
async fn repeat_steps_are_blocked_even_if_label_case_changes() {
    let mut a = app();
    let (port, requests) = sequence(
        200,
        [
            r#"{"action":"toggle","name":"Звук"}"#,
            r#"{"action":"toggle","name":"ЗВУК"}"#,
        ]
        .map(reply_sse)
        .to_vec(),
    );
    a.cfg.ollama_port = port;
    let mut frames = 0;
    let err = vision_request(&a, vision::Mode::Background)
        .advance(
            || {
                frames += 1;
                std::future::ready(Ok(capture::fixture(frames)))
            },
            fake_action,
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("повторила"));
    assert_eq!(requests.join().unwrap().len(), 2);
    a.events(&a.bus.ctx.clone());
    assert_eq!(a.screen.log.len(), 1);
}

#[tokio::test]
async fn guide_can_only_point_at_a_frame() {
    let mut a = app();
    let (port, requests) = sequence(
        200,
        [
            r#"{"action":"show","x":818,"y":62,"text":"Справа вверху"}"#,
            r#"{"action":"press","name":"OK"}"#,
        ]
        .map(reply_sse)
        .to_vec(),
    );
    a.cfg.ollama_port = port;
    a.screen.connected = true;
    let snap = || std::future::ready(Ok(capture::fixture(1)));
    vision_request(&a, vision::Mode::Guide)
        .advance(snap, fake_action)
        .await
        .unwrap();
    a.events(&a.bus.ctx.clone());
    assert_eq!(a.screen.point, Some((818, 62)));
    assert!(vision_request(&a, vision::Mode::Guide)
        .advance(snap, fake_action)
        .await
        .is_err());
    assert_eq!(requests.join().unwrap().len(), 2);
    assert!(a.screen.log.is_empty());
}

#[tokio::test]
async fn monitor_is_read_only_and_cancel_invalidates_consent() {
    let mut a = app();
    a.screen.connected = true;
    let mut task = vision_request(&a, vision::Mode::Background);
    task.source = capture::Source::Monitor {
        handle: 0,
        bounds: Default::default(),
        name: "fixture".into(),
    };
    let no_capture = || async { panic!("unexpected screen capture") };
    assert!(task.advance(no_capture, fake_action).await.is_err());
    let old = vision_request(&a, vision::Mode::Ask);
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    a.screen.pending = Some(vision::Approval {
        description: "test".into(),
        accept: tx,
    });
    a.cancel();
    assert!(old.advance(no_capture, fake_action).await.is_err());
    assert!(!a.screen.connected);
    assert_eq!(
        rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    );
}

#[tokio::test]
async fn vision_never_uses_cloud_in_local_mode() {
    let mut a = app();
    a.cfg.vision_provider = Chat::OpenRouter;
    a.cfg.vision_model = "cloud".into();
    let result = vision_request(&a, vision::Mode::Ask)
        .advance(|| async { panic!("no capture allowed") }, fake_action)
        .await;
    assert!(result.unwrap_err().to_string().contains("отключён"));
}

#[tokio::test]
async fn ollama_speech_is_local_and_never_executes_dictation() {
    let mut a = app();
    let (port, requests) = sequence(
        200,
        vec![
            r#"{"text":"Открой Steam."}"#.into(),
            r#"{"text":"Новый абзац. Привет!"}"#.into(),
        ],
    );
    a.cfg.speech = Speech::Ollama;
    a.cfg.ollama_port = port;
    a.cfg.paragraphs = true;
    a.mode = Some(Mode::Dictate);
    a.allow = true;
    a.audio(vec![1200; audio::RATE * 34]);
    drain(&mut a).await;
    assert_eq!(a.transcript, "Открой Steam.\n\nПривет!");
    assert!(a.output.is_empty() && a.history.is_empty() && a.voice.retry.is_none());
    let calls = requests.join().unwrap();
    assert_eq!(calls.len(), 2);
    for request in calls {
        let headers = String::from_utf8_lossy(&request[..request.len().min(600)]);
        assert!(headers.starts_with("POST /v1/audio/transcriptions "));
        assert!(!headers.to_lowercase().contains("authorization:"));
        assert!(request.windows(4).any(|p| p == b"RIFF"));
        assert!(request.windows(10).any(|p| p == b"gemma4:e4b"));
    }
    a.cfg.ollama_stt = "remote:cloud".into();
    assert!(a.cfg.check_speech().is_err());
}

#[tokio::test]
async fn standby_only_one_matching_turn_reaches_local_mock() {
    let mut a = app();
    a.cfg.use_groq();
    a.draft = a.cfg.clone();
    let make = |period: usize| {
        (0..320 * 32)
            .map(|i| {
                let t = std::f32::consts::TAU * i as f32 / period as f32;
                let h = [3., 6., 2., 8.][i / 320 / 8];
                ((2000. * t.sin() + 1500. * (t * h).sin()) * (if i < 320 * 18 { 1. } else { 0.65 }))
                    as i16
            })
            .collect::<Vec<_>>()
    };
    let keyword = make(100);
    let speaker = make(104);
    let background = make(52);
    a.voice.sample = Some(Arc::new(
        [keyword.clone(), vec![0; audio::RATE / 2], keyword.clone()].concat(),
    ));
    a.voice.sampling_mic = Some("wrong".into());
    a.learn_keyphrase();
    assert!(a.keyphrase.is_none());
    a.voice.sampling_mic = Some(a.draft.microphone.clone());
    a.learn_keyphrase();
    assert!(
        a.keyphrase.is_some() && a.voice.sample.is_none(),
        "{}",
        a.message
    );
    a.mode = Some(Mode::Live);
    a.voice.standby = true;
    a.recording = true;
    let ctx = a.bus.ctx.clone();
    let cid = a.capture_id;
    let (port, req) = server(200, r#"{"text":"Какая сейчас громкость?"}"#);
    a.api.groq_test_port = Some(port);
    let send = |a: &mut App, pcm: Vec<i16>| {
        a.bus.send(Event::SpeechStarted(cid));
        a.bus.send(Event::Audio(cid, pcm));
        a.events(&ctx);
    };
    let gen = a.id();
    send(&mut a, background.clone());
    assert!(a.id() == gen && a.voice.armed_until.is_none() && a.handle.is_none());
    send(&mut a, keyword.clone());
    assert!(a.voice.armed_until.is_some() && a.handle.is_none());
    send(&mut a, background);
    assert!(!a.busy && a.handle.is_none() && a.voice.armed_until.is_none());
    send(&mut a, keyword.clone());
    a.voice.armed_until = Some(Instant::now());
    a.events(&ctx);
    send(&mut a, vec![0; audio::RATE]);
    assert!(a.handle.is_none() && !a.busy);
    send(&mut a, keyword);
    send(&mut a, speaker);
    drain(&mut a).await;
    assert!(
        a.status.contains("Предпросмотр") && a.recording && !a.voice.armed_phrase,
        "{}",
        a.status
    );
    assert!(req
        .join()
        .unwrap()
        .starts_with(b"POST /openai/v1/audio/transcriptions "));
    assert!(a.history.is_empty() && a.pending_commands.is_none());
    a.cancel();
    assert!(!a.recording && !a.voice.standby && a.keyphrase.is_some());
    send(&mut a, make(100));
    assert!(a.handle.is_none() && a.voice.armed_until.is_none());
}

#[tokio::test]
async fn live_echo_noise_and_corrections_cannot_call_tools() {
    let mut a = app();
    a.mode = Some(Mode::Live);
    a.recording = true;
    a.allow = true;
    a.cfg.tts = true;
    a.cfg.duplex = true;
    a.cfg.speaker_mode = true;
    a.voice.last_spoken = Some((
        "Кинни, открой калькулятор и поставь громкость на 35".into(),
        Instant::now(),
    ));
    a.accept_transcript("Открой калькулятор и поставь громкость на 35!".into());
    assert!(a.status.contains("Эхо") && a.transcript.is_empty());
    a.accept_transcript("Поставь громкость на".into());
    assert!(a.status.contains("Эхо") && a.transcript.is_empty());
    // The same fragment is an unfinished request once the echo window closes.
    a.voice.last_spoken.as_mut().unwrap().1 = Instant::now() - Duration::from_secs(6);
    a.screen.connected = true;
    for question in [
        "Второй… нет, третий",
        "Открой Стим или Телеграм",
        "Поставь громкость на",
    ] {
        a.accept_transcript(question.into());
        assert!(
            a.status.contains("уточнение") && a.handle.is_none() && a.recording,
            "{question} · {}",
            a.status
        );
    }
    a.accept_transcript("Спасибо за просмотр".into());
    assert!(a.status.contains("пропущена") && a.history.is_empty() && a.screen.previous.is_none());
    a.accept_transcript("Стоп!".into());
    assert!(!a.recording && !a.screen.connected && a.stop.load(Ordering::Acquire));
    a.mode = Some(Mode::Dictate);
    a.accept_transcript("Стоп!".into());
    assert_eq!(a.transcript, "Стоп!");
}

#[tokio::test]
async fn game_quota_stops_live_and_keeps_hotkey_profile() {
    let mut a = app();
    a.cfg.use_groq();
    a.mode = Some(Mode::Live);
    a.recording = true;
    assert!(!a.accept_audio(&[]));
    for _ in 0..9 {
        assert!(a.accept_audio(&[100; 320]));
    }
    assert!(!a.accept_audio(&[100; 320]));
    assert!(!a.recording && a.stop.load(Ordering::Acquire) && a.handle.is_none());
    assert!(a.status.contains("9 запросов"));
    assert_eq!(a.cfg.speech, Speech::Groq);
}

#[tokio::test]
async fn late_partial_loses_to_a_new_live_turn() {
    let mut a = app();
    a.cfg.partials = true;
    a.mode = Some(Mode::Live);
    a.recording = true;
    let old = a.id();
    let ctx = a.bus.ctx.clone();
    a.voice.worker = Some(a.runtime.spawn(std::future::pending()));
    a.voice.partial = "громкость".into();
    a.bus.send(Event::SpeechStarted(a.capture_id));
    a.bus.send(Event::PartialText(old, "Открой Стим".into()));
    a.bus.send(Event::Transcript(old, "Открой Стим".into()));
    a.events(&ctx);
    assert!(
        a.voice.worker.is_none() && a.voice.partial.is_empty() && a.output.is_empty() && !a.busy
    );
}

#[tokio::test]
async fn partials_and_unaddressed_voice_cannot_dispatch() {
    let mut a = app();
    a.cfg.wake = true;
    a.mode = Some(Mode::Live);
    a.recording = true;
    a.screen.connected = true;
    a.accept_transcript("включи музыку".into());
    assert!(!a.busy && a.transcript.is_empty() && a.screen.previous.is_none());
    a.screen.connected = false;
    a.accept_transcript("Окей Кинни".into());
    assert!(a.voice.armed_until.is_some());
    a.accept_transcript("Громкость 50".into());
    a.events(&a.bus.ctx.clone());
    assert_eq!(a.output, "Громкость 50%");
    assert!(a.voice.armed_until.is_none());
    a.cancel();
    a.mode = Some(Mode::Dictate);
    a.recording = true;
    let id = a.id();
    a.bus.send(Event::PartialText(id, "Открой Steam".into()));
    a.events(&a.bus.ctx.clone());
    assert!(a.transcript != "Открой Steam" && a.voice.partial == "Открой Steam");
    a.release();
    a.bus.send(Event::PartialText(id, "late".into()));
    a.events(&a.bus.ctx.clone());
    assert!(a.voice.partial.is_empty());
}

#[tokio::test]
async fn retry_is_draft_only_and_edits_keep_original() {
    let mut a = app();
    let (port, first) = server(500, "{}");
    a.cfg.whisper_port = port;
    a.mode = Some(Mode::Dictate);
    a.audio(vec![900; audio::RATE]);
    drain(&mut a).await;
    first.join().unwrap();
    assert!(a.voice.retry.is_some());
    let (port, second) = server(200, r#"{"text":"Привет"}"#);
    a.cfg.whisper_port = port;
    let (tx, rx) = mpsc::channel();
    a.target = Some(tx);
    a.retry_dictation();
    drain(&mut a).await;
    second.join().unwrap();
    assert!(rx.try_recv().is_err());
    assert_eq!(a.transcript, "Привет");
    let (port, third) = sequence(200, vec![reply_sse("Hello")]);
    a.cfg.ollama_port = port;
    a.edit_draft(voice::Edit::English);
    drain(&mut a).await;
    third.join().unwrap();
    assert_eq!(a.voice.original.as_deref(), Some("Привет"));
    assert_eq!(a.transcript, "Hello");
    assert!(a.history.is_empty() && a.voice.retry.is_none());
}

#[tokio::test]
async fn wav_import_waits_for_confirmation_and_keeps_draft() {
    let mut a = app();
    let path = std::env::temp_dir().join(format!("zero-model-{}-import.wav", std::process::id()));
    std::fs::write(&path, audio::wav(&vec![900; audio::RATE], false).unwrap()).unwrap();
    a.load_wav(path.clone());
    drain(&mut a).await;
    std::fs::remove_file(path).unwrap();
    assert!(a.transcript.is_empty() && a.voice.imported.is_some());
    let (port, request) = server(200, r#"{"text":"Открой Steam"}"#);
    a.cfg.whisper_port = port;
    a.allow = true;
    a.transcribe_file();
    drain(&mut a).await;
    assert_eq!(a.transcript, "Открой Steam");
    assert!(a.output.is_empty() && a.history.is_empty() && a.voice.imported.is_none());
    request.join().unwrap();
}

#[tokio::test]
async fn dictation_limit_keeps_recording_until_confirmed() {
    let mut a = app();
    a.mode = Some(Mode::Dictate);
    a.recording = true;
    let (tx, rx) = mpsc::channel();
    a.target = Some(tx);
    a.audio(vec![0; audio::DICTATION_LIMIT]);
    assert!(a.voice.imported.is_some() && !a.recording && !a.busy);
    assert!(a.target.is_none() && rx.try_recv().is_err());
    a.cancel();
    assert!(a.voice.imported.is_none());
}

#[tokio::test]
async fn late_audio_and_expired_wake_do_not_start_new_requests() {
    let mut a = app();
    a.cfg.wake = true;
    a.mode = Some(Mode::Live);
    a.recording = true;
    let ctx = a.bus.ctx.clone();
    a.accept_transcript("Okay, Kinny!".into());
    a.voice.armed_until = Some(Instant::now());
    a.bus.send(Event::SpeechStarted(a.capture_id));
    a.events(&ctx);
    a.accept_transcript("Открой Steam".into());
    a.events(&ctx);
    assert!(a.output.is_empty() && a.transcript.is_empty() && !a.busy);
    let cid = a.capture_id;
    let id = a.id();
    a.cancel();
    a.bus.send(Event::MicSample(id, vec![3200; audio::RATE]));
    a.bus
        .send(Event::PartialAudio(cid, vec![3200; audio::RATE]));
    a.bus.send(Event::Audio(cid, vec![3200; audio::RATE]));
    a.events(&ctx);
    assert!(a.voice.sample.is_none() && a.voice.worker.is_none() && !a.busy);
}

#[tokio::test]
async fn russian_silence_is_never_inserted_or_sent_to_chat() {
    let mut a = app();
    let (port, requests) = sequence(
        200,
        vec![
            r#"{"text":"[Тишина]"}"#.into(),
            r#"{"text":"[ ТИШИНА ]"}"#.into(),
            r#"{"text":"Слово [Тишина] в середине"}"#.into(),
        ],
    );
    a.cfg.whisper_port = port;
    a.mode = Some(Mode::Dictate);
    let (tx, rx) = mpsc::channel();
    a.target = Some(tx);
    a.audio(vec![1200; audio::RATE]);
    a.handle.take().unwrap().await.unwrap();
    a.events(&a.bus.ctx.clone());
    assert!(rx.try_recv().is_err(), "silence reached the target");
    assert!(!a.busy && a.transcript.is_empty() && a.voice.retry.is_some());
    a.cancel();
    a.cfg.chat = Chat::Off;
    a.mode = Some(Mode::Live);
    a.recording = true;
    a.audio(vec![1200; audio::RATE]);
    drain(&mut a).await;
    assert!(a.recording && a.transcript.is_empty() && a.status.contains("продолжаю слушать"));
    assert_eq!(
        a.api.transcribe(&a.cfg, &[900; audio::RATE]).await.unwrap(),
        "Слово [Тишина] в середине"
    );
    requests.join().unwrap();
}

#[tokio::test]
async fn quiet_live_continues_and_caps_are_checked() {
    let mut a = app();
    a.mode = Some(Mode::Live);
    a.recording = true;
    let (port, first) = server(200, r#"{"text":"[silence]"}"#);
    a.cfg.whisper_port = port;
    a.audio(vec![1200; audio::RATE]);
    drain(&mut a).await;
    first.join().unwrap();
    assert!(a.recording && !a.busy && a.transcript.is_empty() && a.history.is_empty());
    a.cfg.speech = Speech::Ollama;
    let (port, check) = server(200, r#"{"capabilities":["completion","vision","audio"]}"#);
    a.cfg.ollama_port = port;
    assert!(a
        .api
        .audio_model(&a.cfg)
        .await
        .unwrap()
        .contains("Аудио поддерживается"));
    let request = check.join().unwrap();
    assert!(request.starts_with(b"POST /api/show "));
    assert!(!request.windows(4).any(|part| part == b"RIFF"));
    let (port, check) = server(200, r#"{"capabilities":["completion","vision"]}"#);
    a.cfg.ollama_port = port;
    assert!(a.api.audio_model(&a.cfg).await.is_err());
    check.join().unwrap();
}

#[tokio::test]
async fn pending_key_is_not_silently_discarded_by_save() {
    let mut a = app();
    a.config_open = true;
    a.draft.use_groq();
    // Keep this test unable to write a real user profile even if the guard regresses.
    a.draft.assistant_key = a.draft.dictate_key;
    a.services[0] = "test-only".into();
    a.save();
    assert!(a.config_open && a.cfg.offline);
    assert_eq!(a.services[0], "test-only");
    assert!(a.message.contains("Записать") && !a.message.contains("test-only"));
}

#[tokio::test]
async fn groq_voice_chat_and_catalog_on_loopback() {
    use crate::config::{GROQ_CHAT, GROQ_STT, GROQ_VISION};
    let mut a = app();
    a.cfg.use_groq();
    a.cfg.whisper_managed = true;
    let (port, requests) = sequence(
        200,
        vec![
            format!(
                r#"{{"data":[{{"id":"{GROQ_CHAT}"}},{{"id":"{GROQ_STT}"}},{{"id":"{GROQ_VISION}"}}]}}"#
            ),
            r#"{"text":"Открой калькулятор"}"#.into(),
            "data: {\"choices\":[{\"delta\":{\"content\":\"Привет\"}}]}\n\ndata: [DONE]\n\n".into(),
        ],
    );
    a.api.groq_test_port = Some(port);
    a.draft = a.cfg.clone();
    a.fetch_models(false);
    drain(&mut a).await;
    assert!(a.message.contains("есть в каталоге"), "{}", a.message);
    a.mode = Some(Mode::Dictate);
    a.audio(vec![1200; audio::RATE * 30]);
    drain(&mut a).await;
    assert_eq!(a.transcript, "Открой калькулятор");
    assert!(a.history.is_empty() && a.output.is_empty());
    a.input = "Как дела?".into();
    a.submit();
    drain(&mut a).await;
    assert_eq!(a.output, "Привет");
    let received = requests.join().unwrap();
    for req in &received {
        assert!(String::from_utf8_lossy(&req[..req.len().min(512)])
            .to_ascii_lowercase()
            .contains("authorization: bearer test-only"));
    }
    assert!(received[0].starts_with(b"GET /openai/v1/models "));
    let stt = String::from_utf8_lossy(&received[1]);
    assert!(stt.starts_with("POST /openai/v1/audio/transcriptions "));
    assert!(
        stt.contains(GROQ_STT)
            && stt.contains("RIFF")
            && stt.contains("name=\"language\"\r\n\r\nru")
    );
    let chat = String::from_utf8_lossy(&received[2]);
    assert!(chat.starts_with("POST /openai/v1/chat/completions "));
    assert!(chat.contains(GROQ_CHAT) && chat.contains("Как дела?"));
    assert!(!chat.contains("калькулятор"));
}

#[tokio::test]
async fn groq_quota_keeps_dictation_for_manual_retry() {
    let mut a = app();
    a.cfg.use_groq();
    let (port, request) = server(429, "{}");
    a.api.groq_test_port = Some(port);
    a.mode = Some(Mode::Dictate);
    a.audio(vec![1200; audio::RATE]);
    drain(&mut a).await;
    assert!(a.status.contains("Лимит"), "{}", a.status);
    assert!(a.voice.retry.is_some() && a.history.is_empty() && a.transcript.is_empty());
    assert!(request
        .join()
        .unwrap()
        .starts_with(b"POST /openai/v1/audio/transcriptions "));
    a.cfg.offline = true;
    assert!(a
        .api
        .models(&a.cfg)
        .await
        .unwrap_err()
        .to_string()
        .contains("локальные"));
    assert!(a
        .api
        .transcribe(&a.cfg, &[1; 16])
        .await
        .unwrap_err()
        .to_string()
        .contains("отключено"));
}

#[tokio::test]
async fn whisper_auto_language_and_vocabulary() {
    let mut a = app();
    let (port, request) = server(200, r#"{"text":"Kinny"}"#);
    a.cfg.whisper_port = port;
    a.cfg.language.clear();
    a.cfg.dictionary = "Kinny, Zero Model".into();
    assert_eq!(
        a.api.transcribe(&a.cfg, &[900; audio::RATE]).await.unwrap(),
        "Kinny"
    );
    let bytes = request.join().unwrap();
    let body = String::from_utf8_lossy(&bytes);
    assert!(body.contains("name=\"language\"\r\n\r\nauto"));
    assert!(body.contains("name=\"prompt\"\r\n\r\nKinny, Zero Model"));
    assert!(body.starts_with("POST /inference "));
    assert!(!body.to_ascii_lowercase().contains("authorization:"));
}

fn groq_fixture() -> anyhow::Result<(Settings, Vec<i16>)> {
    let profile = Settings::load()?;
    anyhow::ensure!(
        !profile.offline && profile.speech == Speech::Groq && profile.chat == Chat::Groq,
        "Сначала выберите Groq для речи и чата"
    );
    anyhow::ensure!(
        std::env::var("ZERO_GROQ_PIPER").as_deref() == Ok("1"),
        "Подтвердите синтетический WAV по инструкции в карте проекта"
    );
    // Never send the personal vocabulary, microphone, history or screen in this test.
    let mut s = Settings::default();
    s.use_groq();
    anyhow::ensure!(
        profile.groq_chat == s.groq_chat
            && matches!(
                profile.groq_stt.as_str(),
                crate::config::GROQ_STT | "whisper-large-v3"
            ),
        "Для проверки нужны модели игрового профиля"
    );
    s.groq_stt = profile.groq_stt;
    let pcm = audio::import_wav(std::path::Path::new("target/ru-test.wav"))?;
    anyhow::ensure!(pcm.len() == 189_290, "Неожиданная длина тестовой фразы");
    Ok((s, pcm))
}

async fn measure_groq_speech(api: &Api, s: &Settings, pcm: &[i16]) -> anyhow::Result<bool> {
    let start = Instant::now();
    let text = voice::dictate(api, s, pcm, |_| {}).await?.to_lowercase();
    let reference = "радуга атмосферное оптическое и метеорологическое явление наблюдаемое при освещении ярким источником света множества водяных капель";
    let words = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>();
    let differences = reference
        .split_whitespace()
        .zip(&words)
        .enumerate()
        .filter_map(|(i, (a, b))| (a != *b).then_some(i + 1))
        .collect::<Vec<_>>();
    let matched = words.len().min(15) - differences.len();
    eprintln!(
        "{} · {:?} · {matched}/15 reference words in position, {} total · mismatches {differences:?}",
        s.groq_stt,
        start.elapsed(),
        words.len()
    );
    Ok(matched >= 13 && words.len() == 15)
}

#[tokio::test]
#[ignore = "Compares Groq Turbo and full V3 with a synthetic Piper sample"]
async fn groq_whisper_comparison() -> anyhow::Result<()> {
    let (mut s, pcm) = groq_fixture()?;
    let api = Api::new()?;
    let ids = api.models(&s).await?;
    let mut passed = true;
    for model in [crate::config::GROQ_STT, "whisper-large-v3"] {
        anyhow::ensure!(ids.iter().any(|id| id == model), "Нет модели {model}");
        s.groq_stt = model.into();
        passed &= measure_groq_speech(&api, &s, &pcm).await?;
    }
    anyhow::ensure!(passed, "Проверьте распознавание тестовой фразы");
    Ok(())
}

#[tokio::test]
#[ignore = "Sends a synthetic Piper sample and a fixed question to Groq, see CODE_MAP_RU"]
async fn groq_speech_chat_smoke() -> anyhow::Result<()> {
    let (s, pcm) = groq_fixture()?;
    let api = Api::new()?;
    let speech_ok = measure_groq_speech(&api, &s, &pcm).await?;
    let start = Instant::now();
    let mut first = None;
    let answer = api
        .reply(
            &s,
            "Сколько будет 19 плюс 23? Ответь только цифрами.",
            &[],
            |_| {
                first.get_or_insert_with(|| start.elapsed());
            },
        )
        .await?;
    let answer = answer.into_text()?;
    eprintln!("Groq · first text {first:?} · total {:?}", start.elapsed());
    anyhow::ensure!(
        answer.trim().trim_end_matches('.') == "42",
        "Неожиданный ответ чата"
    );
    anyhow::ensure!(speech_ok, "Проверьте распознавание тестовой фразы");
    Ok(())
}

#[tokio::test]
#[ignore = "requires whisper.cpp b5907 and two synthetic WAV files, see CODE_MAP_RU"]
async fn installed_whisper_smoke() {
    let mut a = app();
    if std::env::var_os("ZERO_VERIFY_PROFILE").is_some() {
        a.cfg = Settings::load().unwrap();
        assert!(a.cfg.offline && a.cfg.whisper_managed && a.cfg.preview);
        assert_eq!(a.cfg.speech, Speech::Whisper);
        assert_eq!(a.cfg.chat, Chat::Ollama);
        assert_eq!(a.cfg.language, "ru");
        eprintln!("Local profile verified");
    } else {
        a.cfg.whisper_managed = true;
        a.cfg.whisper_cpu = std::env::var_os("ZERO_TEST_CPU").is_some();
    }
    let mut results = Vec::new();
    for lang in ["ru", "ru", "en", ""] {
        let file = if lang == "ru" {
            "target/ru-test.wav"
        } else {
            "target/voice-test.wav"
        };
        let pcm = audio::import_wav(std::path::Path::new(file)).unwrap();
        a.cfg.language = lang.into();
        let t = Instant::now();
        let text = voice::dictate(&a.api, &a.cfg, &pcm, |_| {}).await.unwrap();
        eprintln!("{lang:?} {:?} {text}", t.elapsed());
        results.push((lang, text.to_lowercase()));
    }
    assert!(a.api.audio_model(&a.cfg).await.unwrap().contains("готов"));
    a.api.reset_whisper();
    for (lang, lower) in results {
        if lang == "ru" {
            let reference="радуга атмосферное оптическое и метеорологическое явление наблюдаемое при освещении ярким источником света множества водяных капель";
            let words: Vec<_> = lower
                .split(|c: char| !c.is_alphabetic())
                .filter(|w| !w.is_empty())
                .collect();
            assert_eq!(words.len(), reference.split_whitespace().count());
            let differences: Vec<_> = reference
                .split_whitespace()
                .zip(words)
                .filter(|(want, got)| want != got)
                .collect();
            eprintln!("Russian reference differences (expected, actual): {differences:?}");
            // Turbo Q5 drops the soft sign in the final word of this Piper clip.
            // Count this as an error, even when the pipeline test passes.
            assert!(differences.is_empty() || differences == [("капель", "капел")]);
        } else {
            assert!(lower.contains("calculator") && lower.contains("green"));
        }
    }
}

#[tokio::test]
#[ignore = "needs a running local Ollama model and the synthetic WAV described in CODE_MAP_RU"]
async fn installed_ollama_smoke() {
    let mut a = app();
    a.cfg.speech = Speech::Ollama;
    a.cfg.language = "en".into();
    let model = std::env::var("ZERO_TEST_MODEL").unwrap_or_else(|_| "gemma4:e4b".into());
    if std::env::var_os("ZERO_VERIFY_PROFILE").is_some() {
        let profile = Settings::load().unwrap();
        assert!(profile.offline && profile.preview);
        assert_eq!(profile.speech, Speech::Ollama);
        assert_eq!(profile.chat, Chat::Ollama);
        assert_eq!(profile.for_screen().chat, Chat::Ollama);
        assert_eq!(profile.speech_model(), model);
        assert_eq!(profile.chat_model(), model);
        assert_eq!(profile.for_screen().chat_model(), model);
        assert_eq!(profile.ollama_port, 11434);
        assert_eq!(profile.language, "ru");
        a.cfg = profile;
        a.cfg.language = "en".into();
        eprintln!("Local profile verified");
    } else {
        a.cfg.ollama_stt = model.clone();
        a.cfg.ollama = model.clone();
    }
    assert!(a.api.models(&a.cfg).await.unwrap().contains(&model));
    eprintln!("{}", a.api.audio_model(&a.cfg).await.unwrap());
    let t = Instant::now();
    let pcm = audio::import_wav(std::path::Path::new("target/voice-test.wav")).unwrap();
    let text = voice::dictate(&a.api, &a.cfg, &pcm, |_| {}).await.unwrap();
    eprintln!("Speech {:?} · {text}", t.elapsed());
    assert!(text.to_lowercase().contains("calculator") && text.to_lowercase().contains("green"));
    a.cfg.language = "ru".into();
    let t = Instant::now();
    let pcm = audio::import_wav(std::path::Path::new("target/ru-test.wav")).unwrap();
    let russian = voice::dictate(&a.api, &a.cfg, &pcm, |_| {})
        .await
        .unwrap()
        .to_lowercase();
    eprintln!(
        "Russian {:?} · {} chars",
        t.elapsed(),
        russian.chars().count()
    );
    let reference="радуга атмосферное оптическое и метеорологическое явление наблюдаемое при освещении ярким источником света множества водяных капель";
    let tokens: Vec<_> = russian
        .split(|c: char| !c.is_alphabetic())
        .filter(|x| !x.is_empty())
        .collect();
    let hits = reference
        .split_whitespace()
        .filter(|word| tokens.contains(word))
        .count();
    eprintln!(
        "Russian reference words present {hits}/15, output words {}",
        tokens.len()
    );
    let t = Instant::now();
    let ru = a
        .api
        .edit_draft(&a.cfg, &text, voice::Edit::Russian)
        .await
        .unwrap();
    eprintln!("Translation {:?} · {ru}", t.elapsed());
    assert!(ru.to_lowercase().contains("калькулятор"));
    let t = Instant::now();
    vision::probe(&a.api, &a.cfg).await.unwrap();
    eprintln!("Color bars {:?}", t.elapsed());
    for word in ["радуга", "атмосферное", "капель"] {
        assert!(tokens.contains(&word), "Missing {word}");
    }
}

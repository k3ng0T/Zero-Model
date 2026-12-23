use super::*;
use std::sync::mpsc as events;
fn fixture(provider: Provider) -> (Turn, events::Receiver<Event>) {
    let (tx, rx) = events::channel();
    (
        Turn {
            profile: Profile {
                provider,
                workspace: "workspace-1".into(),
                ..Default::default()
            },
            id: 1,
            gen: Arc::new(AtomicU64::new(1)),
            bus: Bus {
                tx,
                ctx: Default::default(),
            },
            history: vec![("one".into(), "two".into())],
            english: false,
            frame: None,
            play: false,
            volume: 100,
            stop: Arc::new(AtomicBool::new(false)),
        },
        rx,
    )
}

#[test]
fn fixed_hosts_and_distinct_frame_formats() {
    for provider in [Provider::OpenAI, Provider::Gemini, Provider::Qwen] {
        let (mut t, _) = fixture(provider);
        let url = t.profile.endpoint().unwrap();
        assert!(url.starts_with("wss://") && !url.contains("key="));
        let event = t.image_event(&[1, 2, 3]);
        match provider {
            Provider::OpenAI => assert_eq!(
                event["item"]["content"][0]["image_url"],
                "data:image/jpeg;base64,AQID"
            ),
            Provider::Qwen => assert_eq!(event["image"], "AQID"),
            Provider::Gemini => assert_eq!(event["realtimeInput"]["video"]["data"], "AQID"),
            _ => unreachable!(),
        }
        t.profile.openai = "x&key=foo".into();
        t.profile.gemini = "a/b".into();
        t.profile.workspace = "x.untrusted".into();
        assert!(t.profile.endpoint().is_err())
    }
    assert!(Profile::default().endpoint().is_err())
}

#[test]
fn mic_gates_start_streams_before_end_and_bounds_backlog() {
    let (t, rx) = fixture(Provider::OpenAI);
    let mut m = Mic::new(t.bus, 17);
    let pcm = vec![4; audio::RATE / 2 + 1];
    m.push(&pcm[..800]).unwrap();
    assert!(rx.try_recv().is_err());
    m.push(&pcm).unwrap();
    let Event::DirectInput(17, mut stream) = rx.recv().unwrap() else {
        panic!()
    };
    let Some(Chunk::Pcm(start)) = stream.blocking_recv() else {
        panic!()
    };
    assert_eq!(start.len(), audio::RATE / 5);
    m.finish(&pcm, true).unwrap();
    let mut all = start;
    while let Some(chunk) = stream.blocking_recv() {
        match chunk {
            Chunk::Pcm(v) => all.extend(v),
            Chunk::End => break,
            _ => panic!(),
        }
    }
    assert_eq!(all, pcm);
    assert!(stream.blocking_recv().is_none());
    m.finish(&[], false).unwrap();
    assert!(rx.try_recv().is_err());
    assert!(m.push(&vec![0; audio::RATE * 8]).is_err());
}

#[test]
fn voice_fragments_and_tool_rejection() {
    let mut r = Reply::default();
    let mut audio = String::new();
    for v in [
        json!({"type":"response.audio.delta","delta":"a"}),
        json!({"type":"response.output_audio.delta","delta":"b"}),
        json!({"serverContent":{"modelTurn":{"parts":[{"inlineData":{"mimeType":"audio/pcm;rate=24000","data":"c"}}]}}}),
    ] {
        assert!(!r
            .consume(&v, v.get("serverContent").is_some(), |s| {
                audio.push_str(s);
                Ok(())
            })
            .unwrap());
    }
    assert_eq!(audio, "abc");
    for v in [
        json!({"type":"response.function_call_arguments.delta"}),
        json!({"type":"response.done","response":{"status":"failed"}}),
        json!({"toolCall":{}}),
    ] {
        assert!(r
            .consume(&v, v.get("toolCall").is_some(), |_| panic!())
            .is_err());
    }
}

async fn dialogue(provider: Provider, broken: bool) -> Result<Option<(String, String)>> {
    let (turn, events) = fixture(provider);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        let setup = receive(&mut socket).await.unwrap();
        assert!(setup.to_string().contains("one") && !setup.to_string().contains("\"tools\""));
        let gemini = provider == Provider::Gemini;
        if gemini {
            assert_eq!(
                setup["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"],
                true
            );
            send(&mut socket, json!({"setupComplete":{}}))
                .await
                .unwrap();
            assert!(
                receive(&mut socket).await.unwrap()["realtimeInput"]["activityStart"].is_object()
            );
        } else {
            assert_eq!(setup["type"], "session.update");
            send(&mut socket, json!({"type":"session.updated"}))
                .await
                .unwrap();
        }
        let input = receive(&mut socket).await.unwrap();
        let data = if gemini {
            &input["realtimeInput"]["audio"]["data"]
        } else {
            &input["audio"]
        };
        assert_eq!(
            STANDARD.decode(data.as_str().unwrap()).unwrap().len(),
            if provider == Provider::OpenAI {
                9600
            } else {
                6400
            }
        );
        if gemini {
            assert!(
                receive(&mut socket).await.unwrap()["realtimeInput"]["activityEnd"].is_object()
            );
            send(&mut socket,json!({"serverContent":{"inputTranscription":{"text":"проверка"},"outputTranscription":{"text":"раз "}}})).await.unwrap();
            send(
                &mut socket,
                json!({"serverContent":{"outputTranscription":{"text":"два"},"turnComplete":true}}),
            )
            .await
            .unwrap();
        } else {
            assert_eq!(
                receive(&mut socket).await.unwrap()["type"],
                "input_audio_buffer.commit"
            );
            assert_eq!(
                receive(&mut socket).await.unwrap()["type"],
                "response.create"
            );
            let kind = if provider == Provider::OpenAI {
                "response.output_text.delta"
            } else {
                "response.text.delta"
            };
            send(&mut socket, json!({"type":kind,"delta":"раз "}))
                .await
                .unwrap();
            if broken {
                socket.close(None).await.unwrap();
                return;
            }
            send(&mut socket, json!({"type":kind,"delta":"два"}))
                .await
                .unwrap();
            send(
                &mut socket,
                json!({"type":"response.done","response":{"status":"completed"}}),
            )
            .await
            .unwrap();
            send(&mut socket,json!({"type":"conversation.item.input_audio_transcription.completed","transcript":"проверка"})).await.unwrap();
        }
    });
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}"))
        .await
        .unwrap();
    let (tx, rx) = mpsc::channel(2);
    tx.try_send(Chunk::Pcm(vec![42; 3200])).unwrap();
    tx.try_send(Chunk::End).unwrap();
    let outcome = timeout(Duration::from_secs(4), turn.exchange(ws, rx))
        .await
        .unwrap();
    server.await.unwrap();
    let mut text = String::new();
    for event in events.try_iter() {
        match event {
            Event::Delta(1, s) => text.push_str(&s),
            Event::DirectText(1, _) => {}
            _ => panic!("unexpected side effect"),
        }
    }
    assert_eq!(text, if broken { "раз " } else { "раз два" });
    outcome
}
#[tokio::test]
async fn all_three_profiles_exchange_audio_and_deltas_on_loopback() {
    for p in [Provider::OpenAI, Provider::Gemini, Provider::Qwen] {
        let pair = dialogue(p, false).await.unwrap().unwrap();
        assert_eq!(pair, ("проверка".into(), "раз два".into()));
    }
}
#[tokio::test]
async fn interrupted_answer_is_not_success_and_next_socket_is_fresh() {
    assert!(dialogue(Provider::OpenAI, true).await.is_err());
    assert!(dialogue(Provider::OpenAI, false).await.is_ok());
}

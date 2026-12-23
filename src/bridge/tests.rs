use super::*;
#[test]
fn pending_operations_cannot_inherit_local_results_or_leak_text() {
    let l = Link::default();
    l.grant(Access::Screen);
    l.queue("job", Work::Task("never-store-this".into()))
        .unwrap();
    l.end("reported");
    assert!(l.pending().is_some());
    l.claim("job").unwrap();
    l.end("error");
    let listing = request(&l, "tasks", json!({})).to_string();
    assert!(
        listing.contains("screen_task")
            && listing.contains("elapsed_ms")
            && listing.contains("error")
    );
    assert!(!listing.contains("never-store-this"));
}
#[test]
fn catalog_has_no_side_effects() {
    assert_eq!(plan("громкость 35").unwrap()["execution"], false);
    assert!(plan("открой C:\\test.exe").is_err());
}
use super::protocol::call;
fn request(l: &Link, name: &str, args: Value) -> Value {
    call(Some(l), name, &args).unwrap()
}
#[test]
fn client_work_is_bounded_deduplicated_and_revocable() {
    let l = Link::default();
    let plan = json!({"operation_id":"test1","text":"громкость 35"});
    assert!(call(Some(&l), "act", &plan).is_err());
    request(
        &l,
        "set_mode",
        json!({"operation_id":"grant","mode":"commands"}),
    );
    assert!(l.claim("wrong").is_none());
    assert!(matches!(
        l.claim("grant"),
        Some(Work::Mode(Access::Commands))
    ));
    l.grant(Access::Commands);
    l.end("granted");
    request(&l, "act", plan.clone());
    assert!(call(
        Some(&l),
        "run_task",
        &json!({"operation_id":"test2","text":"громкость 35"})
    )
    .is_err());
    assert!(!l.running_plan());
    l.once(true);
    assert!(l.claim("test1").is_some() && l.running_plan());
    let gen = Arc::new(std::sync::atomic::AtomicU64::new(9));
    l.bind(gen.clone(), 9).unwrap();
    request(&l, "stop", json!({}));
    assert_eq!(gen.load(std::sync::atomic::Ordering::Acquire), 10);
    assert!(!l.running_plan());
    l.end("cancelled");
    l.tick(&egui::Context::default());
    l.grant(Access::Commands);
    assert!(call(Some(&l), "act", &plan).is_err());
}
#[test]
fn only_the_approved_frame_is_readable_once() {
    let l = Link::default();
    l.grant(Access::Screen);
    let args = json!({"operation_id":"pic"});
    request(&l, "observe", args.clone());
    assert!(l.image("pic", b"private").is_err());
    assert_eq!(
        request(&l, "task_status", args.clone())["content"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    l.claim("pic").unwrap();
    assert!(l.image("another", b"private").is_err());
    l.image("pic", b"private").unwrap();
    l.end("image_ready");
    assert_eq!(
        request(&l, "task_status", args.clone())["content"][1]["type"],
        "image"
    );
    assert_eq!(
        request(&l, "task_status", args)["content"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!request(&l, "tasks", json!({}))
        .to_string()
        .contains("private"));
}
#[test]
fn protocol_rejects_invalid_args_commands_and_cross_scope_reads() {
    let l = Link::default();
    l.grant(Access::Screen);
    for (method, args) in [
        ("point", json!({"operation_id":"test","x":-1,"y":3})),
        ("observe", json!({"operation_id":"test","source":"desktop"})),
        ("observe", json!({"operation_id":""})),
        ("act", json!({"operation_id":"test","text":"scroll down"})),
        ("set_mode", json!({"operation_id":"test","mode":"admin"})),
        (
            "run_task",
            json!({"operation_id":"test","text":"x".repeat(321)}),
        ),
        ("stop", json!({"ignore":true})),
    ] {
        assert!(call(Some(&l), method, &args).is_err(), "{method}")
    }
    assert!(!l.active());
    l.queue("expired", Work::Observe).unwrap();
    l.state().pending.as_mut().unwrap().until = Instant::now();
    assert!(l.claim("expired").is_none());
}
#[test]
fn oversized_stdio_line_does_not_consume_following_message() {
    let mut input = vec![b'a'; 70000];
    input.extend_from_slice(b"\n{\"jsonrpc\":\"2.0\",\"method\":\"ping\",\"id\":2}\n");
    let mut output = Vec::new();
    serve(input.as_slice(), &mut output, None).unwrap();
    let rows = String::from_utf8(output).unwrap();
    assert_eq!(rows.lines().count(), 2);
    assert!(rows.lines().next().unwrap().contains("-32600"));
    assert!(rows.lines().last().unwrap().contains("\"result\""));
}
#[test]
fn interactive_mcp_advertises_nine_tools_and_respects_initialization() {
    let link = Link::default();
    let stream=[
        json!({"jsonrpc":"2.0","method":"initialize","params":{"protocolVersion":"2025-06-18"},"id":0}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","method":"tools/list","id":1}),
        json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"set_mode","arguments":{"operation_id":"ask","mode":"commands"}},"id":2})
    ].map(|v|v.to_string()).join("\n");
    let mut output = vec![];
    serve(stream.as_bytes(), &mut output, Some(link.clone())).unwrap();
    let rows = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(rows[1]["result"]["tools"].as_array().unwrap().len(), 9);
    assert!(link.pending().is_some() && link.state().access == Access::Preview);
}

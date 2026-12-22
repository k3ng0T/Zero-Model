use super::*;
const VERSION: &str = "2025-11-25";
const MAX_LINE: usize = 65536;
const TOOLS: [(&str, &str, &[&str]); 9] = [
    (
        "decide",
        "Preview a local catalog phrase without execution",
        &["text"],
    ),
    (
        "tasks",
        "List operation IDs and states for this connection only",
        &[],
    ),
    (
        "task_status",
        "Read status and consume an approved image once",
        &["operation_id"],
    ),
    ("stop", "Cancel current client work and revoke access", &[]),
    (
        "set_mode",
        "Ask the desktop user for preview, commands or screen mode",
        &["operation_id", "mode"],
    ),
    (
        "run_task",
        "Request a local plan in commands mode or a selected-window task in screen mode",
        &["operation_id", "text"],
    ),
    (
        "act",
        "Ask the user to review a typed catalog plan",
        &["operation_id", "text"],
    ),
    (
        "observe",
        "Ask to receive one already displayed frame of the chosen source",
        &["operation_id"],
    ),
    (
        "point",
        "Ask to mark the displayed frame, coordinates 0..1000. No mouse input",
        &["operation_id", "x", "y"],
    ),
];
fn schema(name: &str) -> Value {
    match name {
        "mode" => json!({"type":"string","enum":["preview","commands","screen"]}),
        "x" | "y" => json!({"type":"integer","minimum":0,"maximum":1000}),
        "operation_id" => json!({"type":"string","pattern":"^[A-Za-z0-9_-]{1,64}$"}),
        _ => json!({"type":"string","minLength":1,"maxLength":320}),
    }
}
fn list(interactive: bool) -> Value {
    let mut tools = vec![];
    for (name, description, fields) in TOOLS {
        if !interactive && !matches!(name, "decide" | "stop" | "tasks" | "task_status") {
            continue;
        }
        let mut props = json!({});
        for f in fields {
            props[*f] = schema(f)
        }
        tools.push(json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":props,"additionalProperties":false,"required":fields}}));
    }
    json!({"tools":tools})
}
fn content(value: Value) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}],"isError":false})
}
pub(super) fn call(link: Option<&Link>, name: &str, args: &Value) -> Result<Value> {
    let fields = TOOLS
        .iter()
        .find(|t| t.0 == name)
        .context("Unknown tool")?
        .2;
    let object = args.as_object().context("Expected arguments object")?;
    ensure!(
        object.len() == fields.len() && fields.iter().all(|f| object.contains_key(*f)),
        "Unexpected arguments"
    );
    let id = args["operation_id"].as_str().unwrap_or("");
    if fields.contains(&"operation_id") {
        ensure!(
            (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)),
            "Invalid operation_id"
        )
    }
    let text = args["text"].as_str().unwrap_or("");
    if fields.contains(&"text") {
        ensure!(crate::vision::valid_arg(text, 320), "Invalid text")
    }
    if name == "decide" {
        return plan(text).map(content);
    }
    if name == "stop" {
        if let Some(l) = link {
            l.stop(false)
        }
        return Ok(content(json!({"state":"stop_requested"})));
    }
    if name == "tasks" && link.is_none() {
        return Ok(content(json!({})));
    }
    let link = link.context("Interactive window required")?;
    let work = match name {
        "tasks" => return Ok(content(json!(link.state().history))),
        "task_status" => {
            let mut s = link.state();
            let mut status = s.history.get(id).context("Unknown operation")?.state;
            if s.image
                .as_ref()
                .is_some_and(|p| p.0 == id && Instant::now() >= p.1)
            {
                s.image = None;
                s.transition(id, "expired");
                status = "expired";
            }
            let mut r = content(json!({"operation_id":id,"state":status}));
            if status == "image_ready" && s.image.as_ref().is_some_and(|p| p.0 == id) {
                let (_, until, data) = s.image.take().unwrap();
                if until > Instant::now() {
                    r["content"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"type":"image","data":data,"mimeType":"image/jpeg"}));
                }
                s.transition(id, "consumed");
            }
            return Ok(r);
        }
        "set_mode" => Work::Mode(match args["mode"].as_str() {
            Some("commands") => Access::Commands,
            Some("screen") => Access::Screen,
            Some("preview") => Access::Preview,
            _ => bail!("Unknown mode"),
        }),
        "observe" => Work::Observe,
        "point" => {
            let axis = |s: &str| {
                args[s]
                    .as_u64()
                    .filter(|v| *v <= 1000)
                    .map(|v| v as u16)
                    .context("Invalid coordinate")
            };
            Work::Point(axis("x")?, axis("y")?)
        }
        "run_task" if link.state().access == Access::Screen => Work::Task(text.into()),
        "run_task" | "act" => {
            ensure!(
                crate::session::routine(text).is_some(),
                "Unsupported plan or foreground-only command"
            );
            Work::Plan(text.into())
        }
        _ => bail!("Unknown tool"),
    };
    link.queue(id, work).map(content)
}
#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    New,
    Initialized,
    Ready,
}
fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn dispatch(phase: &mut Phase, v: Value, link: Option<&Link>) -> Option<Value> {
    let id = v["id"].clone();
    let method = v["method"].as_str().unwrap_or("");
    if v["jsonrpc"] != "2.0"
        || method.is_empty()
        || v.get("result").is_some()
        || v.get("error").is_some()
        || (v.get("id").is_some() && !id.is_string() && !id.is_i64() && !id.is_u64())
    {
        return Some(error(Value::Null, -32600, "Invalid request"));
    }
    let p = &v["params"];
    if v.get("id").is_none() {
        if method == "notifications/initialized" && *phase == Phase::Initialized {
            *phase = Phase::Ready
        }
        // Tool calls return immediately. Long-running GUI operations have independent
        // IDs and can only be cancelled with stop, Esc, or a closed transport.
        return None;
    }
    let result = match method {
        "ping" => json!({}),
        "initialize" if *phase == Phase::New => {
            let Some(requested) = p["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Missing protocolVersion"));
            };
            let version = match requested {
                "2025-06-18" | "2025-03-26" | "2024-11-05" => requested,
                _ => VERSION,
            };
            *phase = Phase::Initialized;
            json!({"protocolVersion":version,"serverInfo":{"name":"zero-model","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{"listChanged":false}}})
        }
        _ if *phase != Phase::Ready => return Some(error(id, -32600, "Initialize first")),
        "tools/list" => list(link.is_some()),
        "tools/call" => {
            let Some(name) = p["name"].as_str() else {
                return Some(error(id, -32602, "Missing name"));
            };
            if !TOOLS.iter().any(|t| t.0 == name) {
                return Some(error(id, -32602, "Unknown tool"));
            }
            match call(link, name, p.get("arguments").unwrap_or(&json!({}))) {
                Ok(r) => r,
                Err(e) => json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]}),
            }
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
pub fn serve(mut input: impl BufRead, mut output: impl Write, link: Option<Link>) -> Result<()> {
    use std::io::Read;
    let mut phase = Phase::New;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let n = (&mut input)
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut bytes)?;
        if n == 0 {
            break;
        }
        let reply = if n > MAX_LINE {
            if bytes.last() != Some(&b'\n') {
                input.skip_until(b'\n')?;
            }
            Some(error(Value::Null, -32600, "Message too large"))
        } else {
            match serde_json::from_slice(&bytes) {
                Ok(v) => dispatch(&mut phase, v, link.as_ref()),
                Err(_) => Some(error(Value::Null, -32700, "Parse error")),
            }
        };
        if let Some(r) = reply {
            serde_json::to_writer(&mut output, &r)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

//! No microphone, desktop, cloud, personal settings or model processes.
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};
fn cli() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zero-cli"));
    cmd.env_remove("LOCALAPPDATA");
    cmd
}
#[test]
fn cli_previews_without_settings_or_windows() {
    let out = cli()
        .args(["plan", "открой калькулятор и громкость 35"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["execution"], false);
    assert_eq!(value["steps"].as_array().unwrap().len(), 2);
    assert!(!cli()
        .args(["plan", "run example.exe --arg"])
        .output()
        .unwrap()
        .status
        .success());
    let out = cli()
        .args(["doctor", "--defaults"])
        .env("OPENAI_API_KEY", "synthetic-never-print")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("synthetic-never-print"));
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["network_tested"],
        false
    );
}
#[test]
fn mcp_stdio_is_headless_and_fail_closed() {
    let mut child = cli()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let requests = [
        json!({"id":0,"method":"tools/list"}),
        json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}}),
        json!({"method":"notifications/initialized"}),
        json!({"id":"list","method":"tools/list"}),
        json!({"id":3,"method":"tools/call","params":{"name":"decide","arguments":{"text":"открой блокнот"}}}),
        json!({"id":4,"method":"tools/call","params":{"name":"act","arguments":{"text":"открой блокнот","operation_id":"a"}}}),
        json!({"id":5,"method":"tools/call","params":{"name":"observe","arguments":{"operation_id":"b"}}}),
        json!({"id":6,"method":"unknown"}),
    ];
    for mut request in requests {
        request["jsonrpc"] = json!("2.0");
        writeln!(stdin, "{request}").unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stderr.is_empty());
    let replies = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 7);
    assert_eq!(replies[0]["error"]["code"], -32600);
    assert_eq!(replies[1]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(replies[2]["id"], "list");
    assert_eq!(replies[2]["result"]["tools"].as_array().unwrap().len(), 4);
    assert_eq!(replies[3]["result"]["isError"], false);
    assert_eq!(replies[4]["result"]["isError"], true);
    assert_eq!(replies[5]["result"]["isError"], true);
    assert_eq!(replies[6]["error"]["code"], -32601);
}

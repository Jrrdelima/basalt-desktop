//! An Agent that is killed ends nothing by itself. What its commands left running is ended all the same: on Windows with
//! the Agent, elsewhere at the next start, and nothing else is.
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use axum::{routing::post, Router};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio::time::sleep;

struct Agent {
    child: Child,
    base: String,
    token: String,
    client: reqwest::Client,
}

impl Agent {
    async fn start(data: &Path) -> Agent {
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_basalt-agent"))
            .arg("--data-dir")
            .arg(data)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let hello = BufReader::new(child.stdout.take().unwrap()).lines().next_line().await.unwrap().unwrap();
        let info: Value = serde_json::from_str(&hello).unwrap();
        let token = std::fs::read_to_string(info["token_file"].as_str().unwrap()).unwrap();
        let base = format!("http://127.0.0.1:{}/a/v1/chats", info["agent_port"]);
        Agent { child, base, token, client: reqwest::Client::builder().no_proxy().build().unwrap() }
    }
    async fn ask(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let r = self.client.request(method, format!("{}{path}", self.base)).bearer_auth(&self.token).json(&body);
        r.send().await.unwrap().error_for_status().unwrap().json().await.unwrap()
    }
}

fn runs(pid: u32) -> bool {
    basalt_common::tree::snapshot().iter().any(|p| p.pid == pid)
}

/// Wait until `done`, at most a minute.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..600 {
        if done() {
            return;
        }
        sleep(Duration::from_millis(100)).await;
    }
    panic!("{what}");
}

#[tokio::test]
async fn a_start_after_a_crash_ends_what_was_left_and_the_chat_says_so() {
    basalt_common::fetch::install_tls_provider();
    let (data, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // the shell and, on Unix, a child of its own
    let command = if cfg!(windows) { "ping -n 1000 127.0.0.1 >nul" } else { "sleep 1000 & sleep 1000" };
    let args = json!({"command": command, "background": true}).to_string();
    let call = json!({"index": 0, "type": "function", "id": "c1", "function": {"name": "run", "arguments": args}});
    let replies = [
        json!({"choices": [{"delta": {"tool_calls": [call]}, "finish_reason": "tool_calls"}]}),
        json!({"choices": [{"delta": {"content": "Started."}, "finish_reason": "stop"}]}),
    ];
    let next = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mock = Router::new().route(
        "/v1/chat/completions",
        post(move || async move {
            let n = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst).min(1);
            ([("content-type", "text/event-stream")], format!("data: {}\n\ndata: [DONE]\n\n", replies[n]))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });

    // a command of somebody else that looks the same
    let mut other = tokio::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" });
    if cfg!(windows) {
        other.args(["-n", "1000", "127.0.0.1"]);
    } else {
        other.arg("1000");
    }
    let mut other = other.stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn().unwrap();

    use reqwest::Method;
    let mut agent = Agent::start(data.path()).await;
    let chat = agent.ask(Method::POST, "", json!({"title": "test", "folder": {"path": folder.path()}})).await;
    let id = format!("/{}", chat["id"].as_str().unwrap());
    let send = json!({"agent": "work", "text": "go", "model": "demo", "mode": "auto", "max_context": 8192,
        "endpoint": {"host": "127.0.0.1", "port": port, "token": "test"}});
    agent.ask(Method::POST, &format!("{id}/send"), send).await;
    while agent.ask(Method::GET, &id, Value::Null).await["streaming"] == true {
        sleep(Duration::from_millis(50)).await;
    }
    let record = data.path().join("jobs.json");
    let left: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    let shell = left[0]["pid"].as_u64().unwrap() as u32;
    let tree: Vec<u32> =
        basalt_common::tree::tree(&basalt_common::tree::snapshot(), shell).iter().map(|t| t.0).collect();
    assert!(!tree.is_empty(), "{left}");

    agent.child.kill().await.unwrap();
    if cfg!(windows) {
        until("the commands outlived the Agent", || !tree.iter().any(|p| runs(*p))).await;
    } else {
        sleep(Duration::from_millis(300)).await;
        assert!(tree.iter().all(|p| runs(*p)), "nothing ends them on Unix before the next start");
    }
    let agent = Agent::start(data.path()).await;
    until("what the crash left still runs", || !tree.iter().any(|p| runs(*p)) && !record.exists()).await;
    assert!(other.try_wait().unwrap().is_none(), "a command that was not the Agent's was ended");
    let v = agent.ask(Method::GET, &id, Value::Null).await;
    let step = v["turns"].as_array().unwrap().iter().find(|t| t["tool_call_id"] == "c1").unwrap();
    assert_eq!(step["note"], "ended with Basalt", "{v}");
    assert_eq!(v["turns"].as_array().unwrap().last().unwrap()["role"], "notice");
}

//! The Agent program and the fake engine as processes of their own, for tests that go through both.
// each test file uses its own part of this
#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::time::sleep;

/// The fake engine, built once for the tests of a file: a second build puts its file in place again, and macOS kills an
/// engine started from the one before.
fn fake_engine() -> &'static Path {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let target = Path::new(env!("CARGO_BIN_EXE_basalt-agent")).parent().unwrap().to_path_buf();
        let status = std::process::Command::new(cargo)
            .args(["build", "-q", "-p", "basalt-fake-engine"])
            .env("CARGO_TARGET_DIR", target.parent().unwrap())
            .status()
            .unwrap();
        assert!(status.success());
        target.join(format!("basalt{}", std::env::consts::EXE_SUFFIX))
    })
}

pub struct Rig {
    pub agent: Child,
    stdin: Option<ChildStdin>,
    engine: Child,
    pub port: u16,
    client: reqwest::Client,
    base: String,
    token: String,
    pub data: tempfile::TempDir,
    pub folder: tempfile::TempDir,
}

/// The Agent on `data`, and where it answers: its address and its token.
async fn agent(data: &Path) -> (Child, Option<ChildStdin>, String, String) {
    let mut agent = Command::new(env!("CARGO_BIN_EXE_basalt-agent"))
        .arg("--stop-with-stdin")
        .arg("--data-dir")
        .arg(data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let stdin = agent.stdin.take();
    let hello = BufReader::new(agent.stdout.take().unwrap()).lines().next_line().await.unwrap().unwrap();
    let info: Value = serde_json::from_str(&hello).unwrap();
    let token = std::fs::read_to_string(info["token_file"].as_str().unwrap()).unwrap().trim().to_string();
    (agent, stdin, format!("http://127.0.0.1:{}/a/v1", info["agent_port"]), token)
}

impl Rig {
    /// Both programs, the engine with these variables set.
    pub async fn start(env: &[(&str, &str)]) -> Rig {
        basalt_common::fetch::install_tls_provider();
        let data = tempfile::tempdir().unwrap();
        let config = data.path().join("config.json");
        std::fs::write(&config, json!({"models": [{"alias": "fake", "model": "/m/fake.basalt"}]}).to_string()).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut engine = Command::new(fake_engine())
            .args(["serve", "--config"])
            .arg(&config)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .envs(env.iter().copied())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        while client.get(format!("http://127.0.0.1:{port}/health")).send().await.is_err() {
            if let Some(status) = engine.try_wait().unwrap() {
                panic!("the fake engine ended before it answered: {status}");
            }
            sleep(Duration::from_millis(50)).await;
        }
        let (agent, stdin, base, token) = agent(&data.path().join("agent")).await;
        Rig { agent, stdin, engine, port, client, base, token, data, folder: tempfile::tempdir().unwrap() }
    }

    /// End the Agent as a crash would, and start it again on the same data.
    pub async fn crash(&mut self) {
        self.agent.kill().await.unwrap();
        (self.agent, self.stdin, self.base, self.token) = agent(&self.data.path().join("agent")).await;
        assert!(self.engine.try_wait().unwrap().is_none(), "the engine goes on");
    }

    pub async fn call(&self, method: reqwest::Method, path: &str, body: Value) -> Value {
        let r = self.client.request(method, format!("{}{path}", self.base)).bearer_auth(&self.token).json(&body);
        r.send().await.unwrap().error_for_status().unwrap().json().await.unwrap()
    }

    /// A new chat in the folder, with these turns.
    pub async fn chat(&self, turns: Value) -> String {
        let new = json!({"title": "test", "folder": {"path": self.folder.path()}, "turns": turns});
        self.call(reqwest::Method::POST, "/chats", new).await["id"].as_str().unwrap().to_string()
    }

    /// Ask; `agent` is "work" or "none", and nothing waits for approval.
    pub async fn send(&self, chat: &str, agent: &str, text: &str, max_context: u64) {
        let send = json!({"agent": agent, "text": text, "model": "fake", "max_context": max_context, "mode": "auto",
            "endpoint": {"host": "127.0.0.1", "port": self.port, "token": "test"}});
        self.call(reqwest::Method::POST, &format!("/chats/{chat}/send"), send).await;
    }

    pub async fn read(&self, chat: &str) -> (Vec<Value>, bool) {
        let v = self.call(reqwest::Method::GET, &format!("/chats/{chat}"), Value::Null).await;
        (v["turns"].as_array().unwrap().clone(), v["streaming"] == true)
    }

    /// The chat's turns once its reply has ended.
    pub async fn ended(&self, chat: &str) -> Vec<Value> {
        loop {
            let (turns, streaming) = self.read(chat).await;
            if !streaming {
                return turns;
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    /// What the chat's file holds.
    pub fn saved(&self, chat: &str) -> Value {
        let file = self.data.path().join(format!("agent/chats/{chat}.json"));
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    }
}

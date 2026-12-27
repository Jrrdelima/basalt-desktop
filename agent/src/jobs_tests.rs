//! Commands in the background, through the Agent's routes: when they move there, how their end comes back, and what ends
//! them. The model finishes a reply only when the test says so.
use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use super::*;
use crate::loop_tests::{call_reply, text_reply};
use crate::queue_tests::Rig;

/// A command that prints `up` and then does nothing for a long time.
const LONG: &str = if cfg!(windows) { "echo up& ping -n 1000 127.0.0.1 >nul" } else { "echo up; sleep 1000" };

fn pause(seconds: u32) -> String {
    if cfg!(windows) {
        format!("ping -n {} 127.0.0.1 >nul", seconds + 1)
    } else {
        format!("sleep {seconds}")
    }
}

fn runs(command: &str, more: Value) -> String {
    let mut args = json!({"command": command});
    more.as_object().unwrap().iter().for_each(|(k, v)| args[k] = v.clone());
    call_reply(&[("c1", "run", &args.to_string())])
}

fn jobs_call(args: Value) -> String {
    call_reply(&[("j1", "jobs", &args.to_string())])
}

impl Rig {
    /// A chat in Auto mode whose model asked for `command`.
    async fn running(command: &str, more: Value) -> Rig {
        let r = Rig::new().await;
        r.set(json!({"background_after_s": 1})).await;
        r.send(json!({"text": "go", "mode": "auto"})).await;
        r.replying(1).await;
        r.model.send(runs(command, more)).unwrap();
        r
    }
    async fn set(&self, change: Value) {
        self.ok(Method::PATCH, "/settings", change).await;
    }
    /// End the reply that is being written.
    async fn finish(&self) -> Value {
        self.model.send(text_reply("done")).unwrap();
        self.until("the end", |v| v["streaming"] == false).await
    }
    async fn act(&self, body: Value) {
        self.ok(Method::POST, &format!("/chats/{}/jobs", self.id), body).await;
    }
    /// The result of the last tool call, as the model got it with request `n`.
    fn result(&self, n: usize) -> String {
        let m = self.request(n);
        let t = m.iter().rev().find(|m| m["role"] == "tool").unwrap();
        t["content"].as_str().unwrap().to_string()
    }
}

fn step(v: &Value) -> &Value {
    v["turns"].as_array().unwrap().iter().find(|t| t["tool_call_id"] == "c1").unwrap()
}

/// Whether the process is there. The job's own handle on it is gone with the job.
fn alive(pid: u32) -> bool {
    basalt_common::tree::snapshot().iter().any(|p| p.pid == pid)
}

fn pid(r: &Rig) -> u32 {
    r.app.jobs.all()[0].process.pid
}

#[test]
fn a_time_reads_like_people_say_it() {
    assert_eq!(
        [30, 60, 90, 600, 7200].map(|s| spoken(Duration::from_secs(s))),
        ["30 s", "1 min", "90 s", "10 min", "2 h"]
    );
    assert_eq!(title("  a\n b "), "a b");
    assert_eq!(title(&"\u{e9}".repeat(200)).chars().count(), 121);
}

#[test]
fn a_test_run_is_summed_up_by_its_counts() {
    let of = |out: &str, exit| summary(out, exit, Why::Itself);
    assert_eq!(of("test result: ok. 12 passed; 0 failed; finished", Some(0)), "12 passed");
    assert_eq!(of("Tests:       2 failed, 7 passed, 9 total", Some(1)), "2 failed");
    assert_eq!(of("==== 3 failed in 0.12s ====", Some(1)), "3 failed");
    assert_eq!(of(" Tests  2 failed | 7 passed (9)", Some(1)), "2 failed");
    assert_eq!(of("Running 3 tests\n  3 passed (2.1s)", Some(0)), "3 passed");
    assert_eq!(of("Compiling part 40\nerror: part 40 failed", Some(1)), "exit 1");
    assert_eq!(of("all good", Some(0)), "exit 0");
    assert_eq!(of("nothing passed here", Some(3)), "exit 3");
    assert_eq!(of("", None), "ended by a signal");
    assert_eq!(summary("3 passed", None, Why::Limit), "stopped at the time limit");
    assert_eq!(summary("", None, Why::User), "stopped");
}

#[test]
fn a_call_gets_the_time_it_asks_for_up_to_the_most_allowed() {
    let st = Settings::default();
    let of =
        |args: Value, background, st: &Settings| limit(&args, background, st).map(|l| (l.after.as_secs(), l.default));
    assert_eq!(of(json!({}), false, &st), Some((600, true)));
    assert_eq!(of(json!({}), true, &st), None, "started in the background it has no limit of its own");
    assert_eq!(of(json!({"timeout": 45}), true, &st), Some((45, false)));
    assert_eq!(of(json!({"timeout": "45"}), false, &st), Some((45, false)));
    assert_eq!(of(json!({"timeout": 999_999}), false, &st), Some((3600, false)));
    assert_eq!(of(json!({"timeout": 0}), false, &st), Some((600, true)));
    let free = Settings { command_timeout_max_s: 0, command_timeout_s: 0, ..Settings::default() };
    assert_eq!(of(json!({"timeout": 999_999}), false, &free), Some((999_999, false)));
    assert_eq!(of(json!({}), false, &free), None);
}

#[tokio::test]
async fn a_short_command_is_waited_for_and_leaves_nothing_behind() {
    let r = Rig::running("echo hi", json!({})).await;
    r.replying(2).await;
    let text = r.result(1);
    assert!(text.starts_with("exit 0 after 0.") && text.trim_end().ends_with("hi"), "{text}");
    let v = r.finish().await;
    assert_eq!((&step(&v)["exit"], &step(&v)["note"]), (&json!(0), &json!("exit 0")));
    assert!(step(&v)["job"].is_null() && v["jobs"].as_array().unwrap().is_empty());
    assert!(!r.data.path().join("output").join(&r.id).exists(), "nothing is written for a short output");
    assert!(!r.data.path().join("jobs.json").exists());
}

#[tokio::test]
async fn a_command_over_the_time_goes_to_the_background_and_its_end_starts_the_next_reply() {
    let r = Rig::running(&format!("echo early&& {}&& echo late", pause(3)), json!({})).await;
    r.replying(2).await;
    let text = r.result(1);
    assert!(text.starts_with("Still running after 1 s, so it goes on in the background as run-1."), "{text}");
    assert!(
        text.contains("do not wait or poll")
            && text.contains("Its time limit is 10 min; start a server with background.")
    );
    assert!(text.trim_end().ends_with("Output so far:\nearly"), "{text}");
    let v = r.finish().await;
    assert_eq!((&step(&v)["job"], &step(&v)["note"]), (&json!("run-1"), &json!("in the background")));
    let job = &v["jobs"][0];
    assert_eq!((&job["id"], &job["tail"], &job["limit"]), (&json!("run-1"), &json!("early"), &json!(600)));
    assert!(v["due"].is_null());
    let v = r.until("due", |v| !v["due"].is_null()).await;
    assert!(v["jobs"].as_array().unwrap().is_empty());
    assert_eq!((&step(&v)["exit"], &step(&v)["note"]), (&json!(0), &json!("exit 0")));
    assert!(step(&v)["output"].as_str().unwrap().contains("late"));
    r.send(json!({"resume": true})).await;
    r.replying(3).await;
    let m = r.request(2);
    let last = m.last().unwrap();
    let said = last["content"].as_str().unwrap();
    assert_eq!(last["role"], "user");
    assert!(said.starts_with("[Not from the user] The command run-1 (echo early&& "), "{said}");
    assert!(
        said.contains("is over: exit 0 after 3.") && said.contains("Its last lines:\nearly") && said.ends_with("late")
    );
    // what the model was told when the command moved stays as it was: the engine's cache holds up to here
    assert_eq!(r.result(2), text);
    r.finish().await;
}

#[tokio::test]
async fn an_end_during_the_reply_joins_at_the_next_step() {
    let r = Rig::running(&pause(2), json!({})).await;
    r.replying(2).await;
    r.until("its end", |v| v["jobs"].as_array().unwrap().is_empty()).await;
    r.model.send(call_reply(&[("l1", "list", "{}")])).unwrap();
    r.replying(3).await;
    let roles: Vec<_> = r.request(2).iter().map(|m| m["role"].as_str().unwrap().to_string()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant", "tool", "user"]);
    let v = r.finish().await;
    assert!(v["due"].is_null(), "it was told");
}

#[tokio::test]
async fn background_starts_at_once_and_a_server_says_where_it_answers() {
    let serve = if cfg!(windows) { "echo ready http://0.0.0.0:8000/& " } else { "echo ready http://0.0.0.0:8000/; " };
    let r = Rig::running(&format!("{serve}{}", pause(1000)), json!({"background": true})).await;
    r.set(json!({"background_after_s": 0})).await;
    r.replying(2).await;
    let text = r.result(1);
    assert!(text.starts_with("Runs in the background as run-1. It answers at http://localhost:8000/."), "{text}");
    assert!(!text.contains("stopped after"), "{text}");
    let v = r.finish().await;
    assert_eq!((&v["jobs"][0]["url"], &v["jobs"][0]["limit"]), (&json!("http://localhost:8000/"), &Value::Null));
    r.app.jobs.close().await;
}

#[tokio::test]
async fn a_background_command_that_fails_at_once_is_an_ordinary_result() {
    let r = Rig::running("echo no such port&& exit 3", json!({"background": true})).await;
    r.replying(2).await;
    assert!(r.result(1).starts_with("exit 3 after"), "{}", r.result(1));
    let v = r.finish().await;
    assert!(step(&v)["job"].is_null() && step(&v)["note"] == "exit 3");
}

#[tokio::test]
async fn time_limits_hold_in_the_background_but_the_users_spares_a_server() {
    // the limit of the call, after the command moved
    let r = Rig::running(LONG, json!({"timeout": 2})).await;
    r.replying(2).await;
    assert!(r.result(1).contains("Its time limit is 2 s."), "{}", r.result(1));
    r.finish().await;
    let v = r.until("the limit", |v| !v["due"].is_null()).await;
    assert_eq!((&step(&v)["note"], &step(&v)["exit"]), (&json!("stopped at the time limit"), &Value::Null));
    // the user's limit
    for (says, ends) in [("up", true), ("http://localhost:1/", false)] {
        let r = Rig::new().await;
        r.set(json!({"background_after_s": 1, "command_timeout_s": 2})).await;
        r.send(json!({"text": "go", "mode": "auto"})).await;
        r.replying(1).await;
        r.model.send(runs(&LONG.replace("up", says), json!({}))).unwrap();
        r.replying(2).await;
        r.finish().await;
        if ends {
            r.until("the limit", |v| v["jobs"].as_array().unwrap().is_empty()).await;
            assert_eq!(step(&r.view().await)["note"], "stopped at the time limit");
        } else {
            tokio::time::sleep(Duration::from_millis(2500)).await;
            assert_eq!(r.view().await["jobs"].as_array().unwrap().len(), 1, "it serves pages");
        }
        r.app.jobs.close().await;
    }
}

#[tokio::test]
async fn the_user_stops_one_and_the_model_hears_of_it_with_the_next_question() {
    let r = Rig::running(LONG, json!({})).await;
    r.replying(2).await;
    r.finish().await;
    let p = pid(&r);
    assert!(alive(p));
    r.act(json!({"id": "run-1", "action": "stop"})).await;
    let v = r.until("the stop", |v| v["jobs"].as_array().unwrap().is_empty()).await;
    assert!(!alive(p));
    assert_eq!(step(&v)["note"], "stopped");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(r.view().await["due"].is_null(), "no reply starts for what the user did himself");
    r.say("and now?").await;
    r.replying(3).await;
    let all = r.request(2).iter().map(|m| m["content"].to_string()).collect::<String>();
    assert!(all.contains("The command run-1") && all.contains("stopped by the user after"), "{all}");
    let (told, asked) = (all.find("The command run-1"), all.find("and now?"));
    assert!(told < asked, "the news first: {all}");
    // a second stop finds nothing to do
    r.act(json!({"id": "run-1", "action": "stop"})).await;
    r.finish().await;
}

#[tokio::test]
async fn a_notice_that_waits_does_not_keep_the_user_from_asking_anew() {
    let r = Rig::running(LONG, json!({})).await;
    r.replying(2).await;
    r.finish().await;
    r.act(json!({"id": "run-1", "action": "stop"})).await;
    r.until("the stop", |v| v["jobs"].as_array().unwrap().is_empty()).await;
    r.send(json!({"text": "better", "from": 0})).await;
    r.replying(1).await;
    let all: String = r.request(2).iter().map(|m| m["content"].to_string()).collect();
    assert!(!all.contains("run-1"), "what it was about is gone: {all}");
    r.finish().await;
}

#[tokio::test]
async fn the_user_moves_a_waited_command_aside_or_ends_only_that() {
    let r = Rig::running(LONG, json!({})).await;
    r.set(json!({"background_after_s": 0})).await;
    r.until("the command", |v| step_there(v) && step(v)["output"].as_str().is_some_and(|o| o.contains("up"))).await;
    r.act(json!({"call": "c1", "action": "background"})).await;
    r.replying(2).await;
    assert!(r.result(1).starts_with("The user moved it to the background: it goes on as run-1."), "{}", r.result(1));
    // the setting was off from the next message on; the second command is waited for until the user ends it
    r.finish().await;
    r.send(json!({"text": "again", "mode": "auto"})).await;
    r.replying(3).await;
    r.model.send(call_reply(&[("c2", "run", &json!({"command": LONG}).to_string())])).unwrap();
    r.until("the second", |_| r.app.jobs.all().iter().any(|j| j.call == "c2")).await;
    r.act(json!({"call": "c2", "action": "stop"})).await;
    r.replying(4).await;
    assert!(r.result(3).starts_with("stopped by the user after"), "the reply goes on: {}", r.result(3));
    assert_eq!(r.app.jobs.view(&r.id).len(), 1, "the first one runs on");
    r.finish().await;
    r.app.jobs.close().await;
}

fn step_there(v: &Value) -> bool {
    v["turns"].as_array().unwrap().iter().any(|t| t["tool_call_id"] == "c1")
}

#[tokio::test]
async fn stop_ends_the_reply_and_its_command_but_not_one_in_the_background() {
    let r = Rig::running(LONG, json!({})).await;
    r.replying(2).await;
    r.set(json!({"background_after_s": 0})).await;
    r.finish().await;
    r.send(json!({"text": "again", "mode": "auto"})).await;
    r.replying(3).await;
    r.model.send(call_reply(&[("c2", "run", &json!({"command": LONG}).to_string())])).unwrap();
    r.until("the second", |_| r.app.jobs.all().len() == 2).await;
    r.ok(Method::POST, &format!("/chats/{}/stop", r.id), json!({})).await;
    r.until("the end", |v| v["streaming"] == false).await;
    let left = r.app.jobs.all();
    assert_eq!((left.len(), left[0].name()), (1, "run-1"));
    r.app.jobs.close().await;
}

#[tokio::test]
async fn the_model_looks_waits_and_stops() {
    let r = Rig::running(&format!("echo up&& {}&& echo end", pause(3)), json!({})).await;
    r.replying(2).await;
    r.model.send(jobs_call(json!({}))).unwrap();
    r.replying(3).await;
    let text = r.result(2);
    assert!(text.starts_with("run-1 running after 1 s: echo up&&") && text.ends_with("\n  up"), "{text}");
    r.model.send(jobs_call(json!({"id": "output:run-1", "do": "wait"}))).unwrap();
    r.replying(4).await;
    let text = r.result(3);
    assert!(text.starts_with("exit 0 after 3.") && text.trim_end().ends_with("end"), "{text}");
    let v = r.finish().await;
    assert!(v["due"].is_null(), "the result told it: no notice as well");
    // what is over is said so, with where to read it
    r.send(json!({"text": "again", "mode": "auto"})).await;
    r.replying(5).await;
    r.model.send(jobs_call(json!({"id": "run-1"}))).unwrap();
    r.replying(6).await;
    assert_eq!(r.result(5), "run-1 is not running. Read output:run-1 for what it printed.");
    r.model.send(runs(LONG, json!({"background": true}))).unwrap();
    r.replying(7).await;
    r.model.send(jobs_call(json!({"do": "stop"}))).unwrap();
    r.replying(8).await;
    assert!(r.result(7).starts_with("stopped after"), "{}", r.result(7));
    let v = r.finish().await;
    assert!(v["due"].is_null() && v["jobs"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_message_of_the_user_ends_the_models_wait() {
    let r = Rig::running(LONG, json!({"background": true})).await;
    r.replying(2).await;
    r.model.send(jobs_call(json!({"do": "wait", "seconds": 500}))).unwrap();
    r.until("the wait", |v| v["turns"].as_array().unwrap().iter().any(|t| t["tool_call_id"] == "j1")).await;
    r.say("stop waiting").await;
    r.replying(3).await;
    assert!(r.result(2).starts_with("running after"), "{}", r.result(2));
    assert_eq!(r.request(2).last().unwrap()["content"], "stop waiting");
    r.finish().await;
    r.app.jobs.close().await;
}

#[tokio::test]
async fn deleting_the_chat_or_the_part_that_started_it_ends_a_command() {
    let r = Rig::running(LONG, json!({"background": true})).await;
    r.replying(2).await;
    r.finish().await;
    let p = pid(&r);
    // the question is asked anew: what the old answer started ends, and nobody is told
    r.send(json!({"text": "better", "from": 0, "mode": "auto"})).await;
    r.until("it ended", |v| v["jobs"].as_array().unwrap().is_empty()).await;
    r.until("it is gone", |_| !alive(p)).await;
    r.replying(1).await;
    assert!(!r.request(2).iter().any(|m| m["content"].to_string().contains("run-1")));
    r.model.send(runs(LONG, json!({"background": true}))).unwrap();
    r.replying(2).await;
    r.finish().await;
    let p = pid(&r);
    let out = r.data.path().join("output").join(&r.id);
    assert!(out.exists());
    r.ok(Method::DELETE, &format!("/chats/{}", r.id), json!({})).await;
    for _ in 0..3000 {
        if !alive(p) && !out.exists() && r.app.jobs.all().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("alive: {}, output: {}", alive(p), out.exists());
}

#[tokio::test]
async fn closing_ends_everything_and_the_chat_says_so_afterwards() {
    let mut r = Rig::running(LONG, json!({"background": true})).await;
    r.replying(2).await;
    r.finish().await;
    let p = pid(&r);
    r.app.shutdown().await;
    assert!(!alive(p) && !r.data.path().join("jobs.json").exists());
    r.again().await;
    let v = r.view().await;
    assert_eq!(step(&v)["note"], "ended with Basalt");
    let last = v["turns"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["role"], "notice");
    assert!(last["content"].as_str().unwrap().contains("run-1 (echo up"), "{last}");
    assert!(v["due"].is_null(), "a start of the app starts no reply");
    r.say("go on").await;
    r.replying(3).await;
    assert!(r.request(2).iter().any(|m| m["content"].to_string().contains("Basalt was closed")));
    r.finish().await;
}

#[tokio::test]
async fn a_copy_of_a_chat_does_not_claim_its_commands() {
    let r = Rig::running(LONG, json!({"background": true})).await;
    r.replying(2).await;
    let v = r.finish().await;
    let copy = r.ok(Method::POST, "/chats", json!({"folder": {"path": r.dir.path()}, "turns": v["turns"]})).await;
    assert_eq!(step(&copy)["note"], "in the other chat");
    assert!(copy["jobs"].as_array().unwrap().is_empty());
    assert_eq!(step(&r.view().await)["note"], "in the background");
    r.app.jobs.close().await;
}

#[tokio::test]
async fn the_window_hears_what_runs_and_reads_all_it_printed() {
    let r = Rig::running(LONG, json!({"background": true})).await;
    let mut events = r.app.events.subscribe();
    r.replying(2).await;
    r.finish().await;
    let mut seen = vec![];
    while let Ok(e) = events.try_recv() {
        if e["type"] == "jobs" {
            seen.push(e["jobs"][0]["command"].clone());
        }
    }
    assert_eq!(seen.last(), Some(&json!(LONG)));
    let list = r.ok(Method::GET, "/chats", json!({})).await;
    assert_eq!(list["chats"][0]["jobs"], json!([{"id": "run-1", "command": LONG}]));
    let out = r.ok(Method::GET, &format!("/chats/{}/output/run-1?last=1000", r.id), json!({})).await;
    assert_eq!(out["text"].as_str().unwrap().trim_end(), "up");
    let (code, e) = r.call(Method::GET, &format!("/chats/{}/output/run-9", r.id), json!({})).await;
    assert_eq!(code, 404, "{e}");
    r.app.jobs.close().await;
}

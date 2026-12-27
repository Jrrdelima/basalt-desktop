//! Plan mode and the model's questions through the Agent's routes, with a scripted model.
use reqwest::Method;
use serde_json::{json, Value};

use crate::loop_tests::{call_reply, fake_model, text_reply, Script};
use crate::model::Endpoint;
use crate::project_tests::{Rig, EDIT};

const WRITE: &str = r#"{"path":"b.txt","content":"new\n"}"#;
const WHICH: &str = r#"{"question":"Which one?","options":["A","B"]}"#;
const PLAN: &str = "I looked.\n\n## Plan\nSay new.\n1. a.txt: old becomes new";

fn requests(script: &Script) -> Vec<Value> {
    script.lock().unwrap().1.iter().filter(|b| b["stream"] == true).cloned().collect()
}

impl Rig {
    async fn turns(&self, id: &str) -> Vec<Value> {
        self.ok(Method::GET, &format!("/chats/{id}"), json!({})).await["turns"].as_array().unwrap().clone()
    }
    async fn say(&self, id: &str, ep: &Endpoint, mut body: Value) -> (u16, Value) {
        for (k, v) in [
            ("agent", json!("work")),
            ("model", json!("m")),
            ("max_context", json!(8192)),
            ("endpoint", json!({"host": ep.host, "port": ep.port, "token": ep.token})),
        ] {
            body[k] = v;
        }
        self.call(Method::POST, &format!("/chats/{id}/send"), body).await
    }
    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dirs[0].path().join(name)).ok()
    }
    async fn done(&self, id: &str) -> Value {
        self.until(id, "the end of the reply", |c| c["streaming"] == false).await
    }
    async fn mode(&self, id: &str, mode: &str) {
        self.ok(Method::PATCH, &format!("/chats/{id}"), json!({"mode": mode})).await;
    }
}

fn result<'a>(turns: &'a [Value], call: &str) -> &'a Value {
    turns.iter().find(|t| t["tool_call_id"] == call).unwrap_or(&Value::Null)
}

#[tokio::test]
async fn plan_mode_writes_nothing_and_asks_for_every_command() {
    let r = Rig::new().await;
    let look = call_reply(&[
        ("r", "read", r#"{"path":"a.txt"}"#),
        ("w", "write", WRITE),
        ("e", "edit", EDIT),
        ("c", "run", r#"{"command":"echo hi"}"#),
        ("x", "no_such_tool", "{}"),
    ]);
    let (ep, script) = fake_model(vec![&look, &text_reply(PLAN)]).await;
    let folder = r.app.work.add(r.dirs[0].path().to_str().unwrap()).unwrap();
    // allowed always elsewhere: plan mode asks for it all the same
    r.app.work.allow(&folder.id, "echo hi").unwrap();
    let id = r.ask(0, &ep, "plan").await;
    r.until(&id, "the command to wait", |c| c["waiting"] == true).await;
    let turns = r.turns(&id).await;
    for call in ["w", "e"] {
        let t = result(&turns, call);
        assert!(t["content"].as_str().unwrap().starts_with("Error:"), "{t}");
        assert!(t["pending"].is_null(), "a refused edit asks nothing: {t}");
    }
    assert!(result(&turns, "r")["content"].as_str().unwrap().contains("old"));
    let held = &result(&turns, "c")["pending"];
    assert_eq!((held["kind"].as_str(), &held["prefix"]), (Some("run"), &Value::Null), "no Allow always here");
    let yes = json!({"id": held["id"], "approve": true});
    r.ok(Method::POST, &format!("/chats/{id}/decide"), yes).await;
    let ended = r.done(&id).await;
    assert_eq!(ended["waiting"], false, "a plan is no question");
    let turns = r.turns(&id).await;
    assert!(result(&turns, "c")["output"].as_str().unwrap().contains("hi"));
    assert_eq!((r.read("a.txt").as_deref(), r.read("b.txt")), (Some("old\n"), None));
    let last = turns.last().unwrap();
    assert_eq!((last["content"].as_str(), &last["plan"]), (Some(PLAN), &json!(true)));
    let asked = requests(&script)[0]["messages"][1]["content"].as_str().unwrap().to_string();
    assert!(asked.starts_with("go") && asked.contains("(Plan mode"), "{asked}");
}

#[tokio::test]
async fn an_answer_in_plan_mode_is_no_plan_and_a_plan_elsewhere_is_just_text() {
    let r = Rig::new().await;
    let (ep, _) = fake_model(vec![&text_reply("It is in a.txt."), &text_reply(PLAN)]).await;
    let id = r.ask(0, &ep, "plan").await;
    r.done(&id).await;
    assert!(r.turns(&id).await.last().unwrap()["plan"].is_null());
    assert_eq!(r.say(&id, &ep, json!({"text": "a plan please", "mode": "ask"})).await.0, 200);
    r.done(&id).await;
    let turns = r.turns(&id).await;
    assert!(turns.last().unwrap()["plan"].is_null(), "{turns:?}");
}

/// Everything a request starts with stays as the engine has read it, whatever the mode: only new messages come after.
#[tokio::test]
async fn switching_the_mode_never_changes_what_was_sent() {
    let r = Rig::new().await;
    let done = text_reply("done");
    let (ep, script) = fake_model(vec![&done; 6]).await;
    let id = r.ask(0, &ep, "ask").await;
    r.done(&id).await;
    for mode in ["plan", "plan", "ask", "auto", "ask"] {
        assert_eq!(r.say(&id, &ep, json!({"text": "next", "mode": mode})).await.0, 200);
        r.done(&id).await;
    }
    let sent = requests(&script);
    assert_eq!(sent.len(), 6);
    for pair in sent.windows(2) {
        assert_eq!(pair[0]["tools"], pair[1]["tools"]);
        let (a, b) = (pair[0]["messages"].as_array().unwrap(), pair[1]["messages"].as_array().unwrap());
        assert_eq!(a[..], b[..a.len()]);
    }
    let said: Vec<&str> = sent[5]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    let told = ["", "(Plan mode", "", "(Plan mode is over", "(Auto mode", "(Edits and commands wait"];
    for (text, mode) in said.iter().zip(told) {
        assert_eq!(text.contains('('), !mode.is_empty(), "{text}");
        assert!(text.contains(mode), "{text}: {mode}");
    }
}

#[tokio::test]
async fn switching_to_plan_holds_a_running_reply_back() {
    let r = Rig::new().await;
    let slow = call_reply(&[("c", "run", r#"{"command":"echo started && sleep 1"}"#), ("w", "write", WRITE)]);
    let (ep, _) = fake_model(vec![&slow, &text_reply("ok")]).await;
    let id = r.ask(0, &ep, "auto").await;
    while !r.turns(&id).await.iter().any(|t| t["output"].as_str().is_some_and(|o| o.contains("started"))) {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    r.mode(&id, "plan").await;
    r.done(&id).await;
    let turns = r.turns(&id).await;
    assert!(result(&turns, "w")["content"].as_str().unwrap().contains("plan mode"), "{turns:?}");
    assert_eq!(r.read("b.txt"), None);
}

#[tokio::test]
async fn an_edit_that_waits_is_dropped_when_the_chat_goes_to_plan() {
    let mut r = Rig::new().await;
    let edit = call_reply(&[("e", "edit", EDIT)]);
    let (ep, _) = fake_model(vec![&edit, &text_reply("ok")]).await;
    let id = r.ask(0, &ep, "ask").await;
    r.until(&id, "the edit to wait", |c| c["waiting"] == true).await;
    let held = result(&r.turns(&id).await, "e")["pending"]["id"].clone();
    r.mode(&id, "plan").await;
    r.done(&id).await;
    let turns = r.turns(&id).await;
    let t = result(&turns, "e");
    assert_eq!(t["decided"], "denied");
    assert!(t["content"].as_str().unwrap().contains("plan mode"), "{t}");
    let late = json!({"id": held, "approve": true});
    assert_ne!(r.call(Method::POST, &format!("/chats/{id}/decide"), late).await.0, 200);
    assert_eq!(r.read("a.txt").as_deref(), Some("old\n"));
    // the chat stays in the mode it was put in
    r.restart().await;
    assert_eq!(r.ok(Method::GET, &format!("/chats/{id}"), json!({})).await["mode"], "plan");
}

#[tokio::test]
async fn a_subagent_that_may_edit_may_not_in_plan_mode() {
    let r = Rig::new().await;
    r.ok(Method::PATCH, "/settings", json!({"subagents_edit": true})).await;
    let task = call_reply(&[("t", "task", r#"{"task":"write b.txt"}"#)]);
    let write = call_reply(&[("w", "write", WRITE)]);
    let (ep, _) = fake_model(vec![&task, &write, &text_reply("could not"), &text_reply("ok")]).await;
    let id = r.ask(0, &ep, "plan").await;
    r.done(&id).await;
    let turns = r.turns(&id).await;
    let step = &result(&turns, "t")["steps"][0]["res"];
    assert!(step["content"].as_str().unwrap().contains("plan mode"), "{step}");
    assert_eq!(r.read("b.txt"), None);
}

#[tokio::test]
async fn a_question_waits_over_a_restart_and_its_answer_goes_on_with_the_reply() {
    let mut r = Rig::new().await;
    let ask = call_reply(&[("q", "ask", WHICH), ("r", "read", r#"{"path":"a.txt"}"#)]);
    let (ep, script) = fake_model(vec![&ask, &text_reply("B it is")]).await;
    let id = r.ask(0, &ep, "ask").await;
    let c = r.until(&id, "the question", |c| c["waiting"] == true).await;
    assert_eq!(c["streaming"], false, "nothing runs while the user thinks");
    r.settled().await;
    r.restart().await;
    // the list says so before the chat is opened
    assert_eq!(r.listed(&id).await["waiting"], true);
    let turns = r.turns(&id).await;
    assert_eq!(result(&turns, "q")["ask"], json!({"question": "Which one?", "options": ["A", "B"], "multiple": false}));
    assert!(result(&turns, "r")["content"].as_str().unwrap().contains("old"), "the calls beside it ran");
    let answer = |id: &str, n: usize| json!({"answer": {"id": id, "picked": [n]}, "mode": "ask"});
    assert_eq!(r.say(&id, &ep, json!({"resume": true})).await.0, 409, "nothing goes on without the answer");
    assert_eq!(r.say(&id, &ep, answer("other", 1)).await.0, 409);
    assert_eq!(r.say(&id, &ep, answer("q", 7)).await.0, 400);
    assert_eq!(requests(&script).len(), 1);
    let (code, v) = r.say(&id, &ep, answer("q", 1)).await;
    assert_eq!(code, 200, "{v}");
    r.until(&id, "the rest of the reply", |c| c["streaming"] == false && c["waiting"] == false).await;
    r.settled().await;
    let turns = r.turns(&id).await;
    assert_eq!(result(&turns, "q")["ask"]["answer"], json!(["B"]));
    assert_eq!(turns.last().unwrap()["content"], "B it is");
    let sent = requests(&script);
    let m = sent[1]["messages"].as_array().unwrap();
    assert_eq!(m.iter().filter(|m| m["role"] == "user").count(), 1, "the answer is the tool's result");
    assert_eq!(m.iter().find(|m| m["tool_call_id"] == "q").unwrap()["content"], "The user chose: B");
    assert_eq!(r.say(&id, &ep, answer("q", 0)).await.0, 409, "answered once");
}

#[tokio::test]
async fn own_words_answer_a_question_too() {
    let r = Rig::new().await;
    let ask = call_reply(&[("q", "ask", WHICH)]);
    let (ep, script) = fake_model(vec![&ask, &text_reply("C then")]).await;
    let id = r.ask(0, &ep, "ask").await;
    r.until(&id, "the question", |c| c["waiting"] == true).await;
    assert_eq!(r.say(&id, &ep, json!({"text": "neither, take C"})).await.0, 200);
    r.until(&id, "the reply", |c| c["streaming"] == false && c["waiting"] == false).await;
    let sent = requests(&script);
    let m = sent[1]["messages"].as_array().unwrap();
    let roles: Vec<&str> = m.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "user"]);
    assert_eq!(m[4]["content"], "neither, take C");
}

#[tokio::test]
async fn two_questions_are_answered_before_the_reply_goes_on() {
    let r = Rig::new().await;
    let ask = call_reply(&[("q1", "ask", WHICH), ("q2", "ask", WHICH), ("q3", "ask", r#"{"question":"x"}"#)]);
    let (ep, script) = fake_model(vec![&ask, &text_reply("ok")]).await;
    let id = r.ask(0, &ep, "ask").await;
    r.until(&id, "the questions", |c| c["waiting"] == true).await;
    assert!(result(&r.turns(&id).await, "q3")["content"].as_str().unwrap().starts_with("Error:"));
    assert_eq!(r.say(&id, &ep, json!({"answer": {"id": "q1", "picked": [0]}})).await.0, 200);
    let c = r.listed(&id).await;
    assert_eq!((c["waiting"].clone(), c["streaming"].clone()), (json!(true), json!(false)));
    assert_eq!(requests(&script).len(), 1);
    assert_eq!(r.say(&id, &ep, json!({"answer": {"id": "q2", "picked": [1]}})).await.0, 200);
    r.until(&id, "the reply", |c| c["streaming"] == false && c["waiting"] == false).await;
    assert_eq!(requests(&script).len(), 2);
}

/// The note stands with the words of a question that has images, and the first question after a summary says its mode
/// again: the one that said it is no longer sent.
#[test]
fn the_mode_is_told_beside_images_and_again_after_a_summary() {
    let turns = [
        json!({"role": "user", "content": "one", "mode": "plan", "files": [{"name": "a.png", "image": "data:,x"}]}),
        json!({"role": "assistant", "content": "ok"}),
        json!({"role": "summary", "content": "s"}),
        json!({"role": "user", "content": "two", "mode": "plan"}),
        json!({"role": "user", "content": "three", "mode": "no such mode"}),
    ];
    let sent = crate::sent::messages(&turns[..2], None);
    let text = sent[0]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("one\n\n(Plan mode") && sent[0]["content"][1]["type"] == "image_url", "{sent:?}");
    let sent = crate::sent::messages(&turns, None);
    let said: Vec<&str> = sent.iter().map(|m| m["content"].as_str().unwrap()).collect();
    assert!(said[2].starts_with("two\n\n(Plan mode"), "{said:?}");
    assert_eq!(said[3], "three");
}

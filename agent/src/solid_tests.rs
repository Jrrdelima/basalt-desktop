//! Replies the engine did not finish, conversations it refused as too long, results larger than the context, and a
//! model that goes round in circles, against a scripted model.
use serde_json::{json, Value};

use crate::agents::{self, Agent};
use crate::loop_tests::{call_reply, frame, rig, text_reply, Rig};
use crate::runloop::{run, Ctx, Mode, Model, Outcome};
use crate::settings::Settings;
use crate::turns::Turns;

fn work(r: &Rig) -> Agent {
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    agents::work(&f, "box", false, &Settings::default())
}

/// A rig in Auto mode whose model holds `context` tokens, with these turns.
async fn rig_with(context: u64, turns: Vec<Value>, replies: Vec<&str>) -> Rig {
    let mut r = rig(replies).await;
    r.ctx = Ctx::new(r.app.clone(), Model { max_context: context, ..r.ctx.model.clone() }, Settings::default());
    r.ctx.set_mode(Mode::Auto);
    r.turns.truncate(0);
    for t in turns {
        r.turns.push(t);
    }
    r
}

fn user(text: &str) -> Value {
    json!({"role": "user", "content": text})
}

/// The requests for a reply (not for a summary) and the requests for a summary.
fn requests(r: &Rig) -> (Vec<Value>, Vec<Value>) {
    r.script.lock().unwrap().1.iter().cloned().partition(|b| b["stream"] == true)
}

/// A stream that breaks off as the engine's server does when the engine died.
fn died(before: &str) -> String {
    let error = "the engine stopped (exit code -9); the next request restarts it";
    before.to_string() + &frame(json!({"error": {"type": "server_error", "message": error}})) + "data: [DONE]\n\n"
}

fn text(t: &str) -> String {
    frame(json!({"choices": [{"delta": {"content": t}}]}))
}

/// The engine's refusal of a request of `prompt` tokens in a context of `context`.
fn refused(prompt: u64, context: u64) -> String {
    let m = format!(
        "request exceeds the context window: prompt ({prompt} tokens) leaves no room to answer in the context \
         ({context}); requests are never truncated"
    );
    frame(json!({"error": {"type": "invalid_request_error", "message": m}})) + "data: [DONE]\n\n"
}

#[tokio::test]
async fn a_reply_the_engine_died_under_is_asked_for_again_on_the_same_turn() {
    let r = rig(vec![&died(&text("Half a sent")), &died(""), &text_reply("The whole answer.")]).await;
    assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Done);
    let t = r.turns.snapshot();
    assert_eq!((t.len(), t[1]["content"].as_str(), t[1]["error"].as_str()), (2, Some("The whole answer."), None));
    assert_eq!(t[1]["reasoning"], "hm ", "the first try's text is replaced, not added to");
    let again = "The engine stopped during this reply, so it was written again.";
    assert_eq!((t[1]["retry"]["why"].as_str(), t[1]["retry"]["waiting"].as_bool()), (Some(again), Some(false)));
    let (sent, _) = requests(&r);
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0]["messages"], sent[2]["messages"], "the very same request");
}

#[tokio::test]
async fn nothing_is_said_when_no_text_was_replaced() {
    for first in [died(""), "data: [DONE]\n\n".to_string()] {
        let r = rig(vec![&first, &text_reply("ok")]).await;
        assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Done);
        let t = r.turns.snapshot();
        assert_eq!(t[1]["content"], "ok");
        assert!(t[1]["retry"].is_null() && t[1]["error"].is_null(), "{}", t[1]);
    }
}

#[tokio::test]
async fn an_engine_that_dies_each_time_is_given_up_and_the_longest_text_stays() {
    let long = died(&text("The longer half of a reply"));
    let r = rig(vec![&long, &died(&text("The")), &died(""), &text_reply("never")]).await;
    assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Stopped);
    let t = r.turns.snapshot();
    assert_eq!(t[1]["content"], "The longer half of a reply");
    let error = t[1]["error"].as_str().unwrap();
    assert_eq!(error, "The reply was cut off: the engine stopped (exit code -9). Tried 3 times.");
    assert!(t[1]["retry"].is_null());
}

#[tokio::test]
async fn a_call_from_a_reply_that_failed_is_not_run() {
    let call = json!([{"index": 0, "id": "w1", "function": {"name": "write", "arguments": "{\"path\":\"b.txt\",\"content\":\"x\"}"}}]);
    let call = died(&frame(json!({"choices": [{"delta": {"tool_calls": call}}]})));
    let r = rig_with(8192, vec![user("go")], vec![&call, &text_reply("Done.")]).await;
    let agent = work(&r);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    assert_eq!(r.turns.snapshot().len(), 2);
    assert!(!r.dir.path().join("b.txt").exists());
}

#[tokio::test]
async fn stop_ends_the_wait_for_another_try() {
    let mut r = rig(vec![&died(&text("Half"))]).await;
    // a machine that says its engine is starting, for as long as anyone asks
    let app = axum::Router::new()
        .route("/m/v1/server", axum::routing::get(|| async { axum::Json(json!({"state": "starting"})) }));
    let engine = r.ctx.model.ep.port;
    let app = app.route(
        "/v1/chat/completions",
        axum::routing::post(move |b: axum::body::Bytes| async move {
            let url = format!("http://127.0.0.1:{engine}/v1/chat/completions");
            let c = reqwest::Client::builder().no_proxy().build().unwrap();
            c.post(url).header("content-type", "application/json").body(b).send().await.unwrap().text().await.unwrap()
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut model = r.ctx.model.clone();
    model.ep.port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    r.ctx = Ctx::new(r.app.clone(), model, Settings::default());
    let (ctx, turns) = (r.ctx.clone(), r.turns.clone());
    let task = tokio::spawn(async move { run(&ctx, &turns, None, true).await });
    let line = "The engine is starting. The reply waits for it.";
    while !r.turns.read(|t| t.get(1).is_some_and(|t| t["retry"]["why"] == line)) {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    r.ctx.stop();
    assert_eq!(task.await.unwrap(), Outcome::Stopped);
    let t = r.turns.snapshot();
    assert_eq!((t[1]["content"].as_str(), t[1]["stopped"].as_bool()), (Some("Half"), Some(true)));
    assert!(t[1]["retry"].is_null() && t[1]["error"].is_null());
}

/// A chat an earlier version filled with one read, and the question after it.
fn filled() -> Vec<Value> {
    let call =
        json!([{"id": "a", "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"big.py\"}"}}]);
    vec![
        user("read big.py"),
        json!({"role": "assistant", "content": "", "tool_calls": call}),
        json!({"role": "tool", "tool_call_id": "a", "content": "value = compute()\n".repeat(7000)}),
        json!({"role": "assistant", "content": "", "error": "too small"}),
        user("and now?"),
    ]
}

#[tokio::test]
async fn a_chat_an_earlier_version_filled_up_is_summarized_before_it_is_sent() {
    let r = rig_with(8192, filled(), vec![&text_reply("fine")]).await;
    let agent = work(&r);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let t = r.turns.snapshot();
    assert_eq!((t[4]["role"].as_str(), t[5]["content"].as_str()), (Some("summary"), Some("and now?")));
    let (sent, asked) = requests(&r);
    assert_eq!((sent.len(), asked.len()), (1, 1));
    assert!(sent[0].to_string().len() < 8192 && asked[0].to_string().len() < 8192 * 3);
}

#[tokio::test]
async fn a_refused_conversation_is_cut_to_fit_and_sent_again_once() {
    // a context the app does not know sets no limit for a result
    let read = call_reply(&[("a", "read", r#"{"path":"big.py"}"#)]);
    let round = |replies: Vec<String>| {
        let read = read.clone();
        async move {
            let mut all = vec![read.as_str()];
            all.extend(replies.iter().map(String::as_str));
            let r = rig_with(0, vec![user("read big.py")], all).await;
            std::fs::write(r.dir.path().join("big.py"), "value = compute()\n".repeat(1900)).unwrap();
            let agent = work(&r);
            let out = run(&r.ctx, &r.turns, Some(&agent), true).await;
            (r, out)
        }
    };
    let (r, out) = round(vec![refused(12_000, 8192), text_reply("fine")]).await;
    assert_eq!(out, Outcome::Done);
    let t = r.turns.snapshot();
    assert_eq!((t.len(), t[3]["content"].as_str(), t[3]["error"].as_str()), (4, Some("fine"), None));
    let cut = t[2]["content"].as_str().unwrap();
    assert!(cut.starts_with("big.py lines 1-1900 of 1900\n1\tvalue"), "{}", &cut[..60]);
    assert!(cut.ends_with("[shortened to save context; call the tool again for the rest]"));
    let (sent, _) = requests(&r);
    let size = |b: &Value| (b["messages"].to_string().len() + b["tools"].to_string().len()) as f64;
    // the engine's own count of the first request says how much of its context the second one takes
    let tokens = size(&sent[2]) / (size(&sent[1]) / 12_000.0);
    assert!((4500.0..6200.0).contains(&tokens), "{tokens} tokens");
    // refused again: the reason is shown, and it is not sent a third time
    let (r, out) = round(vec![refused(12_000, 8192), refused(9000, 8192), text_reply("never")]).await;
    assert_eq!(out, Outcome::Stopped);
    let t = r.turns.snapshot();
    assert_eq!(t.len(), 4);
    assert!(t[3]["error"].as_str().unwrap().starts_with("The model's context (8,192 tokens) is too small"));
    assert_eq!(requests(&r).0.len(), 3);
}

#[tokio::test]
async fn a_refused_conversation_of_many_questions_is_summarized() {
    let long = "word ".repeat(600);
    let mut turns: Vec<Value> = (1..=5)
        .flat_map(|i| [user(&format!("Q{i} {long}")), json!({"role": "assistant", "content": format!("A{i} {long}")})])
        .collect();
    turns.push(user("Q6"));
    // the app thought the context was larger than it is, so nothing was summarized before
    let r = rig_with(131_072, turns, vec![&refused(8600, 8192), &text_reply("fine")]).await;
    assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Done);
    let t = r.turns.snapshot();
    assert_eq!(t.iter().filter(|t| t["role"] == "summary").count(), 1);
    assert_eq!(t.last().unwrap()["content"], "fine");
    let (sent, asked) = requests(&r);
    assert_eq!((sent.len(), asked.len()), (2, 1));
    assert!(sent[1]["messages"].to_string().len() * 3 < sent[0]["messages"].to_string().len());
}

#[tokio::test]
async fn a_reply_that_fills_the_context_is_written_again_with_more_room() {
    let long = "word ".repeat(600);
    let mut turns: Vec<Value> = (1..=5)
        .flat_map(|i| [user(&format!("Q{i} {long}")), json!({"role": "assistant", "content": format!("A{i} {long}")})])
        .collect();
    turns.push(user("Q6"));
    let full = text("A long answ")
        + &frame(
            json!({"choices": [{"delta": {}, "finish_reason": "length"}], "usage": {"prompt_tokens": 9000, "completion_tokens": 1000}}),
        )
        + "data: [DONE]\n\n";
    let r = rig_with(10_000, turns.clone(), vec![&full, &text_reply("A long answer.")]).await;
    // under the point where the turns are summarized before a round
    r.turns.edit(9, |t| t["usage"] = json!({"prompt": 8000, "completion": 10}));
    assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Done);
    let t = r.turns.snapshot();
    assert_eq!(t.last().unwrap()["content"], "A long answer.");
    assert!(t.iter().any(|t| t["role"] == "summary"));
    // a model that reached the limit for one reply, with room left, is told so as before
    let short = text("A long answ")
        + &frame(
            json!({"choices": [{"delta": {}, "finish_reason": "length"}], "usage": {"prompt_tokens": 900, "completion_tokens": 1000}}),
        )
        + "data: [DONE]\n\n";
    let r = rig_with(10_000, vec![user("q")], vec![&short, &text_reply("never")]).await;
    assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Capped);
    assert!(r.turns.snapshot()[1]["error"].as_str().unwrap().contains("length limit"));
}

#[tokio::test]
async fn a_subagent_that_fills_its_context_goes_on_and_the_chat_too() {
    let task = call_reply(&[("t", "task", r#"{"task":"look"}"#)]);
    let reads: Vec<String> = [1, 400, 800]
        .iter()
        .map(|i| call_reply(&[(&format!("r{i}"), "read", &format!(r#"{{"path":"big.py","from":{i}}}"#))]))
        .collect();
    let refusal = refused(9000, 8192);
    let found = text_reply("found it");
    let done = text_reply("done");
    let r =
        rig_with(8192, vec![user("x")], vec![&task, &reads[0], &reads[1], &reads[2], &refusal, &found, &done]).await;
    std::fs::write(r.dir.path().join("big.py"), "value = compute(1, 'text')\n".repeat(2000)).unwrap();
    let agent = work(&r);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let t = r.turns.snapshot();
    assert_eq!(t[2]["content"], "found it");
    assert_eq!((t[2]["note"].as_str(), t[3]["content"].as_str()), (Some("3 steps"), Some("done")));
    assert_eq!(requests(&r).1.len(), 1, "one summary, in the subagent");
    assert!(t.iter().all(|t| t["role"] != "summary"), "the chat itself was not full");
}

#[tokio::test]
async fn results_are_sized_to_the_context_and_say_what_is_left() {
    let read = r#"{"path":"big.py"}"#;
    let calls: Vec<(&str, &str, &str)> =
        vec![("a", "read", read), ("b", "read", read), ("c", "search", r#"{"query":"compute"}"#), ("d", "list", "{}")];
    let r = rig_with(8192, vec![user("x")], vec![&call_reply(&calls), &text_reply("done")]).await;
    std::fs::write(r.dir.path().join("big.py"), "value = compute(1, 'some text')\n".repeat(1900)).unwrap();
    std::fs::create_dir(r.dir.path().join("many")).unwrap();
    for i in 0..900 {
        std::fs::write(r.dir.path().join(format!("many/file_{i}.txt")), "").unwrap();
    }
    let agent = work(&r);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let t = r.turns.snapshot();
    let results: Vec<&str> = t[2..6].iter().map(|t| t["content"].as_str().unwrap()).collect();
    let all: usize = results.iter().map(|r| r.len()).sum();
    assert!(all / 3 < 8192 * 45 / 100, "{all} bytes in all");
    let next = results[0].rsplit_once("[go on with from: ").unwrap().1;
    let next: usize = next.trim_end_matches(']').parse().unwrap();
    assert!(results[0].contains(&format!("\n{}\t", next - 1)) && !results[0].contains(&format!("\n{next}\t")));
    assert!(results[2].contains("matches: search for more exact text"), "{}", &results[2][results[2].len() - 90..]);
    assert_eq!(t[4]["note"], "200+ matches");
    assert_eq!(results[3], "many/\na.txt\nbig.py\n[900 more in the subfolders: list one of them]");
}

#[tokio::test]
async fn the_third_same_call_with_the_same_result_says_so() {
    let read = call_reply(&[("c", "read", r#"{"path":"a.txt"}"#)]);
    let r = rig_with(8192, vec![user("x")], vec![&read, &read, &read, &read, &text_reply("done")]).await;
    let agent = work(&r);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let t = r.turns.snapshot();
    let noted: Vec<bool> = t
        .iter()
        .filter(|t| t["role"] == "tool")
        .map(|t| t["content"].as_str().unwrap().contains("this same result 3 times"))
        .collect();
    assert_eq!(noted, [false, false, true, false]);
}

#[tokio::test]
async fn a_subagents_wait_for_the_engine_shows_on_its_step() {
    let parent = Turns::new(vec![json!({"role": "tool", "tool_call_id": "t", "content": ""})], None);
    let sub = Turns::following(vec![user("look")], &parent, 0);
    let m = sub.push(json!({"role": "assistant", "content": ""}));
    assert!(parent.snapshot()[0].get("retry").is_none_or(Value::is_null));
    sub.edit(m, |t| t["retry"] = json!({"why": "The engine stopped. Trying again.", "waiting": true}));
    assert_eq!(parent.snapshot()[0]["retry"]["why"], "The engine stopped. Trying again.");
    sub.edit(m, |t| t["retry"]["waiting"] = json!(false));
    assert!(parent.snapshot()[0]["retry"].is_null());
}

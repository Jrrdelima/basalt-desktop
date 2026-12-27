//! One round: the request, and the reply streamed into its turn piece by piece.
use std::sync::Arc;
use std::time::Instant;

use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::agents::Agent;
use crate::model::{error_text, stream_error, Sse, CUT_OFF};
use crate::runloop::{Ctx, Think};
use crate::turns::Turns;

pub enum Fail {
    Aborted,
    Error(String),
}

pub struct Round {
    pub finish: String,
    pub calls: Vec<Value>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// The engine defines effort semantics, including "none". Legacy Off is a separate switch.
pub fn think_fields(body: &mut Value, think: Option<&Think>) {
    match think {
        None => {}
        Some(Think::Off) => {
            body["enable_thinking"] = json!(false);
            body["chat_template_kwargs"] = json!({"enable_thinking": false});
        }
        Some(Think::On) => body["chat_template_kwargs"] = json!({"enable_thinking": true}),
        Some(Think::Effort(e)) => body["reasoning_effort"] = json!(e),
    }
}

/// Streamed tool calls arrive in pieces keyed by index: the id and name once, the arguments in fragments.
pub fn tool_deltas(acc: &mut Vec<Option<(String, String, String)>>, parts: &Value) {
    for p in parts.as_array().into_iter().flatten() {
        let i = p["index"].as_u64().unwrap_or(0) as usize;
        if acc.len() <= i {
            acc.resize(i + 1, None);
        }
        let e = acc[i].get_or_insert_with(Default::default);
        if let Some(id) = p["id"].as_str().filter(|x| !x.is_empty()) {
            e.0 = id.to_string();
        }
        if let Some(n) = p["function"]["name"].as_str().filter(|x| !x.is_empty()) {
            if e.1.is_empty() {
                e.1 = n.to_string();
            }
        }
        if let Some(a) = p["function"]["arguments"].as_str() {
            e.2.push_str(a);
        }
    }
}

pub fn finish_calls(acc: Vec<Option<(String, String, String)>>) -> Vec<Value> {
    acc.into_iter()
        .flatten()
        .enumerate()
        .map(|(i, (id, name, args))| {
            let id = if id.is_empty() { format!("call_{i}") } else { id };
            json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}})
        })
        .collect()
}

/// Stream one round into turn `m`: its text, reasoning, usage and stats; the finish reason and the calls it made.
pub async fn stream(
    ctx: &Arc<Ctx>,
    turns: &Arc<Turns>,
    m: usize,
    agent: Option<&Agent>,
    sent: Vec<Value>,
) -> Result<Round, Fail> {
    if ctx.cancel.is_cancelled() {
        return Err(Fail::Aborted);
    }
    let model = &ctx.model;
    let mut body = json!({
        "model": model.name, "messages": sent, "stream": true, "stream_options": {"include_usage": true},
    });
    think_fields(&mut body, model.think.as_ref());
    let rid = format!(
        "basalt-{:x}-{m}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    );
    *ctx.request.lock().unwrap() = Some(rid.clone());
    if let Some(a) = agent {
        body["tools"] = json!(a.tools);
        body["tool_choice"] = json!("auto");
    }
    let client = ctx.app.clients.get(&model.ep).map_err(Fail::Error)?;
    let t0 = Instant::now();
    let send = client
        .post(model.ep.url("/v1/chat/completions"))
        .bearer_auth(&model.ep.token)
        .header("accept", "text/event-stream")
        .header("x-client-request-id", &rid)
        .json(&body)
        .send();
    let resp = tokio::select! { _ = ctx.cancel.cancelled() => return Err(Fail::Aborted), r = send => r.map_err(|e| Fail::Error(e.to_string()))? };
    let status = resp.status();
    if !status.is_success() {
        return Err(Fail::Error(error_text(status.as_u16(), &resp.text().await.unwrap_or_default())));
    }
    let mut bytes = resp.bytes_stream();
    let (mut sse, mut tail) = (Sse::default(), Vec::<u8>::new());
    let (mut first, mut end): (Option<Instant>, Option<Instant>) = (None, None);
    let (mut chunks, mut finish, mut usage, mut acc) = (0u64, String::new(), Value::Null, Vec::new());
    // A tool call arrives whole: its tokens were made before the first piece, so a reply that starts with one has no speed.
    let mut timed = false;
    let mut done = false;
    let mut failed: Option<String> = None;
    'read: loop {
        let piece = tokio::select! { _ = ctx.cancel.cancelled() => break 'read, p = bytes.next() => p };
        let Some(piece) = piece else { break };
        let piece = match piece {
            Ok(p) => p,
            Err(_) => {
                failed = Some(CUT_OFF.into());
                break;
            }
        };
        tail.extend_from_slice(&piece);
        // keep a split multi-byte character for the next piece
        let ok = match std::str::from_utf8(&tail) {
            Ok(_) => tail.len(),
            Err(e) => e.valid_up_to(),
        };
        let text = String::from_utf8_lossy(&tail[..ok]).into_owned();
        tail.drain(..ok);
        for data in sse.feed(&text) {
            if data == "[DONE]" {
                done = true;
                break 'read;
            }
            let Ok(d) = serde_json::from_str::<Value>(&data) else { continue };
            // the engine failed after the stream began; it still ends the stream with [DONE]
            if !d["error"].is_null() {
                let begun = turns.read(|t| !s(&t[m], "content").is_empty() || !s(&t[m], "reasoning").is_empty());
                failed = Some(stream_error(&d["error"], begun));
                break 'read;
            }
            if d["usage"].is_object() {
                usage = d["usage"].clone();
            }
            let ch = &d["choices"][0];
            if let Some(f) = ch["finish_reason"].as_str() {
                finish = f.to_string();
            }
            let dl = &ch["delta"];
            if !dl.is_object() {
                continue;
            }
            if dl["tool_calls"].is_array() {
                tool_deltas(&mut acc, &dl["tool_calls"]);
            }
            let rc = dl["reasoning_content"]
                .as_str()
                .filter(|x| !x.is_empty())
                .or_else(|| dl["reasoning"].as_str())
                .unwrap_or("");
            let content = dl["content"].as_str().unwrap_or("");
            if rc.is_empty() && content.is_empty() && !dl["tool_calls"].is_array() {
                continue;
            }
            let now = Instant::now();
            if first.is_none() {
                first = Some(now);
                timed = !(rc.is_empty() && content.is_empty());
            }
            end = Some(now);
            chunks += 1;
            turns.edit(m, |t| {
                if !rc.is_empty() {
                    t["reasoning"] = json!(format!("{}{rc}", s(t, "reasoning")));
                }
                if !content.is_empty() {
                    t["content"] = json!(format!("{}{content}", s(t, "content")));
                }
            });
        }
    }
    if failed.is_none() && !done && !ctx.cancel.is_cancelled() {
        if let Some(d) = sse.rest() {
            done = d == "[DONE]";
        }
        if !done {
            failed = Some(CUT_OFF.into());
        }
    }
    let n = usage["completion_tokens"].as_u64().unwrap_or(chunks);
    let rate = match (first, end) {
        (Some(f), Some(e)) if timed && e > f && n > 1 => (n - 1) as f64 / e.duration_since(f).as_secs_f64(),
        _ => 0.0,
    };
    let stats = [
        (rate > 0.0).then(|| format!("{} tok/s", rate.round())),
        first.map(|f| format!("{:.2} s to first token", f.duration_since(t0).as_secs_f64())),
        (n > 0).then(|| format!("{n} tokens")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    turns.edit(m, |t| {
        if let Some(p) = usage["prompt_tokens"].as_u64() {
            t["usage"] = json!({"prompt": p, "completion": usage["completion_tokens"].as_u64().unwrap_or(n)});
        }
        t["stats"] = json!(stats);
    });
    if ctx.cancel.is_cancelled() {
        return Err(Fail::Aborted);
    }
    match failed {
        Some(e) => Err(Fail::Error(e)),
        None => Ok(Round { finish, calls: finish_calls(acc) }),
    }
}

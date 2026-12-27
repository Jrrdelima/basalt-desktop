//! The tool loop every agent shares: rounds of calls and results until the model answers. The workspace agent, its
//! subagents and Salty run through it. What a round sends is in `sent`, the request and its reply in `stream`.
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::agents::Agent;
use crate::app::App;
use crate::compact::{shorten, summarize_if_needed, used_tokens};
use crate::model::Endpoint;
use crate::sent::outgoing;
use crate::settings::Settings;
use crate::stream::{stream, Fail};
use crate::turns::Turns;

/// The model a conversation talks to and how: resolved by the app for each question.
#[derive(Clone)]
pub struct Model {
    /// The machine whose engine answers, and whose state and docs Salty reads.
    pub ep: Endpoint,
    pub name: String,
    /// How long the model thinks: off, on, or one of the engine's tiers; None (no pick yet, and Salty) leaves the
    /// template's default.
    pub think: Option<Think>,
    pub max_context: u64,
    /// Minutes the user's clock is behind UTC, for the time Salty tells.
    pub tz_min: i32,
}

/// What the assistant may do without asking. The user can change it while a reply runs, so it is read where it counts
/// (`Ctx::mode`), and nothing the model reads at the start of the chat depends on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Edits and commands wait for the user.
    #[default]
    Ask,
    /// Edits and commands run.
    Auto,
    /// Files stay as they are, and every command asks.
    Plan,
}

/// A thinking level the user picked, as the app sends it: `"off"`, `"on"` (a model with no tiers) or
/// `{"effort": "xhigh"}`, one of the tiers the engine reports for the model.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Think {
    Off,
    On,
    Effort(String),
}

pub struct Decision {
    pub yes: bool,
    /// Allow always: commands that start with this prefix run without asking in this folder from now on.
    pub prefix: Option<String>,
    /// Why the user denied it, for the model; may be empty.
    pub reason: String,
}

impl Decision {
    pub fn no() -> Self {
        Decision { yes: false, prefix: None, reason: String::new() }
    }
}

/// What a running question can ask of the world around it, and how it is stopped.
pub struct Ctx {
    pub app: Arc<App>,
    pub model: Model,
    /// How the agent works, as set in the app when the question was asked.
    pub settings: Settings,
    mode: Mutex<Mode>,
    pub cancel: CancellationToken,
    pub waiting: Mutex<std::collections::HashMap<String, oneshot::Sender<Decision>>>,
    /// The engine request streaming now, by the `x-client-request-id` it was sent with: what Answer now names.
    pub request: Mutex<Option<String>>,
    /// A summary of the older turns failed during this question: the rounds after it do not ask again.
    pub summary_failed: std::sync::atomic::AtomicBool,
}

impl Ctx {
    pub fn new(app: Arc<App>, model: Model, settings: Settings) -> Arc<Self> {
        Arc::new(Ctx {
            app,
            model,
            settings,
            mode: Default::default(),
            cancel: CancellationToken::new(),
            waiting: Default::default(),
            request: Default::default(),
            summary_failed: Default::default(),
        })
    }

    pub fn mode(&self) -> Mode {
        *self.mode.lock().unwrap()
    }

    /// From now on, also for a reply that runs.
    pub fn set_mode(&self, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
    }

    /// The user's decision on a held action; false when none waits under that id.
    pub fn decide(&self, id: &str, d: Decision) -> bool {
        match self.waiting.lock().unwrap().remove(id) {
            Some(tx) => tx.send(d).is_ok(),
            None => false,
        }
    }

    /// Stop: every held action is denied (so the model gets a result for every call id) and every stream in flight
    /// ends. Subagents share this context, so theirs end too.
    pub fn stop(&self) {
        // cancelled first: an action held after this point sees it and denies itself
        self.cancel.cancel();
        let held: Vec<_> = self.waiting.lock().unwrap().drain().collect();
        for (_, tx) in held {
            let _ = tx.send(Decision::no());
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done,
    Stopped,
    Capped,
}

type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The tool loop: stream a round; while it ends in tool calls, run them and ask again, at most the agent's rounds.
/// `main` is the chat itself (it compacts and measures speed); a subagent's turns are its own.
pub fn run<'a>(ctx: &'a Arc<Ctx>, turns: &'a Arc<Turns>, agent: Option<&'a Agent>, main: bool) -> Boxed<'a, Outcome> {
    Box::pin(async move {
        // Salty reads the live state at the start of each question; the block is rebuilt per question, never stacked,
        // and his config tool names the entries the config holds now, then engine and server
        let question = match agent {
            Some(a) if main && a.kind == crate::agents::Kind::Salty => {
                let src = crate::salty::gather(&ctx.app, &ctx.model.ep).await;
                let state = crate::salty::snapshot(&src, &ctx.model.name, &crate::app::clock(ctx.model.tz_min));
                Some((state, a.clone().with_config(&crate::salty::config_files(&src))))
            }
            _ => None,
        };
        let (state, agent) = match &question {
            Some((st, a)) => (Some(st), Some(a)),
            None => (None, agent),
        };
        for round in 0.. {
            if main {
                if shorten(turns, ctx.model.max_context) > 0 {
                    // the shortened results show in the next round's count, which decides on a summary
                    turns.flush();
                } else {
                    summarize_if_needed(ctx, turns, agent, state.map(String::as_str)).await;
                }
            }
            let m = turns.push(json!({"role": "assistant", "content": "", "reasoning": ""}));
            turns.flush();
            let last = agent.is_some_and(|a| a.max_rounds > 0 && round >= a.max_rounds);
            let mut sent = turns.read(|t| outgoing(&t[..m], agent, state.map(String::as_str)));
            if let (Some(a), true) = (agent, last) {
                sent.push(json!({"role": "system", "content": a.last_round}));
            }
            let (mut calls, mut error, mut ended) = (vec![], None, None);
            match stream(ctx, turns, m, agent.filter(|_| !last), sent).await {
                Err(Fail::Aborted) => ended = Some(Outcome::Stopped),
                Err(Fail::Error(e)) => (error, ended) = (Some(e), Some(Outcome::Stopped)),
                Ok(r) if r.finish == "length" => {
                    let used = turns.read(|t| used_tokens(&t[m..=m]));
                    (error, ended) = (Some(no_room(used, ctx.model.max_context).into()), Some(Outcome::Capped));
                }
                Ok(r) => match agent.filter(|_| r.finish == "tool_calls" && !r.calls.is_empty()) {
                    None => ended = Some(Outcome::Done),
                    Some(a) if last => {
                        error = Some(format!("{} kept calling tools after the budget ran out.", a.name));
                        ended = Some(Outcome::Capped);
                    }
                    Some(_) => calls = r.calls,
                },
            }
            // a round is closed here, in one edit: no patch shows half of its end
            turns.edit(m, |t| {
                if ended == Some(Outcome::Stopped) && error.is_none() {
                    t["stopped"] = json!(true);
                }
                if let Some(e) = &error {
                    t["error"] = json!(e);
                }
                if !calls.is_empty() {
                    t["tool_calls"] = json!(calls);
                }
            });
            let (Some(agent), None) = (agent, &ended) else { return ended.unwrap_or(Outcome::Done) };
            if let Err(e) = call_tools(ctx, turns, agent, &calls).await {
                turns.edit(m, |t| t["error"] = json!(format!("Could not save this chat. {e}")));
                return Outcome::Stopped;
            }
        }
        unreachable!()
    })
}

/// Why a reply ended at its length: the chat is full, or the model's own limit for one reply.
fn no_room(used: u64, limit: u64) -> &'static str {
    if limit > 0 && used >= limit - limit / 100 {
        "This chat ran out of room. Start a new chat or raise the context in Model settings."
    } else {
        "The reply reached its length limit. Ask for a shorter answer or split the request into smaller steps."
    }
}

/// Run a round's calls, each on a tool turn of its own: neighbouring calls the agent marks parallel together, the rest
/// one at a time, in order. The chat is saved after each batch; when it cannot be, the calls left are not run.
async fn call_tools(ctx: &Arc<Ctx>, turns: &Arc<Turns>, agent: &Agent, calls: &[Value]) -> Result<(), String> {
    let mut i = 0;
    while i < calls.len() {
        let mut j = i + 1;
        if agent.parallel(&calls[i]) {
            while j < calls.len() && agent.parallel(&calls[j]) {
                j += 1;
            }
        }
        let batch: Vec<(&Value, usize)> = calls[i..j]
            .iter()
            .map(|c| (c, turns.push(json!({"role": "tool", "tool_call_id": c["id"], "content": ""}))))
            .collect();
        turns.flush();
        futures_util::future::join_all(batch.into_iter().map(|(c, t)| async move {
            let out = crate::tools::exec(ctx, agent, c, turns, t).await.unwrap_or_else(|e| format!("Error: {e}"));
            turns.edit(t, |x| x["content"] = json!(out));
            turns.flush();
        }))
        .await;
        turns.checkpoint(&ctx.app)?;
        i = j;
    }
    Ok(())
}

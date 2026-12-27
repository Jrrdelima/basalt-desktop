//! Sending: what the user wrote goes to the Agent, waits while a reply runs or the model is on its way, and comes back
//! when it could not be sent.
use crate::{
    asking::{Mode, questions},
    chat::{edit_key, held},
    state::*,
};
use serde_json::{Value as V, json};

/// A message of a chat that is no longer open.
pub struct Deferred {
    pub(crate) body: V,
    pub(crate) picked: String,
    /// It goes out when the chat's reply ends; otherwise it comes back as a draft when the chat is opened.
    pub(crate) waiting: bool,
}
impl State {
    pub fn send(&mut self, salty: bool) {
        if self.conv(salty).reading_files > 0 {
            return;
        }
        let key = if salty { "salty" } else { "message" };
        self.enqueue(salty, self.field(key).trim().into(), None);
    }
    pub(crate) fn enqueue(&mut self, salty: bool, prompt: String, from: Option<usize>) {
        let c = self.conv(salty);
        let files = match from {
            Some(i) => list(&c.turns[i]["files"]),
            None => &c.files,
        };
        if (prompt.is_empty() && files.is_empty()) || (!salty && c.folder.is_null()) || !held(&c.turns).is_empty() {
            return;
        }
        if c.queued.is_some() {
            self.error = "There is already a message waiting.".into();
            return;
        }
        let mut body = json!({"text":prompt,"files":files,"agent":if salty{"salty"}else{"work"},
            "mode":if salty{"ask"}else{c.mode.id()},
            "tz_min":-chrono::Local::now().offset().local_minus_utc()/60});
        if let Some(i) = from {
            body["from"] = json!(i)
        }
        if !salty && !questions(c).is_empty() {
            // it answers the question that is open, where a message from before waits for that
            body["answers"] = json!(true);
        }
        let model = if salty { self.model() } else { self.chat_model() };
        if model.is_empty() && !self.model_coming() {
            self.error = "Choose a model in Models or start the engine before sending.".into();
            return;
        }
        if files.iter().any(|f| f["image"].is_string()) && self.model_images(model) == Some(false) {
            self.error = self.no_images(model);
            return;
        }
        if from.is_none() {
            self.fields.remove(if salty { "salty" } else { "message" });
            self.conv_mut(salty).files.clear();
        }
        if self.conv(salty).edit.is_some() {
            self.cancel_edit(salty);
        }
        self.conv_mut(salty).queued = Some(body);
        self.send_queued();
    }
    pub fn send_queued(&mut self) {
        self.pass_answer();
        for salty in [false, true] {
            if (if salty { self.model() } else { self.chat_model() }).is_empty() {
                continue;
            }
            let c = self.conv_mut(salty);
            if c.streaming || c.queued.is_none() {
                continue;
            }
            if !questions(c).is_empty() && c.queued.as_ref().is_some_and(|q| q["answers"] != true) {
                continue;
            }
            c.streaming = true;
            let generation = c.generation;
            if c.id.is_empty() {
                let body = if salty { json!({"ephemeral":true}) } else { json!({"folder":c.folder}) };
                // the message goes on when another chat is opened before this one exists
                let leaving = c.queued.clone().map(|body| (body, c.picked.clone()));
                self.request("agent:request", json!(["POST", "/a/v1/chats", body]), move |s, r| {
                    if s.conv(salty).generation != generation {
                        match r {
                            Ok(v) if salty => s.discard_salty(text(&v["id"])),
                            Ok(v) => {
                                if let Some((body, picked)) = leaving {
                                    s.send_unopened(text(&v["id"]).into(), picked, body);
                                }
                            }
                            Err(e) if !salty => s.error = e,
                            Err(_) => {}
                        }
                        return;
                    }
                    match r {
                        Ok(v) => {
                            s.conv_mut(salty).id = text(&v["id"]).into();
                            s.conv_mut(salty).seq = v["seq"].as_u64().unwrap_or_default();
                            if !salty {
                                s.unfold_for(&s.chat.folder.clone());
                            }
                            s.transmit(salty);
                        }
                        Err(e) => s.unsent(salty, e),
                    }
                });
            } else {
                self.transmit(salty)
            }
        }
    }
    pub(crate) fn unsent(&mut self, salty: bool, error: String) {
        self.error = error;
        self.conv_mut(salty).streaming = false;
        self.restore_queue(salty);
    }
    pub fn restore_queue(&mut self, salty: bool) {
        let key = if salty { "salty" } else { "message" };
        if let Some(i) = self.conv(salty).queued.as_ref().and_then(|v| v["from"].as_u64()) {
            let v = self.conv_mut(salty).queued.take().unwrap();
            self.begin_edit(salty, i as usize);
            if self.conv(salty).edit.is_some() {
                self.fields.insert(edit_key(salty), text(&v["text"]).into());
            }
            return;
        }
        if let Some(v) = self.conv_mut(salty).queued.take() {
            let draft = [text(&v["text"]), self.field(key)]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            self.fields.insert(key, draft);
            self.conv_mut(salty).files.splice(..0, list(&v["files"]).iter().cloned());
        }
    }
    pub(crate) fn transmit(&mut self, salty: bool) {
        let c = self.conv_mut(salty);
        let id = c.id.clone();
        let Some(mut body) = c.queued.take() else {
            c.streaming = false;
            return;
        };
        let model = if salty { self.model() } else { self.chat_model() };
        if model.is_empty() {
            self.conv_mut(salty).queued = Some(body);
            self.conv_mut(salty).streaming = false;
            return;
        }
        let vision = self.model_images(model).unwrap_or_default();
        if !vision && list(&body["files"]).iter().any(|f| f["image"].is_string()) {
            let error = self.no_images(model);
            self.conv_mut(salty).queued = Some(body);
            self.unsent(salty, error);
            return;
        }
        self.complete(salty, model.to_owned(), vision, &mut body);
        let picked = self.conv(salty).picked.clone();
        let args = json!(["POST", format!("/a/v1/chats/{id}/send"), body, true]);
        self.request("agent:request", args, move |s, r| {
            let Err(e) = r else {
                if !salty && s.chat.id == id {
                    s.confirm_mode(Mode::of(&body["mode"]));
                }
                // the chat is the newest of its project now
                return if !salty {
                    s.load_chats()
                };
            };
            if s.conv(salty).id == id {
                s.conv_mut(salty).queued = Some(body);
                s.unsent(salty, e)
            } else if !salty {
                // another chat is open now: the message waits to be opened again
                s.error = e;
                s.deferred.insert(id, Deferred { body, picked, waiting: false });
            }
        });
    }
    /// What the Agent needs to run the question besides the question: the model and how it is asked.
    pub(crate) fn complete(&self, salty: bool, model: String, vision: bool, body: &mut V) {
        body["model"] = json!(model);
        if !salty && let Some(think) = self.think_value() {
            body["think"] = think;
        }
        body["max_context"] = json!(self.frame["engine"]["max_context"].as_u64().unwrap_or_default());
        body["vision"] = json!(vision);
    }
    /// Send a question in a chat that is not the open one (it was left while its first message was being created).
    pub(crate) fn send_unopened(&mut self, id: String, picked: String, mut body: V) {
        let model = self.model_of(&picked).to_owned();
        let vision = self.model_images(&model).unwrap_or_default();
        let error = if model.is_empty() && !self.model_coming() {
            "Choose a model in Models or start the engine before sending.".into()
        } else if !vision && list(&body["files"]).iter().any(|f| f["image"].is_string()) {
            self.no_images(&model)
        } else {
            String::new()
        };
        if !error.is_empty() {
            self.error = error;
            self.deferred.insert(id, Deferred { body, picked, waiting: false });
            return;
        }
        self.complete(false, model, vision, &mut body);
        let args = json!(["POST", format!("/a/v1/chats/{id}/send"), body, true]);
        self.request("agent:request", args, move |s, r| {
            let Err(e) = r else { return s.load_chats() };
            if s.chat.id == id {
                s.chat.queued = Some(body);
                s.unsent(false, e)
            } else {
                s.error = e;
                s.deferred.insert(id, Deferred { body, picked, waiting: false });
            }
        });
    }
}

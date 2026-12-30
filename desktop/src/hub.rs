//! A pack from any Hugging Face repository: the person gives the repository's link, picks one of its `.basalt` files
//! and the Manager downloads it to the models folder, as it does a catalog model's.
use crate::state::*;
use basalt_common::packs;
use serde_json::{Value as V, json};

pub const MODAL: &str = "hub";
/// The input that holds the link.
pub const FIELD: &str = "hub-link";

#[derive(Default)]
pub struct Hub {
    /// The repository whose files are listed, as `owner/name`.
    pub repo: String,
    /// Its listing (`GET /m/v1/models/files`), null until it comes.
    pub files: V,
    /// The selected file's path in the repository.
    pub chosen: String,
    /// The link the listing is of.
    found: String,
    finding: bool,
    starting: bool,
    serial: u64,
}

/// What a link names: a repository and, when the link is of a file, that file's path in it.
#[derive(Debug, PartialEq)]
pub struct Link {
    pub repo: String,
    pub file: Option<String>,
}

/// One file as the dialog lists it.
pub struct Pack<'a> {
    pub path: &'a str,
    pub name: &'a str,
    pub size: f64,
}

/// What the dialog's button does.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The field is empty.
    Wait,
    Find,
    Finding,
    /// Download the selected file: its size in bytes.
    Download(f64),
    /// Go on with its paused download.
    Resume,
    Starting,
    Downloading,
    /// Add the file, which is here but not in the config, to the models.
    Add,
    Installed,
    /// The models folder has less free space than it needs: its size in bytes.
    NeedsFree(f64),
}

const NOT_A_LINK: &str = "Paste the link of a model on Hugging Face, like https://huggingface.co/owner/model.";
/// First parts of a huggingface.co address that are not an owner of models.
const NOT_OWNERS: [&str; 8] = ["datasets", "spaces", "collections", "papers", "docs", "blog", "models", "api"];

/// Read `text` as a link to a model repository or to a file of one, or as `owner/name`.
pub fn parse(text: &str) -> Result<Link, &'static str> {
    let text = text.trim();
    let address = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"));
    let hosts = ["huggingface.co/", "www.huggingface.co/", "hf.co/"];
    let rest = address.unwrap_or(text);
    let rest = match hosts.iter().find_map(|h| rest.strip_prefix(h)) {
        Some(path) => path,
        None if address.is_none() => rest,
        None => return Err(NOT_A_LINK),
    };
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let [owner, name, rest @ ..] = parts.as_slice() else { return Err(NOT_A_LINK) };
    let valid = |p: &str| {
        p.starts_with(|c: char| c.is_ascii_alphanumeric())
            && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !valid(owner) || !valid(name) || NOT_OWNERS.contains(owner) {
        return Err(NOT_A_LINK);
    }
    let repo = format!("{owner}/{name}");
    let file = match rest {
        ["tree" | "blob" | "resolve", branch, ..] if *branch != "main" => {
            return Err("Only a repository's main branch can be downloaded.");
        }
        ["blob" | "resolve", _, file @ ..] if !file.is_empty() => {
            let file = file.join("/");
            Some(urlencoding::decode(&file).map_err(|_| NOT_A_LINK)?.into_owned())
        }
        _ => None,
    };
    Ok(Link { repo, file })
}

/// A pack outside the catalog that the config does not name: the Installed list leaves it out.
fn unlisted(local: &V) -> bool {
    text(&local["model"]).is_empty() && text(&local["name"]).is_empty()
}

impl State {
    pub fn open_hub(&mut self) {
        self.hub = Hub { serial: self.hub.serial + 1, ..Default::default() };
        self.fields.insert(FIELD, String::new());
        self.error.clear();
        self.modal = Some(MODAL.into());
        self.focus = Some(FIELD);
    }
    /// Forget the listing: a reply that comes after is dropped.
    pub fn stop_hub(&mut self) {
        self.hub = Hub { serial: self.hub.serial + 1, ..Default::default() };
    }
    /// The repository's packs, by name.
    pub fn hub_packs(&self) -> Vec<Pack<'_>> {
        let mut packs: Vec<Pack> = list(&self.hub.files)
            .iter()
            .filter_map(|f| {
                let path = text(&f["file"]);
                Some(Pack { path, name: packs::local_name(path)?, size: number(&f["size"]) })
            })
            .collect();
        packs.sort_by_key(|p| p.name.to_lowercase());
        packs
    }
    /// What the button does now; `free` is the models folder's free space in bytes, when known.
    pub fn hub_step(&self, free: Option<f64>) -> Step {
        let link = self.field(FIELD).trim();
        if self.hub.finding {
            return Step::Finding;
        }
        if link.is_empty() {
            return Step::Wait;
        }
        let packs = self.hub_packs();
        let Some(pack) = packs.iter().find(|p| p.path == self.hub.chosen).filter(|_| link == self.hub.found) else {
            return Step::Find;
        };
        if self.hub.starting {
            Step::Starting
        } else if self.transfers.active.contains_key(pack.name) {
            Step::Downloading
        } else if let Some(local) = list(&self.models["local"]).iter().find(|p| p["file"] == pack.name) {
            if unlisted(local) { Step::Add } else { Step::Installed }
        } else if self.paused(pack.name) {
            Step::Resume
        } else if free.is_some_and(|f| f < pack.size) {
            Step::NeedsFree(pack.size)
        } else {
            Step::Download(pack.size)
        }
    }
    /// Do what the button says.
    pub fn act_on_hub(&mut self, free: Option<f64>) {
        match self.hub_step(free) {
            Step::Find => self.find_hub(),
            Step::Download(_) | Step::Resume => self.download_hub(),
            Step::Add => {
                let name = packs::local_name(&self.hub.chosen).unwrap_or_default().to_owned();
                self.modal = None;
                self.stop_hub();
                self.open_tab(ServerTab::Installed);
                self.add_downloaded(&name);
            }
            _ => {}
        }
    }
    fn find_hub(&mut self) {
        self.stop_hub();
        self.error.clear();
        let found = self.field(FIELD).trim().to_owned();
        let link = match parse(&found) {
            Ok(link) => link,
            Err(e) => {
                self.error = e.into();
                return;
            }
        };
        self.hub.finding = true;
        let serial = self.hub.serial;
        let route = format!("/m/v1/models/files?repo={}", encode(&link.repo));
        self.request("manager:request", json!(["GET", route]), move |s, r| {
            if s.hub.serial != serial {
                return;
            }
            s.hub.finding = false;
            let files = match r {
                Ok(files) => files,
                Err(e) => {
                    s.error = e;
                    return;
                }
            };
            let chosen = match &link.file {
                Some(file) => list(&files).iter().find(|f| f["file"] == *file),
                None => packs::pick(list(&files), "", |f| text(&f["file"])),
            };
            match (chosen, link.file) {
                (Some(f), _) => s.hub.chosen = text(&f["file"]).to_owned(),
                (None, Some(file)) if !list(&files).is_empty() => {
                    s.error = format!("{} has no {file} that Basalt can run. Pick one of its files.", link.repo);
                }
                (None, _) => {
                    s.error = format!("{} has no .basalt file. Basalt runs only models packed as .basalt.", link.repo);
                    return;
                }
            }
            s.hub.repo = link.repo;
            s.hub.files = files;
            s.hub.found = found;
        });
    }
    /// Put a downloaded pack that no catalog model claims in the config, as Add file does, so it is listed and can run.
    pub(crate) fn add_downloaded(&mut self, file: &str) {
        let file = file.to_owned();
        self.request("manager:request", json!(["GET", "/m/v1/models"]), move |s, r| {
            let models = match r {
                Ok(models) => models,
                Err(e) => {
                    s.error = e;
                    return;
                }
            };
            let Some(mut pack) = list(&models["local"]).iter().find(|p| p["file"] == file && unlisted(p)).cloned()
            else {
                return;
            };
            pack["name"] = json!(file.trim_end_matches(".basalt"));
            s.request("manager:request", json!(["GET", "/m/v1/config"]), move |s, r| match r {
                Ok(cfg) => {
                    // the person may have opened a dialog since: adding the pack leaves it open
                    let open = s.modal.take();
                    s.register_pack(&cfg, &pack);
                    s.modal = open;
                }
                Err(e) => s.error = e,
            });
        });
    }
    fn download_hub(&mut self) {
        self.hub.starting = true;
        self.error.clear();
        let serial = self.hub.serial;
        let body = json!({"repo": self.hub.repo, "file": self.hub.chosen});
        self.request("manager:request", json!(["POST", "/m/v1/models/download", body]), move |s, r| {
            let open = s.hub.serial == serial;
            if open {
                s.hub.starting = false;
            }
            match r {
                Ok(_) => {
                    if open && s.modal.as_deref() == Some(MODAL) {
                        s.modal = None;
                        s.stop_hub();
                        s.open_tab(ServerTab::Downloads);
                    }
                    s.inventory()
                }
                Err(e) => s.error = e,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(repo: &str, file: Option<&str>) -> Result<Link, &'static str> {
        Ok(Link { repo: repo.into(), file: file.map(str::to_owned) })
    }
    fn typed(value: &str) -> State {
        let mut s = State::default();
        s.open_hub();
        s.fields.insert(FIELD, value.into());
        s
    }
    /// The dialog after `o/r` answered with `files`.
    fn listed(files: V) -> State {
        let mut s = typed("https://huggingface.co/o/r");
        s.act_on_hub(None);
        let id = s.outbox[0]["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":files}}));
        s.outbox.clear();
        s
    }

    #[test]
    fn a_link_names_a_repository_and_a_file_link_its_file() {
        for whole in [
            "https://huggingface.co/o/r-1.0_x",
            " http://huggingface.co/o/r-1.0_x/ ",
            "https://www.huggingface.co/o/r-1.0_x?library=basalt#files",
            "https://hf.co/o/r-1.0_x/tree/main",
            "https://huggingface.co/o/r-1.0_x/discussions/3",
            "huggingface.co/o/r-1.0_x",
            "o/r-1.0_x",
        ] {
            assert_eq!(parse(whole), link("o/r-1.0_x", None), "{whole}");
        }
        for file in [
            "https://huggingface.co/o/r/blob/main/v/a%20b.basalt",
            "https://huggingface.co/o/r/resolve/main/v/a%20b.basalt?download=true",
        ] {
            assert_eq!(parse(file), link("o/r", Some("v/a b.basalt")), "{file}");
        }
    }
    #[test]
    fn what_is_not_a_model_link_is_refused_without_a_request() {
        for other in [
            "",
            "qwen",
            "https://huggingface.co/o",
            "https://example.com/o/r",
            "https://huggingface.co.example.com/o/r",
            "https://huggingface.co/datasets/o/r",
            "https://huggingface.co/spaces/o/r",
            "https://huggingface.co/../r",
            "o/r r",
            "o/%2e%2e",
        ] {
            assert_eq!(parse(other), Err(NOT_A_LINK), "{other}");
        }
        for branch in ["https://huggingface.co/o/r/tree/dev", "https://huggingface.co/o/r/blob/dev/a.basalt"] {
            assert!(parse(branch).unwrap_err().contains("main branch"), "{branch}");
        }
        let mut s = typed("https://example.com/o/r");
        s.act_on_hub(None);
        assert_eq!(s.error, NOT_A_LINK);
        assert!(s.outbox.is_empty());
        assert_eq!(s.hub_step(None), Step::Find);
    }
    #[test]
    fn a_link_lists_the_packs_and_downloads_the_chosen_one() {
        let mut s = typed("https://huggingface.co/o/r");
        assert_eq!(s.hub_step(None), Step::Find);
        s.act_on_hub(None);
        assert_eq!(s.hub_step(None), Step::Finding);
        assert_eq!(s.outbox[0]["args"], json!(["GET", "/m/v1/models/files?repo=o%2Fr"]));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":[
            {"file":"v/b-MXFP8.basalt","size":60},{"file":"v/a-NVFP4.basalt","size":30}]}}));
        assert_eq!(s.hub_packs().iter().map(|p| p.name).collect::<Vec<_>>(), ["a-NVFP4.basalt", "b-MXFP8.basalt"]);
        assert_eq!(s.hub.chosen, "v/a-NVFP4.basalt");
        assert_eq!(s.hub_step(Some(20.)), Step::NeedsFree(30.));
        assert_eq!(s.hub_step(Some(40.)), Step::Download(30.));
        s.hub.chosen = "v/b-MXFP8.basalt".into();
        s.act_on_hub(None);
        assert_eq!(s.hub_step(None), Step::Starting);
        s.act_on_hub(None);
        assert_eq!(s.outbox.len(), 2, "one click, one download");
        assert_eq!(
            s.outbox[1]["args"],
            json!(["POST","/m/v1/models/download",{"repo":"o/r","file":"v/b-MXFP8.basalt"}])
        );
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"id":"b-MXFP8.basalt"}}}));
        assert!(s.modal.is_none());
        assert!(s.tab() == ServerTab::Downloads);
        assert!(s.outbox.iter().any(|q| q["args"] == json!(["GET", "/m/v1/models"])));
    }
    #[test]
    fn a_file_link_selects_that_file() {
        for (file, chosen) in [("b.basalt", "b.basalt"), ("gone.basalt", "")] {
            let mut s = typed(&format!("https://huggingface.co/o/r/blob/main/{file}"));
            s.act_on_hub(None);
            s.receive(json!({"id":1,"reply":{"ok":true,"value":[{"file":"a-NVFP4.basalt"},{"file":"b.basalt"}]}}));
            assert_eq!(s.hub.chosen, chosen);
            assert_eq!(s.error.is_empty(), !chosen.is_empty());
            assert_eq!(s.hub_packs().len(), 2);
        }
    }
    #[test]
    fn a_repository_without_packs_says_so() {
        let s = listed(json!([]));
        assert!(s.error.contains("o/r has no .basalt file"), "{}", s.error);
        assert_eq!(s.hub_step(None), Step::Find);
    }
    #[test]
    fn a_file_already_here_is_not_downloaded_again() {
        let mut s = listed(json!([{"file":"v/a.basalt","size":30}]));
        s.models = json!({"paused":[{"file":"a.basalt","done":10}]});
        assert_eq!(s.hub_step(Some(25.)), Step::Resume);
        s.transfer_event(&json!({"id":"a.basalt","state":"running"}));
        assert_eq!(s.hub_step(None), Step::Downloading);
        s.transfers.active.clear();
        for listed in [json!({"file":"a.basalt","name":"A"}), json!({"file":"a.basalt","model":"catalog-id"})] {
            s.models = json!({"local":[listed]});
            assert_eq!(s.hub_step(None), Step::Installed);
            s.act_on_hub(None);
            assert!(s.outbox.is_empty());
        }
        s.models = json!({"local":[{"file":"a.basalt"}]});
        assert_eq!(s.hub_step(None), Step::Add);
        s.act_on_hub(None);
        assert!(s.modal.is_none() && s.tab() == ServerTab::Installed);
        assert!(s.outbox.iter().any(|q| q["args"] == json!(["GET", "/m/v1/models"])));
    }
    #[test]
    fn a_finished_download_outside_the_catalog_goes_into_the_config() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"known","packs":["known.basalt"]}]}});
        s.page = Page::Chat;
        s.transfer_event(&json!({"id":"known.basalt","file":"known.basalt","state":"done"}));
        assert!(s.outbox.is_empty(), "a catalog model is listed as it is");
        s.transfer_event(&json!({"id":"a.basalt","file":"a.basalt","state":"done"}));
        assert_eq!(s.outbox[0]["args"], json!(["GET", "/m/v1/models"]));
        s.modal = Some("switcher".into());
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"local":[
            {"file":"b.basalt","path":"/m/b.basalt"},{"file":"a.basalt","path":"/m/a.basalt"}]}}}));
        assert_eq!(s.outbox[1]["args"], json!(["GET", "/m/v1/config"]));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"text":"{\"models\":[]}","revision":"r"}}}));
        let put = s.outbox.last().unwrap()["args"].clone();
        assert_eq!((&put[0], &put[1]), (&json!("PUT"), &json!("/m/v1/config")));
        assert!(text(&put[2]["text"]).contains("/m/a.basalt"), "{put}");
        assert!(!text(&put[2]["text"]).contains("/m/b.basalt"));
        assert_eq!(s.modal.as_deref(), Some("switcher"));
        // one the config names already is left alone
        let sent = s.outbox.len();
        s.transfer_event(&json!({"id":"a.basalt","file":"a.basalt","state":"done"}));
        s.receive(json!({"id":s.outbox.last().unwrap()["id"],"reply":{"ok":true,"value":{"local":[
            {"file":"a.basalt","path":"/m/a.basalt","name":"A"}]}}}));
        assert_eq!(s.outbox.len(), sent + 1);
    }
    #[test]
    fn a_changed_link_is_looked_up_before_anything_downloads() {
        let mut s = listed(json!([{"file":"a.basalt","size":30}]));
        s.fields.insert(FIELD, "https://huggingface.co/o/other".into());
        assert_eq!(s.hub_step(None), Step::Find);
        s.act_on_hub(None);
        assert_eq!(s.outbox[0]["args"], json!(["GET", "/m/v1/models/files?repo=o%2Fother"]));
        assert!(s.hub_packs().is_empty());
    }
    #[test]
    fn a_reply_after_the_dialog_closed_is_dropped() {
        let mut s = typed("o/r");
        s.act_on_hub(None);
        s.modal = None;
        s.stop_hub();
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"offline"}}));
        assert!(s.error.is_empty() && s.hub.files.is_null());
    }
}

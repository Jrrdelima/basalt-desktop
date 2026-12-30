//! The dialog that downloads a pack from a Hugging Face link: the link, the repository's files and one button.
use super::{dialog::*, panels::file_size, settings_view::model_disk, shell::*, *};
use basalt_desktop::hub::{FIELD, Step};

const INK: u32 = 0xe9eaec;
const CARD2: u32 = 0x1e1f23;

fn free_bytes(s: &State) -> Option<f64> {
    model_disk(s)["free_mib"].as_f64().map(|n| n * 1048576.)
}

/// What Enter in the field and the button do.
pub(super) fn submit(s: &mut State) {
    let free = free_bytes(s);
    s.act_on_hub(free)
}

fn face(step: Step) -> (String, bool) {
    match step {
        Step::Wait => ("Find files".into(), false),
        Step::Find => ("Find files".into(), true),
        Step::Finding => ("Finding…".into(), false),
        Step::Download(n) => (format!("Download {}", file_size(n)), true),
        Step::Resume => ("Resume download".into(), true),
        Step::Starting => ("Starting…".into(), false),
        Step::Downloading => ("Downloading".into(), false),
        Step::Add => ("Add model".into(), true),
        Step::Installed => ("Installed".into(), false),
        Step::NeedsFree(n) => (format!("Needs {} free", file_size(n)), false),
    }
}

impl Desktop {
    pub(super) fn hub_dialog(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let mut files = scroll("hub-files").flex_initial().min_h_0().gap(px(2.)).measure("hub-files", cx);
        for (i, pack) in s.hub_packs().into_iter().enumerate() {
            let on = pack.path == s.hub.chosen;
            let path = pack.path.to_owned();
            let line = row()
                .w_full()
                .flex_none()
                .px(px(12.))
                .py(px(9.))
                .gap(px(12.))
                .rounded(px(8.))
                .when(on, |d| d.bg(rgb(CARD2)))
                .when(!on, |d| d.hover(|d| d.bg(rgb(0x1c1d21))))
                .child(
                    row()
                        .w(px(20.))
                        .flex_none()
                        .justify_center()
                        .when(on, |d| d.child(icon("check").size(px(17.)).text_color(rgb(ACCENT)))),
                )
                .child(ellipsized_middle(pack.name.to_owned(), "BasaltMedium", 14., INK))
                .child(label(file_size(pack.size), 14., SOFT).flex_none())
                .measure(format!("hub-file-{i}"), cx);
            files = files.child(action(cx, ("hub-file", i), line, move |s| s.hub.chosen = path.clone()));
        }
        let (title, enabled) = face(s.hub_step(free_bytes(s)));
        let accept = if enabled {
            action(cx, "hub-act", dialog_accept(title).measure("hub-act", cx), submit).into_any_element()
        } else {
            dialog_disabled(title).measure("hub-act", cx).into_any_element()
        };
        let listed = !s.hub.repo.is_empty();
        dialog_layer(
            dialog_card()
                .w(px(600.))
                .measure("hub-dialog", cx)
                .child(dialog_header("Download from Hugging Face", "close-modal", dismiss_dialog, cx))
                .child(dialog_summary("Paste the link of a model that has .basalt files."))
                .child(self.field(FIELD).flex_none().measure("hub-field", cx))
                .when(listed, |d| d.child(label(s.hub.repo.clone(), 13., SOFT).flex_none().mt(px(6.)).truncate()))
                .when(listed, |d| d.child(files))
                .when(!s.error.is_empty(), |d| {
                    d.child(label(s.error.clone(), 14., RED).flex_none().measure("hub-error", cx))
                })
                .child(
                    dialog_actions()
                        .child(action(cx, "hub-cancel", dialog_cancel().measure("hub-cancel", cx), dismiss_dialog))
                        .child(accept),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Page, json, window_tests::window};
    use gpui::{TestAppContext, px, size};

    #[gpui::test]
    fn a_pasted_link_lists_the_files_and_the_button_downloads_the_picked_one(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Models);
        for (width, height) in [(1280., 800.), (700., 560.)] {
            win.simulate_resize(size(px(width), px(height)));
            win.update(|_, app| view.update(app, |ui, _| ui.s.outbox.clear()));
            win.run_until_parked();
            let open = win.debug_bounds("add-link").expect("the button on the Models page").center();
            win.simulate_click(open, Default::default());
            win.run_until_parked();
            win.simulate_input("https://huggingface.co/o/r");
            win.simulate_keystrokes("enter");
            win.run_until_parked();
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    let sent = ui.s.outbox.last().expect("a request").clone();
                    assert_eq!(sent["args"], json!(["GET", "/m/v1/models/files?repo=o%2Fr"]), "{width}");
                    let files: Vec<_> =
                        (10..40).map(|i| json!({"file":format!("m-{i}.basalt"),"size":i * 1_000_000_000u64})).collect();
                    ui.s.receive(json!({"id":sent["id"],"reply":{"ok":true,"value":files}}));
                    ui.sync(w, cx)
                })
            });
            win.run_until_parked();
            let card = win.debug_bounds("hub-dialog").expect("the dialog");
            let button = win.debug_bounds("hub-act").expect("the button");
            let list = win.debug_bounds("hub-files").expect("the files");
            assert!(card.top() >= px(0.) && card.bottom() <= px(height), "{width}: the dialog fits the window");
            assert!(list.bottom() <= button.top() && button.bottom() < card.bottom(), "{width}: the list scrolls");
            let second = win.debug_bounds("hub-file-1").expect("the second file").center();
            win.simulate_click(second, Default::default());
            win.run_until_parked();
            win.simulate_click(button.center(), Default::default());
            win.run_until_parked();
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    let sent = ui.s.outbox.last().unwrap();
                    let body = json!({"repo":"o/r","file":"m-11.basalt"});
                    assert_eq!(sent["args"], json!(["POST", "/m/v1/models/download", body]), "{width}");
                    ui.s.modal = None;
                    ui.s.stop_hub();
                    ui.sync(w, cx)
                })
            });
        }
    }

    #[gpui::test]
    fn escape_closes_the_dialog_and_forgets_the_link(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Models);
        for _ in 0..2 {
            let open = win.debug_bounds("add-link").unwrap().center();
            win.simulate_click(open, Default::default());
            win.run_until_parked();
            win.update(|_, app| {
                let s = &view.read(app).s;
                assert_eq!(s.modal.as_deref(), Some("hub"));
                assert!(s.field("hub-link").is_empty() && s.error.is_empty());
            });
            win.simulate_input("nonsense");
            win.simulate_keystrokes("enter");
            win.run_until_parked();
            assert!(win.debug_bounds("hub-error").is_some());
            win.simulate_keystrokes("escape");
            win.run_until_parked();
            win.update(|_, app| assert!(view.read(app).s.modal.is_none()));
        }
    }
}

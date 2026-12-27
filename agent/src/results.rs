//! Tool results in words: the text the model reads, and the short note on the step.
use serde_json::Value;

fn n(r: &Value, k: &str) -> f64 {
    r[k].as_f64().unwrap_or(0.0)
}

pub fn plural(c: usize, one: &str, many: &str) -> String {
    format!("{c} {}", if c == 1 { one } else { many })
}

/// A tool's result as the model reads it, and the short note on its row.
pub fn describe(name: &str, r: &Value) -> (String, String) {
    let text = |k: &str| r[k].as_str().unwrap_or("").to_string();
    match name {
        "read" => {
            let last = n(r, "from") + n(r, "lines") - 1.0;
            (
                format!("{} lines {}-{} of {}\n{}", text("path"), n(r, "from"), last, n(r, "total"), text("text")),
                plural(n(r, "lines") as usize, "line", "lines"),
            )
        }
        "search" => {
            let hits = r["hits"].as_array().cloned().unwrap_or_default();
            let t = if hits.is_empty() {
                "No matches.".to_string()
            } else {
                hits.iter()
                    .map(|h| {
                        format!(
                            "{}:{}: {}",
                            h["path"].as_str().unwrap_or(""),
                            h["line"],
                            h["text"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            (t, plural(hits.len(), "match", "matches"))
        }
        "list" => {
            let e = r["entries"].as_array().cloned().unwrap_or_default();
            let t = e
                .iter()
                .map(|x| format!("{}{}", x["path"].as_str().unwrap_or(""), if x["dir"] == true { "/" } else { "" }))
                .collect::<Vec<_>>()
                .join("\n");
            (if t.is_empty() { "Empty.".into() } else { t }, plural(e.len(), "entry", "entries"))
        }
        "view_image" => {
            let (w, h) = (n(r, "width"), n(r, "height"));
            let from = match r["from"].as_array() {
                Some(f) => format!(", scaled down from {}\u{d7}{}", f[0], f[1]),
                None => String::new(),
            };
            (format!("Image attached below: {} ({w}\u{d7}{h}{from})", text("path")), format!("{w}\u{d7}{h}"))
        }
        "write" | "edit" => (
            format!(
                "{} {} (+{} -{}).",
                if name == "write" { "Wrote" } else { "Edited" },
                text("path"),
                n(r, "added"),
                n(r, "removed")
            ),
            format!("+{} \u{2212}{}", n(r, "added"), n(r, "removed")),
        ),
        "run" => {
            let exit = match r["exit"].as_i64() {
                Some(c) => format!("exit {c}"),
                None if r["stopped"] == true => "stopped by the user".into(),
                None if r["timed_out"] == true => "stopped at the time limit".into(),
                None => "ended by a signal".into(),
            };
            (
                format!("{exit} after {:.1} s\n{}", n(r, "seconds"), text("output")),
                crate::work::run::summary(
                    &text("output"),
                    r["exit"].as_i64(),
                    r["timed_out"] == true,
                    r["stopped"] == true,
                ),
            )
        }
        _ => (r.to_string(), String::new()),
    }
}

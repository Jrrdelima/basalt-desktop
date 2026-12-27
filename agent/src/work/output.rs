//! What a command prints, kept to a size: its start and its end in memory, and the whole of it in a file when the model
//! or the user may want to read on. Kept as a terminal would show it: no colour codes, and a progress bar that draws
//! over its line leaves only the last state of it.

/// How much of the start and of the end stays in memory. The largest output a result may hold (256 KB, a quarter of it
/// the start) fits in them.
const HEAD: usize = 64 << 10;
const TAIL: usize = 256 << 10;
/// A line longer than this is kept in pieces.
const LINE_MAX: usize = 64 << 10;

/// Where the whole output goes: each piece is added at the end.
pub trait File: Send {
    fn append(&mut self, piece: &str);
}

/// Makes the file when it is needed.
pub type Open = Box<dyn FnOnce() -> Option<Box<dyn File>> + Send>;

/// Where the reading of a terminal sequence stands.
#[derive(Clone, Copy, PartialEq)]
enum Esc {
    No,
    /// After ESC.
    Start,
    /// In a control sequence (colours, cursor moves), up to its final letter.
    Control,
    /// In a title or a link, up to BEL or ESC \.
    Title,
}

pub struct Output {
    head: String,
    tail: String,
    /// All the text that came, in bytes, without the line being printed.
    total: usize,
    /// The line being printed, not yet ended.
    line: Vec<u8>,
    esc: Esc,
    /// A carriage return came: the next character starts the line over, unless it ends it.
    back: bool,
    /// Output longer than this goes to a file as a whole.
    keep: usize,
    open: Option<Open>,
    file: Option<Box<dyn File>>,
    /// The command ended. A process that left its tree may still hold the pipe: what it prints is not the command's.
    over: bool,
    /// The first address on this computer that was printed: where a dev server answers.
    pub url: Option<String>,
}

fn floor(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// The head and tail of `s` when it is longer than `max` bytes, with a line saying how much was left out and under which
/// name the model finds all of it.
pub fn clip(s: &str, max: usize, name: Option<&str>) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let head = floor(s, max / 4);
    let tail = ceil(s, s.len() - (max - head));
    join(&s[..head], tail - head, &s[tail..], name)
}

fn join(head: &str, left_out: usize, tail: &str, name: Option<&str>) -> String {
    let all = name.map(|n| format!("; read {n} for all of it")).unwrap_or_default();
    format!("{head}\n[... {left_out} bytes left out{all} ...]\n{tail}")
}

impl Output {
    /// Output longer than `keep` bytes goes as a whole to the file that `open` makes.
    pub fn new(keep: usize, open: Open) -> Self {
        Output {
            head: String::new(),
            tail: String::new(),
            total: 0,
            line: Vec::new(),
            esc: Esc::No,
            back: false,
            keep: keep.min(HEAD),
            open: Some(open),
            file: None,
            over: false,
            url: None,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        if self.over {
            return;
        }
        let mut done = String::new();
        for &b in bytes {
            if self.escaped(b) {
                continue;
            }
            match b {
                b'\n' => {
                    self.back = false;
                    self.end_line(&mut done);
                    done.push('\n');
                }
                b'\r' => self.back = true,
                0x08 => {
                    self.line.pop();
                }
                // what a terminal shows nothing for
                0..=7 | 11..=31 | 127 => {}
                _ => {
                    if std::mem::take(&mut self.back) {
                        self.line.clear();
                    }
                    self.line.push(b);
                    // a long line ends its piece before a character starts, never inside one
                    if self.line.len() >= LINE_MAX && (b < 0x80 || self.line.len() >= LINE_MAX + 4) {
                        self.end_line(&mut done);
                    }
                }
            }
        }
        self.commit(&done);
    }

    /// Whether `b` belongs to a terminal sequence.
    fn escaped(&mut self, b: u8) -> bool {
        self.esc = match (self.esc, b) {
            (Esc::No, 0x1b) => Esc::Start,
            (Esc::No, _) => return false,
            (Esc::Start, b'[') => Esc::Control,
            (Esc::Start, b']' | b'P' | b'_' | b'^') => Esc::Title,
            // the letters that pick a character set have one more to come
            (Esc::Start, b'(' | b')' | b'*' | b'+' | b'#' | b' ') => Esc::Start,
            (Esc::Start, _) => Esc::No,
            (Esc::Control, 0x40..=0x7e) => Esc::No,
            (Esc::Control, _) => Esc::Control,
            (Esc::Title, 0x07) => Esc::No,
            (Esc::Title, 0x1b) => Esc::Start,
            // a title never spans lines: a lone start of one must not swallow the rest
            (Esc::Title, b'\n') => {
                self.esc = Esc::No;
                return false;
            }
            (Esc::Title, _) => Esc::Title,
        };
        true
    }

    fn end_line(&mut self, done: &mut String) {
        let line = text(&self.line);
        if self.url.is_none() {
            self.url = local_address(&line);
        }
        done.push_str(&line);
        self.line.clear();
    }

    fn commit(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.total += s.len();
        let mut rest = s;
        if self.tail.is_empty() && self.head.len() < HEAD {
            let cut = floor(s, (HEAD - self.head.len()).min(s.len()));
            self.head.push_str(&s[..cut]);
            rest = &s[cut..];
        }
        self.tail.push_str(rest);
        if let Some(f) = &mut self.file {
            f.append(s);
        } else if self.total > self.keep {
            self.save();
        }
        // cut in large steps, not at every piece
        if self.tail.len() > 2 * TAIL {
            let from = ceil(&self.tail, self.tail.len() - TAIL);
            self.tail.drain(..from);
        }
    }

    /// Put the output in its file from here on, whatever its size: it goes on in the background, where the user can open
    /// all of it. Nothing was dropped yet: a longer output has its file already.
    pub fn save(&mut self) {
        let Some(mut file) = self.open.take().and_then(|open| open()) else { return };
        file.append(&self.head);
        file.append(&self.tail);
        self.file = Some(file);
    }

    /// The command ended: the line it left unfinished counts.
    pub fn finish(&mut self) {
        let mut done = String::new();
        self.end_line(&mut done);
        self.commit(&done);
        self.file = None;
        self.over = true;
    }

    fn dropped(&self) -> usize {
        self.total - self.head.len() - self.tail.len()
    }

    pub fn bytes(&self) -> usize {
        self.total + self.line.len()
    }

    /// The output as a result holds it: all of it, or its start and end in at most `max` bytes (and the line between, which names the
    /// file).
    pub fn text(&self, max: usize, name: Option<&str>) -> String {
        let last = text(&self.line);
        let dropped = self.dropped();
        if dropped == 0 {
            return clip(&[self.head.as_str(), self.tail.as_str(), last.as_str()].concat(), max, name);
        }
        let head = floor(&self.head, (max / 4).min(self.head.len()));
        let tail = [self.tail.as_str(), last.as_str()].concat();
        let from = ceil(&tail, tail.len().saturating_sub(max - head));
        join(&self.head[..head], self.head.len() - head + dropped + from, &tail[from..], name)
    }

    /// The last lines: at most `lines`, in at most `max` bytes. Empty lines at the end do not count.
    pub fn last(&self, lines: usize, max: usize) -> String {
        fn end_of(s: &str, max: usize) -> &str {
            &s[ceil(s, s.len().saturating_sub(max))..]
        }
        // more than `max`, since empty lines at the end go
        let room = max + 4096;
        let mut end = [end_of(&self.tail, room), &text(&self.line)].concat();
        if end.len() < room && self.dropped() == 0 {
            end.insert_str(0, end_of(&self.head, room - end.len()));
        }
        let end = end.trim_end();
        let end = end_of(end, max);
        let start = end.rmatch_indices('\n').nth(lines.saturating_sub(1)).map_or(0, |(i, _)| i + 1);
        end[start..].to_string()
    }
}

#[cfg(not(windows))]
fn text(line: &[u8]) -> String {
    String::from_utf8_lossy(line).into_owned()
}

/// Programs of today print UTF-8. cmd and older ones print in the code page of the console, as a German or Russian
/// Windows sets it: a line that is not UTF-8 is read as that.
#[cfg(windows)]
fn text(line: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{GetOEMCP, MultiByteToWideChar};
    if let Ok(s) = std::str::from_utf8(line) {
        return s.to_string();
    }
    // SAFETY: both buffers are given with their lengths; a line is at most LINE_MAX long.
    unsafe {
        let mut wide = vec![0u16; line.len()];
        let n =
            MultiByteToWideChar(GetOEMCP(), 0, line.as_ptr(), line.len() as i32, wide.as_mut_ptr(), wide.len() as i32);
        if n > 0 {
            return String::from_utf16_lossy(&wide[..n as usize]);
        }
    }
    String::from_utf8_lossy(line).into_owned()
}

/// The first address in `line` that leads to this computer, as a browser opens it: a server that listens on every
/// interface says 0.0.0.0 or [::], which no browser opens on Windows.
pub fn local_address(line: &str) -> Option<String> {
    for (at, _) in line.match_indices("://") {
        let Some(scheme) = ["https", "http"].into_iter().find(|s| line[..at].ends_with(s)) else { continue };
        let rest = &line[at + 3..];
        let end = rest.find(|c: char| c.is_whitespace() || "\"'<>`|()".contains(c)).unwrap_or(rest.len());
        let rest = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\u{2026}']);
        let (host, port_on) = match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            Some((h, after)) => (h, after),
            None => rest.split_at(rest.find([':', '/', '?', '#']).unwrap_or(rest.len())),
        };
        let shown = match host {
            "0.0.0.0" | "::" | "*" => "localhost",
            "localhost" => host,
            "::1" => "[::1]",
            _ if host.starts_with("127.") || host.ends_with(".localhost") => host,
            _ => continue,
        };
        return Some(format!("{scheme}://{shown}{port_on}"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A file in memory: what went to it, once it was made.
    #[derive(Clone, Default)]
    struct Kept(Arc<Mutex<Option<String>>>);
    impl File for Kept {
        fn append(&mut self, piece: &str) {
            self.0.lock().unwrap().get_or_insert_default().push_str(piece);
        }
    }
    impl Kept {
        fn text(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
    }

    fn out(keep: usize) -> (Output, Kept) {
        let kept = Kept::default();
        let file = kept.clone();
        (Output::new(keep, Box::new(move || Some(Box::new(file)))), kept)
    }

    fn all(o: &Output) -> String {
        o.text(256 << 10, None)
    }

    #[test]
    fn long_output_keeps_head_and_tail() {
        let s = "a".repeat(100) + &"b".repeat(100);
        let c = clip(&s, 40, None);
        assert!(c.starts_with("aaaaaaaaaa\n[... 160 bytes left out ...]\n"));
        assert!(c.ends_with(&"b".repeat(30)));
        assert!(clip(&s, 40, Some("output:run-3"))
            .contains("[... 160 bytes left out; read output:run-3 for all of it ...]"));
        assert_eq!(clip("short", 40, Some("x")), "short");
    }

    #[test]
    fn colours_titles_and_overdrawn_lines_leave_the_text() {
        let (mut o, _) = out(1000);
        o.push(b"\x1b[1;32mok\x1b[0m one\r\n\x1b]0;a title\x07two\n");
        o.push(b" 10%\r 50%\r100%\n\x1b(Bthree\x08e\x1b]8;;http://x\x1b\\ link\x1b]8;;\x1b\\\n");
        // a piece may end anywhere, inside a sequence and between the two ends of a line too
        for b in b"\x1b[38;5;196mred\x1b[0m\r\nlast: go on? " {
            o.push(&[*b]);
        }
        assert_eq!(all(&o), "ok one\ntwo\n100%\nthree link\nred\nlast: go on? ");
        // a title that never ends takes no other line with it
        o.push(b"\n\x1b]0;oops\nnext\n");
        assert!(all(&o).ends_with("go on? \n\nnext\n"), "{:?}", all(&o));
    }

    #[test]
    fn characters_split_between_pieces_come_out_whole() {
        let (mut o, _) = out(1000);
        for b in "Grüße 你好 🎉\n".as_bytes() {
            o.push(&[*b]);
        }
        assert_eq!(all(&o), "Grüße 你好 🎉\n");
        let long = "ä".repeat(LINE_MAX);
        let (mut o, _) = out(1000);
        o.push(long.as_bytes());
        o.finish();
        assert_eq!(o.bytes(), long.len());
        assert!(!all(&o).contains('\u{fffd}'));
    }

    #[test]
    fn short_output_makes_no_file_and_long_output_is_in_it_whole() {
        let (mut o, file) = out(100);
        o.push(b"short\n");
        assert_eq!(file.text(), None);
        let lines: String = (0..200).map(|i| format!("line {i}\n")).collect();
        for piece in lines.as_bytes().chunks(37) {
            o.push(piece);
        }
        o.push(b"no end");
        o.finish();
        o.push(b"from a process that stayed behind\n");
        assert_eq!(file.text(), Some(format!("short\n{lines}no end")));
        // what goes to the background is saved however short it is, from its first line on
        let (mut o, file) = out(100);
        o.push(b"a\nb");
        o.save();
        o.save();
        o.push(b"c\n");
        assert_eq!(file.text(), Some("a\nbc\n".into()));
        // a file that cannot be made changes nothing else
        let mut o = Output::new(10, Box::new(|| None));
        o.push(lines.as_bytes());
        assert_eq!(all(&o), lines);
    }

    #[test]
    fn a_flood_keeps_its_start_and_end_and_all_of_it_goes_to_the_file() {
        let (mut o, file) = out(1000);
        let piece: String = (0..1000).map(|i| format!("{i:07}\n")).collect();
        for _ in 0..400 {
            o.push(piece.as_bytes());
            assert!(o.head.len() + o.tail.len() <= 2 * TAIL + HEAD + piece.len(), "memory is bounded");
        }
        o.push(b"the end\n");
        o.finish();
        let total = 400 * piece.len() + 8;
        assert_eq!(o.bytes(), total);
        let t = o.text(1000, Some("output:run-1"));
        assert!(t.starts_with("0000000\n") && t.ends_with("the end\n") && t.len() < 1200, "{t}");
        assert!(
            t.contains(&format!("[... {} bytes left out; read output:run-1 for all of it ...]", total - 1000)),
            "{t}"
        );
        assert_eq!(file.text().unwrap().len(), total);
    }

    #[test]
    fn the_last_lines_are_whole_and_few() {
        let (mut o, _) = out(1000);
        assert_eq!(o.last(3, 100), "");
        o.push(b"one\ntwo\nthree\nfour\n\n");
        assert_eq!(o.last(2, 100), "three\nfour");
        assert_eq!(o.last(9, 100), "one\ntwo\nthree\nfour");
        assert_eq!(o.last(9, 7), "ee\nfour");
        o.push(b"now");
        assert_eq!(o.last(1, 100), "now");
        // the end reaches from the head into the tail
        let lines: String = (0..HEAD / 8 + 1).map(|i| format!("{i:07}\n")).collect();
        let (mut o, _) = out(1000);
        o.push(lines.as_bytes());
        assert_eq!(o.last(3, 100).lines().count(), 3);
    }

    #[test]
    fn the_address_of_a_dev_server_is_found_and_opens_everywhere() {
        let of = |s: &str| local_address(s);
        assert_eq!(of("  ➜  Local:   http://localhost:5173/"), Some("http://localhost:5173/".into()));
        assert_eq!(
            of("Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ..."),
            Some("http://localhost:8000/".into())
        );
        assert_eq!(of("Listening on http://[::]:3000."), Some("http://localhost:3000".into()));
        assert_eq!(of("* Running on https://127.0.0.1:5000 (Press CTRL+C)"), Some("https://127.0.0.1:5000".into()));
        assert_eq!(of("see https://nodejs.org or http://app.localhost:80"), Some("http://app.localhost:80".into()));
        for s in
            ["", "https://example.com/localhost", "file://localhost/x", "ws://localhost:1", "http://localhostile.com"]
        {
            assert_eq!(of(s), None, "{s}");
        }
        let (mut o, _) = out(1000);
        o.push(b"ready\n\x1b[36mhttp://localhost:\x1b[1m5173\x1b[22m/\x1b[39m\n");
        assert_eq!(o.url.as_deref(), Some("http://localhost:5173/"));
    }
}

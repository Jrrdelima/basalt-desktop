//! Code, output and diffs as they are drawn: in the colours of their language, cut into pieces of whole lines so that
//! only the pieces on screen are laid out, and selectable.
use super::{
    select::{Place, Words},
    shell::*,
    *,
};
use basalt_desktop::highlight::{Lexer, Spans, Token, guess, highlight};
use std::ops::Range;

const fn color(token: Token) -> u32 {
    match token {
        Token::Keyword => 0xe0976b,
        Token::Str => 0xa3bf8f,
        Token::Number => 0xd9b36a,
        Token::Type => 0x8fb3c9,
        Token::Function => 0xe6d9b8,
        Token::Comment => 0x74777e,
    }
}

/// A field lays out all of its text at once. In a longer one the colours would take more memory than they are worth.
const COLORED: usize = 512 * 1024;

/// `text` in the colours of a language, for a field.
pub(super) fn runs(text: &str, language: &Lexer, plain: TextRun) -> Vec<TextRun> {
    tally("highlights", 1);
    let mut runs = vec![];
    let mut at = 0;
    let part = |len: usize| TextRun { len, ..plain.clone() };
    let spans = if text.len() > COLORED { vec![] } else { highlight(text, &mut language.clone()) };
    for (range, token) in spans {
        if range.start > at {
            runs.push(part(range.start - at));
        }
        runs.push(TextRun { color: rgb(color(token)).into(), ..part(range.len()) });
        at = range.end;
    }
    if at < text.len() || runs.is_empty() {
        runs.push(part(text.len() - at));
    }
    runs
}

const PIECE: usize = 40;

/// Whole lines of a text, with the colours in them.
struct Piece {
    start: usize,
    text: SharedString,
    key: u64,
    spans: Spans,
}

impl Piece {
    fn words(&self, place: Option<&Place>) -> Words {
        let colors = self.spans.iter().map(|(range, token)| (range.clone(), rgb(color(*token)).into())).collect();
        Words::new(place, self.start, self.text.clone()).highlights(colors)
    }
}

/// A text that may grow at its end.
pub(super) struct Code {
    text: String,
    first: Option<Lexer>,
    lexer: Option<Lexer>,
    /// How far whole lines are read.
    read: usize,
    /// The colours from the start of the last piece on, and how many of them are of whole lines.
    spans: Spans,
    settled: usize,
    pieces: Vec<Rc<Piece>>,
}

impl Code {
    /// `lang` is the label of a block. Where it is empty the text tells the language.
    pub(super) fn new(lang: &str, text: &str) -> Self {
        Self::with(Lexer::new(if lang.is_empty() { guess(text).unwrap_or_default() } else { lang }), text)
    }
    pub(super) fn with(lexer: Option<Lexer>, text: &str) -> Self {
        let mut code = Self {
            text: String::new(),
            first: lexer.clone(),
            lexer,
            read: 0,
            spans: vec![],
            settled: 0,
            pieces: vec![],
        };
        code.grow(text);
        code
    }
    /// Whether it has a language to colour.
    pub(super) fn known(&self) -> bool {
        self.lexer.is_some()
    }
    /// Takes `text` in place of what it holds. A start they have in common is not read again.
    pub(super) fn grow(&mut self, text: &str) {
        if !text.starts_with(&self.text) {
            *self = Self::with(self.first.take(), text);
            return;
        }
        self.text.push_str(&text[self.text.len()..]);
        self.spans.truncate(self.settled);
        if let Some(lexer) = &mut self.lexer {
            tally("code reads", 1);
            while let Some(end) = self.text[self.read..].find('\n') {
                lexer.line(&self.text[self.read..self.read + end], self.read, &mut self.spans);
                self.read += end + 1;
            }
            self.settled = self.spans.len();
            // the line that is still being written is read apart
            lexer.clone().line(&self.text[self.read..], self.read, &mut self.spans);
        }
        let mut start = self.pieces.pop().map_or(0, |last| last.start);
        loop {
            let rest = &self.text[start..];
            let end = rest.match_indices('\n').nth(PIECE - 1).map(|(end, _)| end);
            let count = end.map_or(self.spans.len(), |end| self.spans.partition_point(|(s, _)| s.start < start + end));
            let spans = self.spans[..count].iter().map(|(s, token)| (s.start - start..s.end - start, *token)).collect();
            let text: SharedString = rest[..end.unwrap_or(rest.len())].to_owned().into();
            self.pieces.push(Rc::new(Piece { start, key: markdown::hash(&text), text, spans }));
            let Some(end) = end else { return };
            self.spans.drain(..count);
            self.settled -= count.min(self.settled);
            start += end + 1;
        }
    }
    /// The code in a column `width` wide, for a box that scrolls. `heights` belongs to this text alone.
    pub(super) fn rows(&self, place: Option<&Place>, heights: &rows::Heights, width: f32) -> rows::Rows {
        let (pieces, place) = (self.pieces.clone(), place.cloned());
        let keys = pieces.iter().map(|piece| piece.key).collect::<Vec<_>>();
        rows::measured(heights, width, keys.into_iter(), move |i, _, _| {
            tally("labels", 1);
            div().child(pieces[i].words(place.as_ref())).into_any_element()
        })
    }
    /// All of the code, laid out whole.
    pub(super) fn whole(&self, place: Option<&Place>) -> Div {
        tally("labels", 1);
        col().children(self.pieces.iter().map(|piece| piece.words(place)))
    }
}

/// The ground of a diff or a command.
fn block() -> Div {
    col()
        .w_full()
        .bg(rgb(0x121315))
        .rounded_md()
        .font_family("Geist Mono")
        .text_size(px(13.))
        .line_height(px(19.5))
        .text_color(rgb(FG))
}
/// A command as a block of its own.
pub(super) fn command(text: &str) -> Div {
    block().p(px(10.)).child(Code::new("bash", text).whole(None))
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Added,
    Removed,
    Same,
    /// The line that says where the next ones stand.
    Hunk,
}

struct Line {
    start: usize,
    text: SharedString,
    side: Side,
    spans: Spans,
}

/// The lines of a diff that are shown: the changes and where they stand, without the names of the files. They have the
/// colours of the language the file is in; without one, a whole line has the colour of its side.
pub(super) struct Diff {
    lines: Vec<Line>,
    pub(super) longest: Option<usize>,
    colored: bool,
}

impl Diff {
    /// `path` names the file it is of. Where it is empty the diff itself tells it.
    pub(super) fn new(source: &str, path: &str) -> Self {
        let named = |line: &str| {
            let path = line.strip_prefix("+++ ").or(line.strip_prefix("--- "))?;
            Lexer::of_file(path.split('\t').next()?)
        };
        let lexer = Lexer::of_file(path).or_else(|| source.lines().find_map(named));
        let colored = lexer.is_some();
        // both files are followed: a comment that opens in one may not be open in the other
        let (mut before, mut after) = (lexer.clone(), lexer.clone());
        let mut lines: Vec<Line> = vec![];
        // text that is no diff has no head either
        let mut head = source.lines().any(|line| line.starts_with("@@"));
        for line in source.split_terminator('\n') {
            if line.starts_with("diff --git") {
                head = true;
            }
            if line.starts_with("@@") {
                head = false;
                (before, after) = (lexer.clone(), lexer.clone());
            }
            if head || line.starts_with('\\') {
                continue;
            }
            let side = match line.as_bytes().first() {
                Some(b'+') => Side::Added,
                Some(b'-') => Side::Removed,
                Some(b'@') if line.starts_with("@@") => Side::Hunk,
                _ => Side::Same,
            };
            let mut spans = vec![];
            if let (Some(before), Some(after), true) = (&mut before, &mut after, side != Side::Hunk) {
                let code = line.get(1..).unwrap_or_default();
                if side != Side::Added {
                    before.line(code, 1, &mut spans);
                }
                if side != Side::Removed {
                    spans.clear();
                    after.line(code, 1, &mut spans);
                }
            }
            let start = lines.last().map_or(0, |last| last.start + last.text.len() + 1);
            lines.push(Line { start, text: line.to_owned().into(), side, spans });
        }
        Self { longest: rows::longest(lines.iter().map(|line| &*line.text)), lines, colored }
    }
    pub(super) fn len(&self) -> usize {
        self.lines.len()
    }
    pub(super) fn hunks(&self) -> usize {
        self.lines.iter().filter(|line| line.side == Side::Hunk).count()
    }
    pub(super) fn hunk(&self, i: usize) -> bool {
        self.lines[i].side == Side::Hunk
    }
    /// The lines `range`, all of one side, as one text.
    fn part(&self, range: Range<usize>, place: Option<&Place>) -> Div {
        let lines = &self.lines[range];
        let base = lines[0].start;
        let (ink, tint) = match lines[0].side {
            Side::Added => (GREEN, 0x7fbf8e1a),
            Side::Removed => (RED, 0xe0786c1a),
            Side::Hunk => (0x74777e, 0),
            Side::Same => (SOFT, 0),
        };
        let marked = matches!(lines[0].side, Side::Added | Side::Removed);
        let mut text = String::new();
        let mut colors: Vec<(Range<usize>, HighlightStyle)> = vec![];
        for line in lines {
            if line.start > base {
                text.push('\n');
            }
            let at = text.len();
            text.push_str(&line.text);
            if self.colored && marked {
                colors.push((at..at + 1, rgb(ink).into()));
            }
            let spans = line.spans.iter();
            colors.extend(spans.map(|(s, token)| (at + s.start..at + s.end, rgb(color(*token)).into())));
        }
        if text.is_empty() {
            text.push(' ');
        }
        let plain = if self.colored && lines[0].side != Side::Hunk { 0xd7d9dc } else { ink };
        tally("labels", 1);
        div().text_color(rgb(plain)).bg(rgba(tint)).child(Words::new(place, base, text).highlights(colors))
    }
    /// One line, for a list of them.
    pub(super) fn line(&self, i: usize) -> Div {
        self.part(i..i + 1, None)
            .font_family("Geist Mono")
            .text_size(px(12.5))
            .line_height(px(21.25))
            .flex_none()
            .px(px(16.))
    }
    /// All of it as a block of its own. It can be selected where it has a place.
    pub(super) fn block(&self, place: Option<&Place>) -> Div {
        if let Some(place) = place {
            let text = || self.lines.iter().map(|line| &*line.text).collect::<Vec<_>>().join("\n");
            place.holds(|| (text().into(), select::Form::Code("diff".into())));
        }
        let parts = self.lines.chunk_by(|a, b| a.side == b.side).scan(0, |at, lines| {
            let start = *at;
            *at += lines.len();
            Some(start..*at)
        });
        block().py(px(10.)).children(parts.map(|range| self.part(range, place).px(px(10.))))
    }
}

#[cfg(test)]
mod tests {
    use super::{Code, Diff, PIECE, Side};

    #[test]
    fn code_that_grows_has_the_pieces_and_colours_of_the_whole() {
        let text: String = (0..PIECE * 3).map(|n| format!("let a{n} = \"é {n}\"; /* {n}\n{n} */\n")).collect();
        let mut grown = Code::new("rust", "");
        let mut at = 0;
        while at < text.len() {
            at = text.ceil_char_boundary(at + 37).min(text.len());
            grown.grow(&text[..at]);
        }
        let whole = Code::new("rust", &text);
        let parts =
            |code: &Code| code.pieces.iter().map(|p| (p.start, p.text.clone(), p.spans.clone())).collect::<Vec<_>>();
        assert_eq!(parts(&grown), parts(&whole));
        assert_eq!(whole.pieces.len(), 7);
        for piece in &whole.pieces {
            assert_eq!(text[piece.start..piece.start + piece.text.len()], *piece.text);
            assert!(piece.spans.iter().all(|(span, _)| piece.text.get(span.clone()).is_some()));
        }
        grown.grow("let b = 1;");
        assert_eq!(parts(&grown), parts(&Code::new("rust", "let b = 1;")));
    }

    #[test]
    fn a_diff_shows_its_changes_and_follows_both_files() {
        let source = "diff --git a/a.rs b/a.rs\nindex 1..2\n--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,4 @@\n-/* old\n--- still */\n\
                      +let new = 1;\n fn main() {}\n\\ No newline at end of file\n";
        let diff = Diff::new(source, "");
        let texts = diff.lines.iter().map(|line| &*line.text).collect::<Vec<_>>();
        assert_eq!(texts, ["@@ -1,4 +1,4 @@", "-/* old", "--- still */", "+let new = 1;", " fn main() {}"]);
        assert!(diff.colored && diff.hunk(0) && diff.lines[2].side == Side::Removed);
        let colors = |i: usize| diff.lines[i].spans.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>();
        assert_eq!((colors(2).len(), colors(2)[0].clone()), (1, 1..12), "a comment of the old file");
        assert_eq!(colors(3), [1..4, 11..12], "is not open in the new one");
        assert_eq!(diff.lines[4].start, source.find(" fn main").unwrap() - source.find("@@").unwrap());
        assert!(!Diff::new("+a\n-b", "").colored);
    }
}

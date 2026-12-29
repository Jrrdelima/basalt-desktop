//! Colours for code. A line is read at a time and what it leaves open is kept, so code that grows is read once and a
//! diff follows both of its sides. It tells comments, strings, numbers and names apart; it does not parse.
mod langs;
use langs::{Kind, LANGS, Lang};
use std::{collections::HashMap, ops::Range, sync::OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    Str,
    Number,
    Type,
    Function,
    Comment,
}

pub type Spans = Vec<(Range<usize>, Token)>;

/// What the lines before leave open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Open {
    #[default]
    Nothing,
    Comment,
    /// A quote of the language, by its number.
    Quote(usize),
    /// Such a quote in place of a statement: the text that explains what follows.
    Doc(usize),
    /// A raw string of Rust, by its number of hashes.
    Raw(usize),
    /// Text between backticks, in which `${` opens code again.
    Template,
    /// Between `<` and `>`, and what the element holds.
    Tag(Option<&'static str>),
    /// A fenced block of Markdown.
    Fence,
}

type Words = HashMap<&'static str, Token>;
/// The words of each language, read when it is first met.
static WORDS: [OnceLock<Words>; LANGS.len()] = [const { OnceLock::new() }; LANGS.len()];

#[derive(Clone)]
pub struct Lexer {
    lang: &'static Lang,
    /// Every line begins with its number and a tab.
    numbered: bool,
    words: &'static Words,
    open: Open,
    /// How many braces are open, and at which depths code stands inside a template.
    depth: usize,
    inserts: Vec<usize>,
    /// The script or style of a page, read in its own language until its end.
    inside: Option<(Box<Lexer>, &'static str)>,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Lexer {
    /// `name` is the label of a code block or the ending of a file. `None` for a language that stays plain.
    pub fn new(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        let at = LANGS.iter().position(|l| l.names.split(' ').any(|n| n == name))?;
        let lang = &LANGS[at];
        let list = |words: &'static str, token| words.split_ascii_whitespace().map(move |w| (w, token));
        let words = || list(lang.keywords, Token::Keyword).chain(list(lang.types, Token::Type)).collect();
        Some(Self {
            lang,
            numbered: false,
            words: WORDS[at].get_or_init(words),
            open: Open::Nothing,
            depth: 0,
            inserts: vec![],
            inside: None,
        })
    }
    /// The language of a file by its name.
    pub fn of_file(path: &str) -> Option<Self> {
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        Self::new(name.rsplit_once('.').map_or(name, |(_, ending)| ending))
    }

    /// For lines that begin with their number and a tab, as the agent reads a file.
    pub fn numbered(self) -> Self {
        Self { numbered: true, ..self }
    }

    /// Reads one line, without its line break, and adds what it holds. The line starts `at` bytes into the whole.
    pub fn line(&mut self, line: &str, at: usize, out: &mut Spans) {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let number = line.find('\t').filter(|end| self.numbered && line[..*end].bytes().all(|b| b.is_ascii_digit()));
        let (line, at) = match number {
            Some(end) => {
                out.push((at..at + end, Token::Comment));
                (&line[end + 1..], at + end + 1)
            }
            None => (line, at),
        };
        let mut add = |range: Range<usize>, token| {
            let range = at + range.start..at + range.end;
            match out.last_mut() {
                Some((last, t)) if *t == token && last.end == range.start => last.end = range.end,
                _ if !range.is_empty() => out.push((range, token)),
                _ => {}
            }
        };
        // minified code: colours help nobody there
        if line.len() > LONGEST {
            return;
        }
        match self.lang.kind {
            Kind::Markup => self.markup(line, &mut add),
            Kind::Markdown => self.markdown(line, &mut add),
            _ => {
                self.code(line, 0, &mut add);
            }
        }
    }

    /// Where the open comment or string ends, and nothing is open any more. `None`: not in this line.
    fn close(&mut self, line: &str, from: usize) -> Option<usize> {
        if self.open == Open::Template {
            return self.template(line, from);
        }
        let (close, escapes) = match self.open {
            Open::Comment => (self.lang.block?.1.to_owned(), false),
            Open::Quote(i) | Open::Doc(i) => (self.lang.quotes[i].close.to_owned(), self.lang.quotes[i].escapes),
            Open::Raw(hashes) => (format!("\"{}", "#".repeat(hashes)), false),
            _ => return Some(from),
        };
        let end = find(line, from, &close, escapes)?;
        self.open = Open::Nothing;
        Some(end)
    }
    /// Where the text of a template pauses for code or ends.
    fn template(&mut self, line: &str, from: usize) -> Option<usize> {
        let end = find(line, from, "`", true);
        let code = find(line, from, "${", true).filter(|code| end.is_none_or(|end| *code < end));
        if code.is_some() {
            self.inserts.push(self.depth);
        }
        let stop = code.or(end)?;
        self.open = Open::Nothing;
        Some(stop)
    }
    fn open_token(&self) -> Token {
        if matches!(self.open, Open::Comment | Open::Doc(_)) { Token::Comment } else { Token::Str }
    }

    /// Reads code from byte `i` on.
    fn code(&mut self, line: &str, mut i: usize, add: &mut impl FnMut(Range<usize>, Token)) {
        let lang = self.lang;
        if self.open != Open::Nothing {
            let token = self.open_token();
            match self.close(line, i) {
                Some(end) => {
                    add(i..end, token);
                    i = end;
                }
                None => return add(i..line.len(), token),
            }
        }
        let first = line.len() - line.trim_start().len();
        // what came before: a value, after which a slash divides; and in a shell, whether a command is due
        let (mut value, mut command) = (false, true);
        while let Some(c) = line[i..].chars().next() {
            let rest = &line[i..];
            let before = line[..i].chars().next_back();
            let start = i;
            if c.is_whitespace() {
                i += c.len_utf8();
                continue;
            }
            // the names of a selector, not of a property
            let selects = lang.kind == Kind::Css
                && match rest.find(['{', ';', '}']) {
                    Some(end) => rest[end..].starts_with('{'),
                    None => self.depth == 0 || rest.trim_end().ends_with(','),
                };
            if let Some((open, _)) = lang.block.filter(|(open, _)| rest.starts_with(open)) {
                self.open = Open::Comment;
                let end = self.close(line, i + open.len()).unwrap_or(line.len());
                add(i..end, Token::Comment);
                i = end;
                continue;
            }
            // in a shell or a file of keys a mark inside a word is none
            let loose = !matches!(lang.kind, Kind::Shell | Kind::Data) || before.is_none_or(char::is_whitespace);
            if loose && lang.line.iter().any(|mark| rest.starts_with(mark)) {
                return add(i..line.len(), Token::Comment);
            }
            if let Some(end) = self.string(line, i) {
                let long = rest.starts_with(r#"""""#) || rest.starts_with("'''");
                let doc = long && start == first && lang.names.starts_with("python");
                if let (true, Open::Quote(at)) = (doc, self.open) {
                    self.open = Open::Doc(at);
                }
                let after = line[end..].trim_start();
                // a key is a name, not a value
                let key = lang.kind == Kind::Json && after.starts_with(':')
                    || lang.kind == Kind::Data && start == first && after.starts_with(['=', ':']);
                add(
                    i..end,
                    if doc {
                        Token::Comment
                    } else if key {
                        Token::Function
                    } else {
                        Token::Str
                    },
                );
                (i, value, command) = (end, true, false);
                continue;
            }
            if c.is_ascii_digit()
                || c == '.' && before != Some('.') && !value && rest[1..].starts_with(|c: char| c.is_ascii_digit())
            {
                i += number(rest);
                // `ubuntu-24` and a commit are words
                let loose = matches!(lang.kind, Kind::Shell | Kind::Data);
                let word = |c: char| is_word(c) || loose && matches!(c, '-' | '.' | '/' | '@' | ':');
                let whole = !loose || line[start..i].chars().all(|c| !c.is_alphabetic() || c == 'e' || c == 'x');
                if whole && !before.is_some_and(word) && !(loose && line[i..].starts_with(word)) {
                    add(start..i, Token::Number);
                }
                (value, command) = (true, false);
                continue;
            }
            if let Some((len, token)) = self.special(rest, start == first, selects) {
                add(i..i + len, token);
                (i, value, command) = (i + len, true, false);
                continue;
            }
            if is_word(c) || c == '-' && lang.kind == Kind::Css {
                let dashes = matches!(lang.kind, Kind::Css | Kind::Shell | Kind::Data);
                let len = rest.find(|c| !(is_word(c) || dashes && c == '-')).unwrap_or(rest.len());
                let word = &rest[..len];
                i += len;
                let place = Place { before, after: &line[i..], first: start == first, command, selects };
                let token = self.word(word, &place);
                if let Some(token) = token {
                    add(start..i, token);
                }
                value = token != Some(Token::Keyword);
                command = lang.kind == Kind::Shell
                    && (matches!(word, "do" | "then" | "else" | "sudo" | "RUN") || line[i..].starts_with('='));
                continue;
            }
            // a pattern of JavaScript stands where a value may start
            let pattern = c == '/' && !value && before != Some('<') && lang.names.starts_with("javascript");
            if pattern && let Some(end) = find(line, i + 1, "/", true).filter(|end| *end > i + 2) {
                let flags = line[end..].find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(line.len() - end);
                add(i..end + flags, Token::Str);
                (i, value) = (end + flags, true);
                continue;
            }
            if c == '}' && self.inserts.last() == Some(&self.depth) {
                self.inserts.pop();
                self.open = Open::Template;
                i = self.close(line, start).unwrap_or(line.len());
                add(start..i, Token::Str);
                value = true;
                continue;
            }
            match c {
                '{' => self.depth += 1,
                '}' => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
            value = matches!(c, ')' | ']' | '}');
            command = matches!(c, '|' | ';' | '&' | '(') || command && matches!(c, '$' | '>' | '%');
            i += c.len_utf8();
        }
    }

    /// The end of the string that starts at `i`, if one does. It stays open when the line ends first.
    fn string(&mut self, line: &str, i: usize) -> Option<usize> {
        let rest = &line[i..];
        let before = line[..i].chars().next_back();
        if self.lang.names.starts_with("rust") {
            // r"..", br#".."#
            let raw = rest.strip_prefix('b').unwrap_or(rest).strip_prefix('r');
            if let Some(raw) = raw.filter(|_| !before.is_some_and(is_word)) {
                let hashes = raw.len() - raw.trim_start_matches('#').len();
                if raw[hashes..].starts_with('"') {
                    self.open = Open::Raw(hashes);
                    let from = line.len() - raw.len() + hashes + 1;
                    return Some(self.close(line, from).unwrap_or(line.len()));
                }
            }
            // a lifetime is no string
            if let Some(after) = rest.strip_prefix('\'') {
                let mut chars = after.chars();
                if chars.next() != Some('\\') && chars.next() != Some('\'') {
                    return None;
                }
            }
        }
        let at = self.lang.quotes.iter().position(|q| rest.starts_with(q.open))?;
        let quote = &self.lang.quotes[at];
        // an apostrophe in a word
        if before.is_some_and(is_word) && quote.open == "'" && !self.lang.names.starts_with("python") {
            return None;
        }
        let template = quote.open == "`" && self.lang.names.starts_with("javascript");
        self.open = if template { Open::Template } else { Open::Quote(at) };
        let end = self.close(line, i + quote.open.len());
        // one that has no end in its line is a character by itself
        if end.is_none() && !quote.lines {
            self.open = Open::Nothing;
            return None;
        }
        Some(end.unwrap_or(line.len()))
    }

    /// Marks of one language or another in front of a name: `#include`, `@decorator`, `$variable`, `.class`.
    fn special(&self, rest: &str, first: bool, selects: bool) -> Option<(usize, Token)> {
        let name = |from: usize| {
            let len = rest[from..].find(|c| !(is_word(c) || c == '-' && self.lang.kind == Kind::Css));
            from + len.unwrap_or(rest.len() - from)
        };
        let named = |from: usize, token| Some((name(from), token)).filter(|(end, _)| *end > from);
        let c = rest.chars().next()?;
        match (self.lang.kind, c) {
            (Kind::Css, '#' | '.') if selects => named(1, Token::Type),
            (Kind::Css, '#') => named(1, Token::Number),
            (Kind::Css, '@' | '!') => named(1, Token::Keyword),
            (Kind::Data, '[') if first => {
                let end = rest.find(']').map_or(rest.len(), |end| end + 1);
                (end < rest.len() || rest.ends_with(']')).then_some((end, Token::Type))
            }
            (Kind::Data | Kind::Shell | Kind::Code, '$') => match rest[1..].chars().next()? {
                '{' => {
                    let close = if rest.starts_with("${{") { "}}" } else { "}" };
                    Some((rest.find(close).map_or(rest.len(), |end| end + close.len()), Token::Type))
                }
                '(' if self.lang.names.starts_with("makefile") => {
                    Some((rest.find(')').map_or(rest.len(), |end| end + 1), Token::Type))
                }
                '@' | '#' | '?' | '*' | '!' | '<' | '^' if self.lang.kind != Kind::Code => Some((2, Token::Type)),
                _ => named(1, Token::Type),
            },
            (Kind::Code, '@') => named(1, Token::Function),
            (Kind::Code, '#') if first && self.lang.names.starts_with("cpp") => {
                let from = rest.len() - rest[1..].trim_start().len();
                named(from, Token::Keyword)
            }
            (Kind::Code, '<') if self.lang.names.starts_with("cpp") => {
                let end = rest.find('>')? + 1;
                rest[1..end - 1].ends_with(".h").then_some((end, Token::Str))
            }
            (Kind::Code, '#') if self.lang.names.starts_with("rust") => {
                let end = rest.find(']').filter(|_| rest.starts_with("#[") || rest.starts_with("#!["))?;
                Some((end + 1, Token::Comment))
            }
            _ => None,
        }
    }

    fn word(&self, word: &str, at: &Place) -> Option<Token> {
        let lang = self.lang;
        let member = at.before == Some('.') && lang.kind == Kind::Code;
        let known =
            if lang.any_case { self.words.get(word.to_ascii_lowercase().as_str()) } else { self.words.get(word) };
        let after = at.after.trim_start();
        match lang.kind {
            Kind::Css => {
                return if at.after.starts_with('(') {
                    Some(Token::Function)
                } else if at.selects {
                    (at.before != Some(':')).then_some(Token::Function)
                } else {
                    after.starts_with(':').then_some(Token::Type)
                };
            }
            // `key: value`, `- key: value`, `key = value`, `target: needs`
            Kind::Data if at.first || at.before == Some(' ') && known.is_none() => {
                let yaml = lang.names.starts_with("yaml");
                let key = if yaml {
                    at.after == ":" || at.after.starts_with(": ")
                } else {
                    at.first && after.starts_with(['=', ':', '.'])
                };
                if key {
                    return Some(Token::Function);
                }
            }
            _ => {}
        }
        if let Some(token) = known.filter(|_| !member) {
            return Some(*token);
        }
        if lang.kind == Kind::Shell {
            return (at.command && !at.after.starts_with('=')).then_some(Token::Function);
        }
        if lang.kind != Kind::Code {
            return None;
        }
        let called = at.after.starts_with('(')
            || lang.names.starts_with("rust") && at.after.starts_with('!') && !at.after.starts_with("!=");
        let capital = word.starts_with(|c: char| c.is_uppercase());
        if lang.capitals && capital && word.contains(|c: char| c.is_lowercase()) {
            return Some(Token::Type);
        }
        called.then_some(Token::Function)
    }

    fn markup(&mut self, line: &str, add: &mut impl FnMut(Range<usize>, Token)) {
        let mut i = 0;
        while i < line.len() {
            if let Some((mut inside, end)) = self.inside.take() {
                let stop = line[i..].to_ascii_lowercase().find(end).map(|at| i + at);
                let part = &line[i..stop.unwrap_or(line.len())];
                let from = i;
                inside.code(part, 0, &mut |range, token| add(from + range.start..from + range.end, token));
                let Some(stop) = stop else { return self.inside = Some((inside, end)) };
                i = stop;
            }
            match self.open {
                Open::Tag(holds) => {
                    let rest = &line[i..];
                    let Some(c) = rest.chars().next() else { return };
                    if c == '>' {
                        self.open = Open::Nothing;
                        self.inside = holds.and_then(|holds| {
                            let (lang, end) = if holds == "style" { ("css", "</style") } else { ("js", "</script") };
                            Some((Box::new(Self::new(lang)?), end))
                        });
                        i += 1;
                    } else if let Some(quote) = ['"', '\''].into_iter().find(|q| *q == c) {
                        let end = rest[1..].find(quote).map_or(line.len(), |at| i + at + 2);
                        add(i..end, Token::Str);
                        i = end;
                    } else if is_word(c) || matches!(c, ':' | '@' | '#') {
                        let len = rest.find(|c| !(is_word(c) || matches!(c, '-' | ':' | '@' | '.' | '#')));
                        let end = i + len.unwrap_or(rest.len());
                        add(i..end, Token::Type);
                        i = end;
                    } else {
                        i += c.len_utf8();
                    }
                }
                Open::Comment => {
                    let end = self.close(line, i).unwrap_or(line.len());
                    add(i..end, Token::Comment);
                    i = end;
                }
                _ => {
                    let Some(at) = line[i..].find('<') else { return };
                    i += at;
                    let rest = &line[i..];
                    if rest.starts_with("<!--") {
                        self.open = Open::Comment;
                        add(i..i + 4, Token::Comment);
                        i += 4;
                        continue;
                    }
                    if rest.starts_with("<!") || rest.starts_with("<?") {
                        let end = rest.find('>').map_or(line.len(), |at| i + at + 1);
                        add(i..end, Token::Comment);
                        i = end;
                        continue;
                    }
                    let from = 1 + usize::from(rest[1..].starts_with('/'));
                    let len = rest[from..].find(|c| !(is_word(c) || matches!(c, '-' | ':' | '.')));
                    let name = &rest[from..len.map_or(rest.len(), |len| from + len)];
                    if name.is_empty() {
                        i += 1;
                        continue;
                    }
                    add(i + from..i + from + name.len(), Token::Function);
                    let holds = ["script", "style"].into_iter().find(|n| from == 1 && name.eq_ignore_ascii_case(n));
                    self.open = Open::Tag(holds);
                    i += from + name.len();
                }
            }
        }
    }

    fn markdown(&mut self, line: &str, add: &mut impl FnMut(Range<usize>, Token)) {
        let text = line.trim_start();
        let start = line.len() - text.len();
        let fence = text.starts_with("```") || text.starts_with("~~~");
        if self.open == Open::Fence || fence {
            if fence {
                self.open = if self.open == Open::Fence { Open::Nothing } else { Open::Fence };
            }
            return add(0..line.len(), Token::Str);
        }
        if text.starts_with('#') && text.trim_start_matches('#').starts_with(' ') {
            return add(start..line.len(), Token::Function);
        }
        if text.starts_with('>') {
            return add(start..line.len(), Token::Comment);
        }
        let mut i = 0;
        while let Some(at) = line[i..].find('`') {
            let from = i + at;
            let Some(end) = line[from + 1..].find('`').map(|at| from + at + 2) else { return };
            add(from..end, Token::Str);
            i = end;
        }
    }
}

/// Where a word stands.
struct Place<'a> {
    before: Option<char>,
    after: &'a str,
    /// It is the first of its line.
    first: bool,
    /// In a shell, the name of a command is due.
    command: bool,
    /// In CSS, it names what a rule is for.
    selects: bool,
}

const LONGEST: usize = 4096;

/// The end of `close`, searched from byte `from` on.
fn find(line: &str, from: usize, close: &str, escapes: bool) -> Option<usize> {
    let mut i = from;
    while i < line.len() {
        let rest = &line[i..];
        if rest.starts_with(close) {
            return Some(i + close.len());
        }
        let mut chars = rest.chars();
        let c = chars.next()?;
        i += c.len_utf8();
        if escapes && c == '\\' {
            i += chars.next().map_or(0, char::len_utf8);
        }
    }
    None
}

/// How long the number at the start of `text` is: `1_000u32`, `0xff`, `1.5e-3`, but the 0 alone in `0..9`.
fn number(text: &str) -> usize {
    let mut end = 0;
    let mut last = ' ';
    let hex = text.starts_with("0x") || text.starts_with("0X");
    for (i, c) in text.char_indices() {
        let next = text[i + c.len_utf8()..].chars().next();
        let goes_on = c.is_ascii_alphanumeric()
            || matches!(c, '_' | '%')
            || c == '.' && next.is_some_and(|n| n.is_ascii_digit()) && last != '.'
            || matches!(c, '+' | '-') && matches!(last, 'e' | 'E') && !hex && next.is_some_and(|n| n.is_ascii_digit());
        if !goes_on {
            break;
        }
        end = i + c.len_utf8();
        last = c;
    }
    end.max(1)
}

/// The language of a block that names none, when its text makes it clear.
pub fn guess(code: &str) -> Option<&'static str> {
    let code = &code[..code.floor_char_boundary(4096)];
    let text = code.trim_start();
    if text.starts_with("#!") {
        return Some(if text.lines().next()?.contains("python") { "python" } else { "bash" });
    }
    if text.starts_with(['{', '[']) && text.contains("\":") {
        return Some("json");
    }
    if text.starts_with("<?xml") || text.starts_with("<!") || text.starts_with('<') && text.contains("</") {
        return Some("html");
    }
    const MARKS: &[(&str, &[&str])] = &[
        ("rust", &["fn ", "let mut ", "impl ", "pub ", "::", "-> ", "use std"]),
        ("go", &["func ", "package ", ":= ", "import (", "fmt."]),
        ("python", &["def ", "import ", "self.", "elif ", "print(", "):\n"]),
        ("javascript", &["const ", "function ", "=> ", "console.", "await ", "require(", ": string", "export "]),
        ("sql", &["SELECT ", "FROM ", "WHERE ", "INSERT INTO ", "CREATE TABLE "]),
        ("bash", &["$ ", "sudo ", "apt ", "npm ", "cargo ", "git ", "cd ", "echo "]),
        ("cpp", &["#include", "int main", "printf(", "->", "sizeof(", "std::"]),
        ("yaml", &[":\n  ", "\n- ", "\n  - "]),
    ];
    let count = |marks: &[&str]| marks.iter().filter(|m| code.contains(**m)).count();
    // the first of the best
    let (found, lang) = MARKS.iter().rev().map(|(lang, marks)| (count(marks), *lang)).max_by_key(|(n, _)| *n)?;
    (found >= 2).then_some(lang)
}

/// The colours of a whole text.
pub fn highlight(code: &str, lexer: &mut Lexer) -> Spans {
    let mut out = Spans::new();
    let mut at = 0;
    for line in code.split('\n') {
        lexer.line(line, at, &mut out);
        at += line.len() + 1;
    }
    out
}

#[cfg(test)]
mod tests;

//! A paragraph as the Markdown it came from, or a part of it that is Markdown by itself.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Link(usize),
    Bold,
    Italic,
    Strike,
}

/// Ends the marks from `keep` on. They close before the spaces at the end, where they would not count.
fn close(out: &mut String, open: &mut Vec<Mark>, keep: usize, links: &[(Range<usize>, Target)]) {
    let text = out.trim_end_matches(' ').len();
    let spaces = out.split_off(text);
    for mark in open.drain(keep..).rev() {
        match mark {
            Mark::Link(i) => out.push_str(&format!("]({})", links[i].1.address().unwrap_or_default())),
            Mark::Bold => out.push_str("**"),
            Mark::Italic => out.push('*'),
            Mark::Strike => out.push_str("~~"),
        }
    }
    out.push_str(&spaces);
}

impl Target {
    /// The address of a link that was written as one.
    fn address(&self) -> Option<&str> {
        match self {
            Self::Web(address) => Some(address),
            Self::File(_, address) => address.as_deref(),
        }
    }
}

impl Paragraph {
    /// Notes that `text`, just added to the body, is written another way in the source: an escape, an entity, a picture.
    pub(super) fn written(&mut self, from: usize, source: &str) {
        if self.body[from..] != *source {
            self.written.push((from..self.body.len(), source.to_owned()));
        }
    }
    /// The part of the body in `range` as it is written.
    fn as_written(&self, range: Range<usize>) -> String {
        let mut out = String::new();
        let mut at = range.start;
        for (part, source) in &self.written {
            if part.start >= at && part.end <= range.end {
                out.push_str(&self.body[at..part.start]);
                out.push_str(source);
                at = part.end;
            }
        }
        out + &self.body[at..range.end]
    }
    pub(in super::super) fn markdown(&self, range: Range<usize>) -> String {
        let (mut out, mut open) = (String::new(), vec![]);
        let mut start = 0;
        for (i, run) in self.runs.iter().enumerate() {
            let bytes = start.max(range.start)..(start + run.len).min(range.end);
            start += run.len;
            if bytes.is_empty() {
                continue;
            }
            let mut marks = vec![];
            // an address written out is a link by itself, and so is the name of a file
            let link = self.links.iter().position(|(l, to)| {
                l.contains(&bytes.start) && to.address().is_some_and(|address| self.body[l.clone()] != *address)
            });
            marks.extend(link.map(Mark::Link));
            let strong = run.font.weight == FontWeight::SEMIBOLD && self.heading == 0 && !self.head;
            marks.extend(strong.then_some(Mark::Bold));
            marks.extend((run.font.style == FontStyle::Italic).then_some(Mark::Italic));
            marks.extend(run.strikethrough.map(|_| Mark::Strike));
            let keep = open.iter().take_while(|m| marks.contains(m)).count();
            close(&mut out, &mut open, keep, &self.links);
            let text = if self.inline_code.contains(&i) {
                let code = &self.body[bytes];
                if code.contains('`') { format!("`` {code} ``") } else { format!("`{code}`") }
            } else {
                self.as_written(bytes)
            };
            let words = text.trim_start_matches(' ');
            out.push_str(&text[..text.len() - words.len()]);
            if words.is_empty() {
                continue;
            }
            for mark in marks {
                if !open.contains(&mark) {
                    out.push_str(match mark {
                        Mark::Link(_) => "[",
                        Mark::Bold => "**",
                        Mark::Italic => "*",
                        Mark::Strike => "~~",
                    });
                    open.push(mark);
                }
            }
            out.push_str(words);
        }
        close(&mut out, &mut open, 0, &self.links);
        out
    }
    /// `body`, the start of this paragraph, with the marker, the indent and the quote it stands in.
    pub(in super::super) fn placed(&self, body: &str, markdown: bool) -> String {
        let indent = "    ".repeat(self.depth());
        let marker = self.indent.as_deref().map(|m| match m.trim_end() {
            "•" => "- ".to_owned(),
            number => format!("{number} "),
        });
        let rest = if self.level > 0 { format!("{indent}    ") } else { String::new() };
        let first = match (&marker, self.level) {
            (Some(marker), _) => format!("{indent}{marker}"),
            (None, 0) => String::new(),
            (None, _) => rest.clone(),
        };
        let heading =
            if markdown && self.heading > 0 { format!("{} ", "#".repeat(self.heading)) } else { String::new() };
        let mut out = format!("{first}{heading}{}", body.replace('\n', &format!("\n{rest}")));
        if markdown && self.quote {
            out = format!("> {}", out.replace('\n', "\n> "));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Block, blocks};

    /// What is read again from the Markdown of every paragraph is what was read from the source.
    #[test]
    fn a_paragraph_as_markdown_reads_the_same_again() {
        for source in [
            "Plain words, snake_case and 2 * 3 * 4.",
            "**Bold**, *italic*, ~~gone~~, `code` and [a link](https://example.org/a_b).",
            "**bold *both* bold** then *a **b** c*",
            "See https://example.org/x_y. And <https://example.org>.",
            r"Kept \*as\* text, a &amp; b, $\frac{a}{b}$ and \\ too.",
            "``a ` b`` in code",
            "![a picture](https://example.org/p.png) beside",
            "### A heading with `code`",
            "- one\n- two **three**\n    - four\n\n1. first\n2. second",
            "> quoted *words*\n> on two lines",
            "one  \ntwo",
        ] {
            let read = |source: &str| {
                blocks(source)
                    .into_iter()
                    .map(|b| match b {
                        Block::Text(p) => {
                            let runs =
                                p.runs.iter().map(|r| (r.len, r.font.clone(), r.strikethrough)).collect::<Vec<_>>();
                            (p.body.clone(), runs, p.links.clone(), p.level, p.heading, p.quote)
                        }
                        _ => panic!("{source}"),
                    })
                    .collect::<Vec<_>>()
            };
            let again = blocks(source)
                .into_iter()
                .map(|b| {
                    let Block::Text(p) = b else { panic!("{source}") };
                    let (_, _, body) = p.split_marker();
                    let whole = body.markdown(0..body.body.len());
                    body.placed(&whole, true)
                })
                .collect::<Vec<_>>();
            let list = source.starts_with("- ");
            assert_eq!(read(&again.join(if list { "\n" } else { "\n\n" })), read(source), "{again:?}");
        }
    }

    #[test]
    fn a_part_of_a_paragraph_is_markdown_by_itself() {
        let Block::Text(p) = blocks("Go **to the shop** or [read this](https://example.org) `now then`.").remove(0)
        else {
            panic!()
        };
        let part = |text: &str| {
            let at = p.body.find(text).unwrap();
            p.markdown(at..at + text.len())
        };
        assert_eq!(part("the shop or"), "**the shop** or");
        assert_eq!(part("Go to "), "Go **to** ");
        assert_eq!(part("read"), "[read](https://example.org)");
        assert_eq!(part("then."), "`then`.");
        assert_eq!(part("shop"), "**shop**");
    }
}

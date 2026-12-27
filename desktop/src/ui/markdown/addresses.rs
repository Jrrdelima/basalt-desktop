//! Web addresses and files written out in a reply, made links.
use super::*;

/// The http and https addresses in `text`. The punctuation of the sentence around one is not part of it, and neither is
/// a closing parenthesis it did not open.
fn addresses(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    use std::sync::LazyLock;
    static ADDRESS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"(?i)\bhttps?://[^\s<>"`]+"#).expect("valid pattern"));
    ADDRESS.find_iter(text).filter_map(|m| {
        let mut address = m.as_str();
        while let Some(last) = address.chars().next_back() {
            let count = |c| address.matches(c).count();
            let extra = match last {
                ')' => count(')') > count('('),
                ']' => count(']') > count('['),
                _ => ".,;:!?'*_~".contains(last),
            };
            if !extra {
                break;
            }
            address = &address[..address.len() - last.len_utf8()];
        }
        let host = address.split_once("://").map_or("", |(_, rest)| rest);
        host.starts_with(|c: char| c.is_alphanumeric() || c == '[').then(|| m.start()..m.start() + address.len())
    })
}

impl Paragraph {
    /// Make the web addresses and the files written out in the text links, as a markdown link is.
    pub(super) fn link_names(&mut self) {
        let mut found: Vec<(Range<usize>, Target)> =
            addresses(&self.body).map(|a| (a.clone(), Target::Web(self.body[a].to_owned()))).collect();
        found.extend(files(&self.body).into_iter().map(|(range, to)| (range, Target::File(to, None))));
        // inline code may name a file without a folder
        let mut start = 0;
        for (i, run) in self.runs.iter().enumerate() {
            let range = start..start + run.len;
            start = range.end;
            if self.inline_code.contains(&i)
                && let Some(to) = file(&self.body[range.clone()])
            {
                found.push((range, Target::File(to, None)));
            }
        }
        let mut links = std::mem::take(&mut self.links);
        let mut names = vec![];
        for (range, target) in found {
            let free = |(other, _): &(Range<usize>, Target)| other.end <= range.start || range.end <= other.start;
            if links.iter().chain(&names).all(free) {
                names.push((range, target));
            }
        }
        if !names.is_empty() {
            self.cut_runs(&names);
        }
        links.extend(names);
        links.sort_by_key(|(range, _)| range.start);
        self.links = links;
    }
    /// Cuts the runs where a name starts or ends, so that only the name takes the colour of a link.
    fn cut_runs(&mut self, names: &[(Range<usize>, Target)]) {
        let code = std::mem::take(&mut self.inline_code);
        let mut start = 0;
        for (i, run) in std::mem::take(&mut self.runs).into_iter().enumerate() {
            let end = start + run.len;
            let mut cuts = vec![start, end];
            cuts.extend(names.iter().flat_map(|(a, _)| [a.start, a.end]).filter(|at| (start + 1..end).contains(at)));
            cuts.sort_unstable();
            for cut in cuts.windows(2) {
                let mut part = TextRun { len: cut[1] - cut[0], ..run.clone() };
                if names.iter().any(|(a, to)| a.contains(&cut[0]) && matches!(to, Target::Web(_))) {
                    part.color = rgb(ACCENT).into();
                }
                if code.contains(&i) {
                    self.inline_code.push(self.runs.len());
                }
                self.runs.push(part);
            }
            start = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Block, Target, blocks};

    #[test]
    fn written_out_addresses_are_links_without_the_punctuation_around_them() {
        let links = |source: &str| match blocks(source).remove(0) {
            Block::Text(p) => {
                assert_eq!(p.runs.iter().map(|r| r.len).sum::<usize>(), p.body.len(), "{source}");
                assert!(p.links.iter().all(|(at, to)| *to == Target::Web(p.body[at.clone()].to_owned())), "{source}");
                p.links.into_iter().map(|(at, _)| p.body[at].to_owned()).collect::<Vec<_>>()
            }
            _ => panic!("{source}"),
        };
        for (source, found) in [
            ("Open http://127.0.0.1:8770.", "http://127.0.0.1:8770"),
            ("Open `http://127.0.0.1:8770/` now", "http://127.0.0.1:8770/"),
            ("**https://example.org/a_b_c?x=1&y=2**", "https://example.org/a_b_c?x=1&y=2"),
            ("(see https://example.org/a_(b))", "https://example.org/a_(b)"),
            ("<https://example.org>", "https://example.org"),
        ] {
            assert_eq!(links(source), [found], "{source}");
        }
        assert!(links("Use http:// or ftp://example.org").is_empty());
        let Block::Text(item) = blocks("- see https://example.org.").remove(0) else { panic!() };
        let (_, _, item) = item.split_marker();
        assert_eq!(&item.body[item.links[0].0.clone()], "https://example.org", "in a list item, beside its marker");
        let Block::Text(p) = blocks("[https://a.example](https://b.example)").remove(0) else { panic!() };
        assert_eq!(
            p.links,
            [(0..17, Target::Web("https://b.example".to_owned()))],
            "a markdown link keeps its own address"
        );
    }

    #[test]
    fn an_address_beside_inline_code_keeps_the_code_marked() {
        let Block::Text(p) = blocks("At https://example.org run `peer`, or `curl https://example.org/x`").remove(0)
        else {
            panic!()
        };
        let mut at = 0;
        let runs: Vec<_> = p.runs.iter().map(|r| (at, at += r.len).0).zip(&p.runs).collect();
        let code: String = p.inline_code.iter().map(|&i| &p.body[runs[i].0..runs[i].0 + runs[i].1.len]).collect();
        assert_eq!(code, "peercurl https://example.org/x");
        assert_eq!(p.links.len(), 2);
    }

    #[test]
    fn files_are_names_that_may_lead_somewhere() {
        let names = |source: &str| {
            let Block::Text(p) = blocks(source).remove(0) else { panic!() };
            assert_eq!(p.runs.iter().map(|r| r.len).sum::<usize>(), p.body.len());
            let name = |(at, to): (std::ops::Range<usize>, Target)| match to {
                Target::File(to, address) => (p.body[at].to_owned(), to.path, to.line, address),
                Target::Web(_) => panic!(),
            };
            p.links.clone().into_iter().map(name).collect::<Vec<_>>()
        };
        let at = |text: &str, path: &str, line| (text.to_owned(), path.to_owned(), line, None);
        assert_eq!(
            names("In `src/main.rs:42` and lib/a.py."),
            [at("src/main.rs:42", "src/main.rs", Some(42)), at("lib/a.py", "lib/a.py", None)]
        );
        assert_eq!(
            names("Run `cargo test -p a b/c.rs` in `Makefile`, node.js too"),
            [at("b/c.rs", "b/c.rs", None), at("Makefile", "Makefile", None)]
        );
        let [(text, path, line, address)] = &names("[the loop](src/a.rs#L7)")[..] else { panic!() };
        assert_eq!((&text[..], &path[..], *line), ("the loop", "src/a.rs", Some(7)));
        assert_eq!(address.as_deref(), Some("src/a.rs#L7"));
    }
}

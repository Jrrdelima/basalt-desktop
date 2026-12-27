//! The text of a selection, as it reads or as the Markdown it was written in.
use super::*;

/// What a piece of text is, which decides how it is copied.
pub(in super::super) enum Form {
    /// Written as it reads: a question, the output of a command, a diff.
    Plain,
    Prose(markdown::Paragraph),
    /// A cell of a table, and whether its row is the head.
    Cell(markdown::Paragraph, bool),
    /// A code block and its language.
    Code(String),
    Rule,
}

/// A piece of text of a conversation, whole.
pub(in super::super) struct Piece {
    pub(in super::super) key: Key,
    pub(in super::super) text: SharedString,
    pub(in super::super) form: Form,
}

impl Piece {
    fn cell(&self) -> bool {
        matches!(self.form, Form::Cell(..))
    }
    /// The key without its last number: the row of a cell.
    fn row(&self) -> &[u32] {
        &self.key[..self.key.len().saturating_sub(1)]
    }
    /// What stands between the piece before this one and this one.
    fn gap(&self, before: &Self, markdown: bool) -> &'static str {
        match (&before.form, &self.form) {
            (Form::Cell(..), Form::Cell(..)) if before.row() == self.row() => {
                if markdown {
                    " | "
                } else {
                    "\t"
                }
            }
            (Form::Cell(..), Form::Cell(..)) => "\n",
            (Form::Prose(a), Form::Prose(b)) if a.level > 0 && b.indent.is_some() => "\n",
            _ => "\n\n",
        }
    }
    /// The part `range` of the piece. `alone`: nothing else is copied with it.
    fn part(&self, range: Range<usize>, markdown: bool, alone: bool) -> String {
        let text = &self.text[range.clone()];
        let whole = range.start == 0;
        match &self.form {
            Form::Plain => text.to_owned(),
            Form::Rule => if markdown { "---" } else { "" }.to_owned(),
            Form::Code(lang) if markdown && !alone => {
                // longer than any fence in the code
                let runs = self.text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
                let fence = "`".repeat(runs.max(2) + 1);
                format!("{fence}{lang}\n{text}\n{fence}")
            }
            Form::Code(_) => text.to_owned(),
            Form::Prose(p) | Form::Cell(p, _) => {
                let body = if markdown { p.markdown(range) } else { text.to_owned() };
                if whole && !alone { p.placed(&body, markdown) } else { body }
            }
        }
    }
}

/// Joins what lies between two spots.
pub(super) fn join(pieces: Vec<Piece>, first: &Spot, last: &Spot, markdown: bool) -> String {
    let mut parts = pieces
        .into_iter()
        .filter_map(|piece| {
            let end = piece.text.len();
            let from = match piece.key.cmp(&first.key) {
                Ordering::Less => return None,
                Ordering::Equal => piece.text.floor_char_boundary(first.offset.min(end)),
                Ordering::Greater => 0,
            };
            let to = match piece.key.cmp(&last.key) {
                Ordering::Less => end,
                Ordering::Equal => piece.text.floor_char_boundary(last.offset.min(end)),
                Ordering::Greater => return None,
            };
            (from < to || matches!(piece.form, Form::Rule) || piece.cell()).then_some((piece, from..to.max(from)))
        })
        .collect::<Vec<_>>();
    // empty cells and rules count only between text
    let holds = |(_, range): &(Piece, Range<usize>)| !range.is_empty();
    parts.truncate(parts.iter().rposition(holds).map_or(0, |i| i + 1));
    parts.drain(..parts.iter().position(holds).unwrap_or(0));
    let alone = parts.len() == 1;
    let mut out = String::new();
    for (i, (piece, range)) in parts.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| &parts[i].0);
        let table = markdown && !alone && piece.cell();
        let starts = before.is_none_or(|b| !b.cell() || b.row() != piece.row());
        let ends = parts.get(i + 1).is_none_or(|(next, _)| !next.cell() || next.row() != piece.row());
        if let Some(before) = before {
            let part = piece.part(range.clone(), markdown, alone);
            // a rule leaves only the gap it stands in
            if part.is_empty() && !piece.cell() {
                continue;
            }
            out.push_str(piece.gap(before, markdown));
        }
        if table && starts {
            out.push_str("| ");
        }
        out.push_str(&piece.part(range.clone(), markdown, alone));
        if table && ends {
            out.push_str(" |");
            if let Form::Cell(_, true) = piece.form {
                let cells = parts[..=i].iter().rev().take_while(|(p, _)| p.cell() && p.row() == piece.row()).count();
                out.push_str("\n|");
                out.push_str(&"---|".repeat(cells));
            }
        }
    }
    out
}

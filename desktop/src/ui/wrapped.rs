//! The rows a line of shaped text wraps to, as fields and selected text both need them.
use gpui::{LineLayout, Pixels, WrappedLineLayout};
use std::ops::Range;

/// The offset where a caret at `x` belongs: GPUI's nearest, which takes all of the last letter for the end.
pub(super) fn nearest(line: &LineLayout, x: Pixels) -> usize {
    let index = line.closest_index_for_x(x);
    let last = line.runs.iter().rev().find_map(|run| run.glyphs.iter().next_back());
    match last {
        Some(last) if index == line.len && x < (last.position.x + line.width) / 2. => last.index,
        _ => index,
    }
}

/// The bytes of each row, and how far into the unwrapped line it starts.
pub(super) fn rows(line: &WrappedLineLayout) -> impl Iterator<Item = (Range<usize>, Pixels)> + '_ {
    let starts = line.wrap_boundaries().iter().map(|b| {
        let glyph = &line.runs()[b.run_ix].glyphs[b.glyph_ix];
        (glyph.index, glyph.position.x)
    });
    let ends = starts.clone().map(|(index, _)| index).chain([line.len()]);
    std::iter::once((0, Pixels::ZERO)).chain(starts).zip(ends).map(|((start, x), end)| (start..end, x))
}

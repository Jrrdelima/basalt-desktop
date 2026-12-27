//! How much of a tool's result goes into the conversation: a share of the model's context, so that a large file, a long
//! log or many calls at once never fill a small one. What is left out is said, with the way to get at it.

/// Code and logs take a token for about every three bytes; a reckoning with more would let a result grow past its share.
const BYTES_PER_TOKEN: f64 = 3.0;
/// One result takes at most this share of the context.
const RESULT_SHARE: f64 = 0.25;
/// The results of one round together. A round is kept word for word when the turns before it are summarized, so it has to
/// fit beside the prompt, the question and the summary.
const ROUND_SHARE: f64 = 0.4;
/// The least a result gets, however many calls a round makes.
const RESULT_MIN: usize = 1 << 10;
/// The most a file, a search or a list puts in at once, however large the context is: 2,000 lines of code fit.
pub const PAGE_MAX: usize = 128 << 10;

/// The bytes each result of a round of `calls` may take in a context of `max_context` tokens; no limit when the context
/// is not known (0).
pub fn per_result(max_context: u64, calls: usize) -> usize {
    if max_context == 0 {
        return usize::MAX;
    }
    let one = (max_context as f64 * RESULT_SHARE * BYTES_PER_TOKEN) as usize;
    one.min(round(max_context) / calls.max(1)).max(RESULT_MIN)
}

/// The bytes the results of a round, or the files of a question, may take together; no limit when the context is not
/// known (0).
pub fn round(max_context: u64) -> usize {
    if max_context == 0 {
        return usize::MAX;
    }
    (max_context as f64 * ROUND_SHARE * BYTES_PER_TOKEN) as usize
}

/// As many whole lines as fit into `max` bytes, and how many were left out.
pub fn lines(lines: impl Iterator<Item = String>, max: usize) -> (String, usize) {
    let (mut out, mut left) = (String::new(), 0);
    for l in lines {
        if left > 0 || out.len() + l.len() + 1 > max {
            left += 1;
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&l);
    }
    (out, left)
}

/// The length every one of `sizes` is cut to so that together they take at most `room`: the long ones give, the short
/// ones stay whole.
pub fn level(sizes: &[usize], room: usize) -> usize {
    let mut sorted = sizes.to_vec();
    sorted.sort_unstable();
    let mut left = room;
    for (i, size) in sorted.iter().enumerate() {
        let share = left / (sorted.len() - i);
        if *size > share {
            return share;
        }
        left -= size;
    }
    usize::MAX
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_takes_a_share_of_the_context_and_a_round_not_much_more() {
        assert_eq!(per_result(8192, 1), 6144);
        assert_eq!(per_result(8192, 4), 2457);
        assert_eq!(per_result(8192, 100), 1024, "every call gets something");
        assert_eq!(per_result(131_072, 1), 98_304);
        assert_eq!(per_result(0, 3), usize::MAX, "an unknown context sets no limit");
        for calls in 1..=8 {
            assert!(per_result(8192, calls) * calls / 3 <= 8192 * 4 / 10 + 1, "{calls} calls");
        }
    }

    #[test]
    fn whole_lines_fill_the_room_and_the_rest_is_counted() {
        let all = || ["one", "two", "three", "4"].into_iter().map(String::from);
        assert_eq!(lines(all(), 100), ("one\ntwo\nthree\n4".into(), 0));
        assert_eq!(lines(all(), 8), ("one\ntwo".into(), 2), "nothing after the first line that did not fit");
        assert_eq!(lines(all(), 2), (String::new(), 4));
    }

    #[test]
    fn the_long_ones_give_and_the_short_ones_stay() {
        assert_eq!(level(&[10, 1000, 20, 3000], 2030), 1000);
        assert_eq!(level(&[10, 1000, 20, 3000], 830), 400);
        assert_eq!(level(&[10, 20], 100), usize::MAX);
        assert_eq!(level(&[], 0), usize::MAX);
    }
}

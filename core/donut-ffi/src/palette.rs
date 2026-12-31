//! Command palette ranking (⌘K on iPad). The app lists what it can do (hosts, open sessions,
//! agents, actions) as entries; this filters and orders them for what was typed. Entries carry
//! untrusted text (agent names, remote titles), so every input is bounded before it is scanned.

/// Most entries ranked; the rest are ignored (a palette never shows that many).
const MAX_ENTRIES: usize = 1000;
/// Characters of a title or subtitle looked at.
const MAX_FIELD_CHARS: usize = 256;
/// Characters of the query looked at.
const MAX_QUERY_CHARS: usize = 64;
/// Most whitespace-separated query words.
const MAX_TOKENS: usize = 8;

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    pub title: String,
    pub subtitle: String,
}

/// Indices of `entries` that match `query`, best first. Every word of the query must match the
/// title or the subtitle, as a substring or else as an in-order subsequence; title hits, word
/// starts and contiguous runs rank higher. Ties keep the app's order. An empty query keeps
/// every entry in order.
#[uniffi::export]
pub fn palette_rank(query: String, entries: Vec<PaletteEntry>) -> Vec<u32> {
    let q: String = query.chars().take(MAX_QUERY_CHARS).collect();
    let tokens: Vec<Vec<char>> = q.split_whitespace().take(MAX_TOKENS).map(fold).collect();
    let entries = &entries[..entries.len().min(MAX_ENTRIES)];
    if tokens.is_empty() {
        return (0..entries.len() as u32).collect();
    }
    let mut scored: Vec<(i64, u32)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let title = fold(&e.title);
            let sub = fold(&e.subtitle);
            let mut total = 0i64;
            for t in &tokens {
                let best = match (score(t, &title), score(t, &sub)) {
                    (Some(a), Some(b)) => (a * 2).max(b),
                    (Some(a), None) => a * 2,
                    (None, Some(b)) => b,
                    (None, None) => return None,
                };
                total += best;
            }
            Some((total, i as u32))
        })
        .collect();
    // Stable: equal scores keep the order the app listed them in.
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    scored.into_iter().map(|(_, i)| i).collect()
}

/// Lowercased, bounded, as chars (so indexing never splits a code point).
fn fold(s: &str) -> Vec<char> {
    s.chars().take(MAX_FIELD_CHARS).flat_map(char::to_lowercase).take(MAX_FIELD_CHARS).collect()
}

fn word_start(h: &[char], i: usize) -> bool {
    i == 0 || !h[i - 1].is_alphanumeric()
}

/// How well `needle` matches `hay`, or `None` when it does not.
fn score(needle: &[char], hay: &[char]) -> Option<i64> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    // A contiguous hit beats any scattered one; earlier and at a word start is better.
    if let Some(p) = (0..=hay.len() - needle.len()).find(|&p| hay[p..p + needle.len()] == *needle) {
        let mut s = 1000 + 10 * needle.len() as i64 - p.min(50) as i64;
        if p == 0 {
            s += 300;
        } else if word_start(hay, p) {
            s += 150;
        }
        if needle.len() == hay.len() {
            s += 200;
        }
        return Some(s);
    }
    // In-order subsequence, greedy left to right, preferring word starts when both are possible
    // later is not attempted: the palette only needs a sensible order, not the optimal one.
    let mut s = 0i64;
    let mut at = 0usize;
    let mut prev: Option<usize> = None;
    for &c in needle {
        let i = (at..hay.len()).find(|&i| hay[i] == c)?;
        s += 10;
        if word_start(hay, i) {
            s += 8;
        }
        match prev {
            Some(p) if p + 1 == i => s += 6,
            Some(p) => s -= (i - p - 1).min(10) as i64,
            None => s -= i.min(10) as i64,
        }
        prev = Some(i);
        at = i + 1;
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(title: &str, subtitle: &str) -> PaletteEntry {
        PaletteEntry { title: title.into(), subtitle: subtitle.into() }
    }

    fn rank(q: &str, es: &[PaletteEntry]) -> Vec<u32> {
        palette_rank(q.into(), es.to_vec())
    }

    fn entries() -> Vec<PaletteEntry> {
        vec![
            e("New shell", "mini"),
            e("Files", "mini"),
            e("Switch to reviewer", "mini · t3"),
            e("Forwards", "studio"),
            e("New shell", "studio"),
            e("Open mini", "host"),
        ]
    }

    #[test]
    fn empty_query_keeps_everything_in_order() {
        assert_eq!(rank("", &entries()), vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(rank("   ", &entries()), vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn prefix_ranks_first_and_ties_keep_order() {
        let r = rank("new", &entries());
        assert_eq!(r, vec![0, 4]);
    }

    #[test]
    fn every_word_must_match_title_or_subtitle() {
        assert_eq!(rank("shell studio", &entries()), vec![4]);
        assert_eq!(rank("shell nowhere", &entries()), Vec::<u32>::new());
    }

    #[test]
    fn case_insensitive() {
        assert_eq!(rank("FILES", &entries()), vec![1]);
    }

    #[test]
    fn subsequence_matches_after_substrings() {
        // "rvw" is only a scattered match in "Switch to reviewer".
        assert_eq!(rank("rvw", &entries()), vec![2]);
        // "mini" is a title substring for "Open mini" but only a subtitle for the rest, and title
        // hits weigh double.
        assert_eq!(rank("mini", &entries())[0], 5);
    }

    #[test]
    fn a_substring_hit_ranks_above_a_scattered_one() {
        // Both match "rvw": the second as a substring (mid-title, no exact-title bonus), the
        // first only as a subsequence.
        let es = vec![e("r-v-w tool", ""), e("the rvw tool", "")];
        assert_eq!(rank("rvw", &es), vec![1, 0]);
        let es = vec![e("r e v", ""), e("prev", "")];
        assert_eq!(rank("rev", &es), vec![1, 0]);
    }

    #[test]
    fn a_scattered_match_at_word_starts_beats_one_mid_word() {
        // Neither holds "rv" as a substring; the second hits two word starts.
        let es = vec![e("xrxv", ""), e("x r v", "")];
        assert_eq!(rank("rv", &es), vec![1, 0]);
    }

    #[test]
    fn word_start_beats_mid_word() {
        let es = vec![e("abshell", ""), e("ab shell", "")];
        assert_eq!(rank("shell", &es), vec![1, 0]);
    }

    #[test]
    fn exact_title_beats_longer_title() {
        let es = vec![e("files browser", ""), e("files", "")];
        assert_eq!(rank("files", &es), vec![1, 0]);
    }

    #[test]
    fn no_match_when_needle_longer() {
        assert_eq!(rank("toolongquery", &[e("short", "x")]), Vec::<u32>::new());
    }

    #[test]
    fn hostile_inputs_are_bounded() {
        let huge = "a".repeat(100_000);
        let many: Vec<PaletteEntry> = (0..5000).map(|i| e(&format!("item {i}"), &huge)).collect();
        let r = palette_rank("item".into(), many);
        assert_eq!(r.len(), MAX_ENTRIES);
        // A query past the cap is cut to its first 64 characters, not rejected: 10,000 a's match
        // a title of 64 (uncut, the needle would be longer than the title).
        assert_eq!(rank(&"a".repeat(10_000), &[e(&"a".repeat(MAX_QUERY_CHARS), "")]), vec![0]);
        // Only the first 256 characters of a field are scanned, before and after case folding
        // ('İ' folds to two characters).
        let late = |pad: &str| e(&format!("{pad} needle"), &format!("{pad} needle"));
        assert!(rank("needle", &[late(&"x".repeat(300))]).is_empty(), "a word past char 256 matched");
        assert!(rank("needle", &[late(&"İ".repeat(200))]).is_empty(), "a word past char 256 after folding matched");
        assert_eq!(rank("needle", &[late(&"x".repeat(200))]), vec![0], "inside the cap it matches");
        // Only the first 8 words count: a 9th that matches nothing doesn't exclude the entry.
        assert_eq!(rank("a b c d e f g h zzz", &[e("a b c d e f g h", "")]), vec![0]);
        // Multibyte and odd case folding never panic.
        assert_eq!(rank("İ", &[e("İstanbul", "")]), vec![0]);
        assert_eq!(rank("ß", &[e("straße", "🍩")]), vec![0]);
    }
}

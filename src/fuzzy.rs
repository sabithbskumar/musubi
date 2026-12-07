//! Small subsequence fuzzy matcher for the quick switcher, command palette and link autocomplete.

fn score_from(q: &[char], c: &[char], start: usize) -> Option<i32> {
    let mut qi = 0;
    let mut total = 0;
    let mut prev_match: Option<usize> = None;
    for (ci, ch) in c.iter().enumerate().skip(start) {
        if qi < q.len() && *ch == q[qi] {
            let mut s = 10;
            if prev_match == Some(ci.wrapping_sub(1)) {
                s += 15;
            }
            if ci == 0 || !c[ci - 1].is_alphanumeric() {
                s += 20;
            }
            if let Some(p) = prev_match {
                s -= (ci - p - 1).min(10) as i32;
            }
            total += s;
            prev_match = Some(ci);
            qi += 1;
        }
    }
    (qi == q.len()).then(|| total - (start.min(20) as i32))
}

pub fn score(query: &str, candidate: &str) -> Option<i32> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    let cand = candidate.to_lowercase();
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    let c: Vec<char> = cand.chars().collect();
    if q.is_empty() {
        return Some(0);
    }
    // Try a few starting points instead of greedily taking the first match.
    let best = c.iter().enumerate().filter(|(_, ch)| **ch == q[0]).take(8).filter_map(|(i, _)| score_from(&q, &c, i)).max()?;
    let mut total = best;
    // A literal substring match (especially at a word start) beats a scattered one.
    if let Some(pos) = cand.find(&query) {
        let word_start = pos == 0 || !cand[..pos].chars().next_back().is_some_and(|ch| ch.is_alphanumeric());
        total += 40 + if word_start { 25 } else { 0 };
    }
    total -= (c.len() as i32 / 8).min(10);
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn ranks() {
        assert!(score("ws", "Welcome Start").unwrap() > score("ws", "Awesome").unwrap());
        assert!(score("xyz", "abc").is_none());
        assert!(score("note", "note").unwrap() > score("note", "my notebook").unwrap());
        assert!(score("light", "Toggle light / dark theme").unwrap() > score("light", "Toggle right panel").unwrap());
        assert!(score("graph", "Open graph view").unwrap() > score("graph", "Toggle right panel").unwrap_or(0));
    }
}

//! Fuzzy search, as in fzf: each word's letters must appear in order and close
//! together. Words may come in any order. A capital letter makes its word care
//! about case.

/// Characters looked at in one text. Clipboard texts can be huge.
const REACH: usize = 20_000;

#[derive(Clone, Debug, Default)]
pub struct Query {
    text: String,
    words: Vec<Word>,
}

#[derive(Clone, Debug)]
struct Word {
    letters: Vec<char>,
    cased: bool,
}

/// Where a query was found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hit {
    /// Higher is better.
    pub score: i32,
    /// The characters that matched, by number, in order.
    pub at: Vec<usize>,
}

impl Query {
    pub fn new(text: &str) -> Self {
        let words = text
            .split_whitespace()
            .map(|w| Word { letters: w.chars().collect(), cased: w.chars().any(char::is_uppercase) })
            .collect();
        Query { text: text.into(), words }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// An empty query is found everywhere.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn find(&self, text: &str) -> Option<Hit> {
        let mut hit = Hit::default();
        if self.is_empty() {
            return Some(hit);
        }
        let text: Vec<char> = text.chars().take(REACH).collect();
        for word in &self.words {
            let found = word.find(&text)?;
            hit.score += found.score;
            hit.at.extend(found.at);
        }
        hit.at.sort_unstable();
        hit.at.dedup();
        Some(hit)
    }

    /// What is found among `all`, best first. Equals, and everything when the query
    /// is empty, keep their order.
    pub fn rank<T>(&self, all: impl IntoIterator<Item = T>, text: impl Fn(&T) -> String) -> Vec<(T, Hit)> {
        let mut found: Vec<(T, Hit)> = all.into_iter().filter_map(|x| self.find(&text(&x)).map(|hit| (x, hit))).collect();
        found.sort_by_key(|(_, hit)| std::cmp::Reverse(hit.score));
        found
    }
}

impl Word {
    fn is(&self, a: char, b: char) -> bool {
        a == b || (!self.cased && a.to_lowercase().eq(b.to_lowercase()))
    }

    fn find(&self, text: &[char]) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        for start in (0..text.len()).filter(|&i| self.is(text[i], self.letters[0])) {
            if let Some(hit) = self.from(text, start).filter(|h| best.as_ref().is_none_or(|b| h.score > b.score)) {
                best = Some(hit);
            }
        }
        best
    }

    /// The match that begins at `start`, if the rest follows soon enough.
    fn from(&self, text: &[char], start: usize) -> Option<Hit> {
        let end = text.len().min(start + self.letters.len() * 4 + 4);
        let (mut score, mut at, mut next) = (0, Vec::with_capacity(self.letters.len()), start);
        for &letter in &self.letters {
            let found = (next..end).find(|&i| self.is(text[i], letter))?;
            score += 16 - 2 * (found - next) as i32;
            if found == next && found != start {
                score += 8;
            }
            if starts_word(text, found) {
                score += 8;
            }
            at.push(found);
            next = found + 1;
        }
        Some(Hit { score, at })
    }
}

fn starts_word(text: &[char], i: usize) -> bool {
    let Some(before) = i.checked_sub(1).map(|i| text[i]) else { return true };
    !before.is_alphanumeric() || (before.is_lowercase() && text[i].is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(query: &str, text: &str) -> Option<Vec<usize>> {
        Query::new(query).find(text).map(|h| h.at)
    }

    #[test]
    fn letters_in_order_and_near() {
        assert_eq!(found("frfx", "Firefox"), Some(vec![0, 2, 4, 6]));
        assert_eq!(found("xf", "Firefox"), None);
        assert_eq!(found("ab", &format!("a{}b", "-".repeat(40))), None);
        assert_eq!(found("", "anything"), Some(vec![]));
        assert_eq!(found("a", ""), None);
    }

    #[test]
    fn prefers_whole_words() {
        assert_eq!(found("fox", "fa o x fox"), Some(vec![7, 8, 9]));
    }

    #[test]
    fn words_in_any_order_and_smart_case() {
        assert_eq!(found("two one", "one two"), Some(vec![0, 1, 2, 4, 5, 6]));
        assert!(found("moss", "MOSS").is_some());
        assert!(found("Moss", "moss").is_none());
        assert!(found("é", "É").is_some());
    }

    #[test]
    fn ranks_the_best_first_and_keeps_order_otherwise() {
        let names = ["slow mow", "flow", "moss"];
        let rank = |q: &str| Query::new(q).rank(names, |n| n.to_string()).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(rank("flow"), ["flow"]);
        assert_eq!(rank("mo"), ["slow mow", "moss"]); // equally good
        assert_eq!(rank("mos"), ["moss"]);
        assert_eq!(rank(""), names);
    }
}

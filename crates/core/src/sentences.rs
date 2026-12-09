//! Sentence splitting for cleaned paper text.

/// Words that end with a period but don't end a sentence.
const NO_BREAK_AFTER: &[&str] = &[
    "dr", "mr", "mrs", "ms", "prof", "st", "jr", "sr", "vol", "pp", "no", "inc", "ltd", "co",
    "approx", "fig", "figs", "eq", "eqs", "sec", "ref", "refs", "al", "e.g", "i.e", "cf", "vs",
    "resp", "ca",
];

/// Splits text into sentences. Handles initials ("J. Smith"), decimals,
/// common abbreviations and closing quotes/brackets after the full stop.
pub fn split_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '.' | '!' | '?') {
            // Swallow repeated punctuation and closing quotes/brackets.
            let mut end = i + 1;
            while end < chars.len()
                && matches!(
                    chars[end],
                    '.' | '!' | '?' | '"' | '\'' | ')' | ']' | '”' | '’'
                )
            {
                end += 1;
            }
            let followed_by_space = end < chars.len() && chars[end].is_whitespace();
            let mut next = end;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            let next_starts_sentence = next < chars.len()
                && (chars[next].is_uppercase()
                    || chars[next].is_ascii_digit()
                    || matches!(chars[next], '"' | '“' | '(' | '['));
            if (followed_by_space && next_starts_sentence && !is_abbreviation(&chars[start..i], c))
                || next >= chars.len()
            {
                push(&mut sentences, &chars[start..end]);
                start = next;
                i = next;
                continue;
            }
            i = end;
            continue;
        }
        i += 1;
    }
    if start < chars.len() {
        push(&mut sentences, &chars[start..]);
    }
    sentences
}

fn push(out: &mut Vec<String>, chars: &[char]) {
    let s: String = chars.iter().collect::<String>().trim().to_string();
    if !s.is_empty() {
        out.push(s);
    }
}

fn is_abbreviation(before: &[char], punct: char) -> bool {
    if punct != '.' {
        return false;
    }
    let word: String = before
        .iter()
        .rev()
        .take_while(|c| !c.is_whitespace() && **c != '(')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if word.is_empty() {
        return false;
    }
    // Single capital initial: "J. Smith".
    if word.chars().count() == 1 && word.chars().all(char::is_uppercase) {
        return true;
    }
    NO_BREAK_AFTER.contains(&word.to_lowercase().as_str())
}

/// Splits sentences longer than `max_chars` at semicolons, then commas, so
/// each piece is a comfortable unit for speech synthesis and highlighting.
pub fn split_long(sentence: &str, max_chars: usize) -> Vec<String> {
    if sentence.chars().count() <= max_chars {
        return vec![sentence.to_string()];
    }
    for sep in ["; ", ", ", " "] {
        let parts: Vec<&str> = sentence.split_inclusive(sep).collect();
        if parts.len() < 2 {
            continue;
        }
        let mut out = Vec::new();
        let mut current = String::new();
        for part in parts {
            if !current.is_empty() && current.chars().count() + part.chars().count() > max_chars {
                out.push(current.trim().to_string());
                current.clear();
            }
            current.push_str(part);
        }
        if !current.trim().is_empty() {
            out.push(current.trim().to_string());
        }
        if out.iter().all(|p| p.chars().count() <= max_chars) || sep == " " {
            return out;
        }
    }
    vec![sentence.to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_simple_sentences() {
        assert_eq!(
            split_sentences("One here. Two there! Three?"),
            ["One here.", "Two there!", "Three?"]
        );
    }

    #[test]
    fn keeps_decimals_initials_and_abbreviations() {
        assert_eq!(
            split_sentences("Accuracy was 93.5 percent. J. Smith and Dr. Lee agreed. Next."),
            [
                "Accuracy was 93.5 percent.",
                "J. Smith and Dr. Lee agreed.",
                "Next."
            ]
        );
        assert_eq!(
            split_sentences("We use no. 5 of vol. 2 here."),
            ["We use no. 5 of vol. 2 here."]
        );
    }

    #[test]
    fn handles_quotes_brackets_and_digits() {
        assert_eq!(
            split_sentences("He said \"stop.\" Then left. (It rained.) 2020 was hard."),
            [
                "He said \"stop.\"",
                "Then left.",
                "(It rained.)",
                "2020 was hard."
            ]
        );
    }

    #[test]
    fn does_not_split_before_lowercase() {
        assert_eq!(
            split_sentences("Values e.g. three. and so on."),
            ["Values e.g. three. and so on."]
        );
    }

    #[test]
    fn splits_long_sentences_at_clauses() {
        let long = "first clause is here; second clause is here; third clause is here";
        assert_eq!(
            split_long(long, 30),
            [
                "first clause is here;",
                "second clause is here;",
                "third clause is here"
            ]
        );
        assert_eq!(split_long("short", 30), ["short"]);
    }
}

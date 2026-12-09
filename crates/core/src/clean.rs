//! Turning paper text into text that sounds right when read aloud:
//! citations, abbreviations, symbols, URLs, acronyms and user pronunciations.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CleanOptions {
    /// Keep citations such as `[12]` and `(Smith et al., 2020)` in the text.
    pub keep_citations: bool,
}

/// Acronym → long form, learned from patterns like
/// "convolutional neural network (CNN)".
pub type Acronyms = BTreeMap<String, String>;

/// User pronunciation fixes: written word → how to say it. Matched as whole
/// words, case-insensitively.
#[derive(Clone, Debug, Default)]
pub struct Pronunciations {
    entries: Vec<(String, String)>,
    pattern: Option<Regex>,
}

impl Pronunciations {
    pub fn new(map: impl IntoIterator<Item = (String, String)>) -> Self {
        let mut entries: Vec<(String, String)> = map
            .into_iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .collect();
        // Longest first so "CRISPR-Cas9" wins over "CRISPR".
        entries.sort_by_key(|e| std::cmp::Reverse(e.0.len()));
        let pattern = (!entries.is_empty()).then(|| {
            let alternatives: Vec<String> = entries.iter().map(|(k, _)| regex::escape(k)).collect();
            Regex::new(&format!(r"(?i)\b(?:{})\b", alternatives.join("|"))).unwrap()
        });
        Self { entries, pattern }
    }

    /// Reads a JSON object `{"word": "spoken form", …}`.
    pub fn from_json(json: &str) -> serde_json::Result<Self> {
        let map: BTreeMap<String, String> = serde_json::from_str(json)?;
        Ok(Self::new(map))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn lookup(&self, word: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(word) || k.to_lowercase() == word.to_lowercase())
            .map(|(_, v)| v.as_str())
    }

    fn covers(&self, word: &str) -> bool {
        self.lookup(word).is_some()
    }

    pub fn apply(&self, text: &str) -> String {
        match &self.pattern {
            None => text.to_string(),
            Some(re) => re
                .replace_all(text, |c: &Captures| {
                    self.lookup(&c[0]).unwrap_or(&c[0]).to_string()
                })
                .into_owned(),
        }
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

// ---------------------------------------------------------------- normalise

static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"[ \t\u{00A0}\u{2009}\u{202F}]+"));

/// Fixes ligatures, soft hyphens, odd spaces and unicode minus signs.
pub fn normalize(text: &str) -> String {
    let mut s = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            'ﬀ' => s.push_str("ff"),
            'ﬁ' => s.push_str("fi"),
            'ﬂ' => s.push_str("fl"),
            'ﬃ' => s.push_str("ffi"),
            'ﬄ' => s.push_str("ffl"),
            'ﬅ' | 'ﬆ' => s.push_str("st"),
            '\u{00AD}' | '\u{200B}' => {}
            '\n' | '\r' => s.push(' '),
            '‐' | '‑' => s.push('-'),
            _ => s.push(c),
        }
    }
    SPACES.replace_all(&s, " ").trim().to_string()
}

// ---------------------------------------------------------------- citations

const NAME: &str = r"\p{Lu}[\p{L}'’\-]+";

static NUMERIC_CITATION: LazyLock<Regex> =
    LazyLock::new(|| re(r"\s*\[\s*\d+[a-z]?(?:\s*[-–—,;]\s*\d+[a-z]?)*\s*\]"));
static BRACKET_AUTHOR_YEAR: LazyLock<Regex> =
    LazyLock::new(|| re(r"\s*\[[^\[\]]*?\p{Lu}[^\[\]]*?(?:19|20)\d{2}[a-z]?[^\[\]]*\]"));
static PAREN_AUTHOR_YEAR: LazyLock<Regex> = LazyLock::new(|| {
    let author = format!(r"{NAME}(?:\s+(?:and|&)\s+{NAME}|\s+et\s+al\.?)?");
    let one = format!(r"{author},?\s+(?:19|20)\d{{2}}[a-z]?(?:\s*,\s*(?:19|20)\d{{2}}[a-z]?)*");
    re(&format!(
        r"\s*\((?:(?:see|e\.g\.,?|cf\.|i\.e\.,?)\s+)?{one}(?:\s*;\s*{one})*\)"
    ))
});
static NARRATIVE_YEAR: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"({NAME}(?:\s+(?:and|&)\s+{NAME}|\s+et\s+al\.)?)\s+\((?:19|20)\d{{2}}[a-z]?\)"
    ))
});
static SPACE_BEFORE_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"\s+([.,;:!?)])"));
static EMPTY_PARENS: LazyLock<Regex> = LazyLock::new(|| re(r"\(\s*[,;]?\s*\)|\[\s*\]"));

pub fn remove_citations(text: &str) -> String {
    let s = NUMERIC_CITATION.replace_all(text, "");
    let s = BRACKET_AUTHOR_YEAR.replace_all(&s, "");
    let s = PAREN_AUTHOR_YEAR.replace_all(&s, "");
    let s = NARRATIVE_YEAR.replace_all(&s, "$1");
    tidy(&s)
}

fn tidy(text: &str) -> String {
    let s = EMPTY_PARENS.replace_all(text, "");
    let s = SPACE_BEFORE_PUNCT.replace_all(&s, "$1");
    SPACES.replace_all(&s, " ").trim().to_string()
}

// ------------------------------------------------------------ abbreviations

static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (re(r"\bFigs\.\s*"), "Figures "),
        (re(r"\b(?:Fig|FIG)\.\s*"), "Figure "),
        (re(r"\bEqs\.\s*\(?(\d+)\)?"), "Equations $1"),
        (re(r"\bEq\.\s*\(?(\d+)\)?"), "Equation $1"),
        (re(r"\bTabs?\.\s*(\d)"), "Table $1"),
        (re(r"\bSecs?t?\.\s*(\d)"), "Section $1"),
        (re(r"§\s*(\d)"), "Section $1"),
        (re(r"\bRefs?\.\s*(\d)"), "Reference $1"),
        (re(r"\bSupp(?:l)?\.\s*"), "Supplementary "),
        (re(r"\be\.\s?g\.(,?)"), "for example$1"),
        (re(r"\bi\.\s?e\.(,?)"), "that is$1"),
        (re(r"\bet al\.(\s+\p{Lu})"), "and colleagues.$1"),
        (re(r"\bet al\."), "and colleagues"),
        (re(r"\bcf\."), "compare"),
        (re(r"\bvs\.?(\s)"), "versus$1"),
        (re(r"\bapprox\."), "approximately"),
        (re(r"\bresp\."), "respectively"),
        (re(r"\betc\.(\s+\p{Lu}|$)"), "et cetera.$1"),
        (re(r"\betc\."), "et cetera"),
        (re(r"\bw\.r\.t\."), "with respect to"),
        (re(r"\bs\.t\."), "such that"),
        (re(r"\bNo\.\s*(\d)"), "number $1"),
        (re(r"\bp\s*<\s*"), "p less than "),
        (re(r"\bp\s*=\s*"), "p equals "),
        (re(r"\s*≤\s*"), " less than or equal to "),
        (re(r"\s*≥\s*"), " greater than or equal to "),
        (re(r"\s*≈\s*"), " approximately "),
        (re(r"\s*±\s*"), " plus or minus "),
        (re(r"(\d)\s*×\s*(\d)"), "$1 by $2"),
        (re(r"(\d)\s*×"), "$1 times"),
        (re(r"−\s*(\d)"), "minus $1"),
        (re(r"~\s*(\d)"), "about $1"),
        (re(r"(\d)\s*°\s*C\b"), "$1 degrees Celsius"),
        (re(r"(\d)\s*[µμ]m\b"), "$1 micrometres"),
        (re(r"(\d)\s*[µμ]g\b"), "$1 micrograms"),
        (re(r"(\d)\s*[µμ]L\b"), "$1 microlitres"),
        (re(r"(\d)\s*%"), "$1 percent"),
        (re(r"\s*&\s*"), " and "),
    ]
});

pub fn expand_abbreviations(text: &str) -> String {
    let mut s = text.to_string();
    for (pattern, replacement) in RULES.iter() {
        s = pattern.replace_all(&s, *replacement).into_owned();
    }
    SPACES.replace_all(&s, " ").trim().to_string()
}

// -------------------------------------------------------- links and emails

static URL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:https?://|www\.)\S+[^\s.,;:)\]]"));
static DOI: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bdoi:\s*\S+[^\s.,;:)\]]"));
static EMAIL: LazyLock<Regex> = LazyLock::new(|| re(r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b"));

pub fn replace_links(text: &str) -> String {
    let s = URL.replace_all(text, "a link");
    let s = DOI.replace_all(&s, "");
    let s = EMAIL.replace_all(&s, "an email address");
    tidy(&s)
}

// ----------------------------------------------------------------- acronyms

static ACRONYM_DEF: LazyLock<Regex> = LazyLock::new(|| {
    re(r"((?:[\p{L}][\p{L}\-]*\s+){1,8})\((\p{Lu}[\p{L}\d]*\p{Lu}[\p{L}\d]*?s?)\)")
});

fn initials(words: &[&str]) -> Vec<char> {
    words
        .iter()
        .flat_map(|w| w.split('-'))
        .filter_map(|w| w.chars().next())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn is_subsequence(needle: &[char], hay: &[char]) -> bool {
    let mut it = hay.iter();
    needle.iter().all(|c| it.any(|h| h == c))
}

/// Finds "long form (ACRONYM)" definitions in `text`.
pub fn learn_acronyms(text: &str, into: &mut Acronyms) {
    for cap in ACRONYM_DEF.captures_iter(text) {
        let acronym = cap[2].to_string();
        if acronym.len() > 10 {
            continue;
        }
        let letters: Vec<char> = acronym
            .trim_end_matches('s')
            .chars()
            .filter(|c| c.is_alphabetic())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let words: Vec<&str> = cap[1].split_whitespace().collect();
        // Shortest suffix of words whose first initial matches and contains
        // the acronym letters in order — and not much longer than the
        // acronym (allowing a couple of small words like "of the").
        let max_words = letters.len() + 2;
        for start in (words.len().saturating_sub(max_words)..words.len()).rev() {
            let span = &words[start..];
            let ini = initials(span);
            if ini.first() == letters.first() && is_subsequence(&letters, &ini) {
                into.entry(acronym.clone())
                    .or_insert_with(|| span.join(" "));
                break;
            }
        }
    }
}

static CAPS_TOKEN: LazyLock<Regex> = LazyLock::new(|| re(r"\b(\p{Ll}?\p{Lu}{2,6}\d?)(s?)\b"));

const NOT_ACRONYMS: &[&str] = &[
    "AND", "THE", "FOR", "OF", "IN", "ON", "TO", "OR", "NOT", "ALL", "ARE", "WITH", "BY", "AN",
    "AS", "AT", "IS", "IT", "BE", "WE", "OUR", "NO", "YES", "OK", "US", "UK", "EU", "VS",
    // Roman numerals ("Phase II", "Type III").
    "II", "III", "IV", "VI", "VII", "VIII", "IX", "XI", "XII", "XIII", "XIV", "XV",
];

/// How to say an acronym: letter by letter, unless it looks pronounceable as
/// a word (4+ letters with vowels, like "BERT" or "NASA").
pub fn spoken_acronym(acronym: &str) -> String {
    let core: String = acronym.chars().filter(|c| c.is_alphabetic()).collect();
    let has_vowel = core.chars().any(|c| "AEIOUaeiou".contains(c));
    if core.chars().count() >= 4 && has_vowel && acronym.chars().all(|c| !c.is_lowercase()) {
        return acronym.to_string();
    }
    acronym
        .chars()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Spells out short all-caps acronyms so the voice reads them as letters.
/// Skipped for text that is mostly upper case (shouty headings).
pub fn speak_acronyms(text: &str, pron: &Pronunciations) -> String {
    let letters = text.chars().filter(|c| c.is_alphabetic()).count().max(1);
    let upper = text.chars().filter(|c| c.is_uppercase()).count();
    if upper * 10 > letters * 6 {
        return text.to_string();
    }
    let stop: HashSet<&str> = NOT_ACRONYMS.iter().copied().collect();
    CAPS_TOKEN
        .replace_all(text, |c: &Captures| {
            let word = &c[1];
            let plural = &c[2];
            if stop.contains(word) || pron.covers(word) || pron.covers(&c[0]) {
                return c[0].to_string();
            }
            let spoken = spoken_acronym(word);
            if spoken == word {
                return c[0].to_string();
            }
            if plural.is_empty() {
                spoken
            } else {
                format!("{spoken}'s")
            }
        })
        .into_owned()
}

// ------------------------------------------------------------------ pipeline

/// Full cleanup of one paragraph for listening.
pub fn clean_for_speech(text: &str, opts: &CleanOptions, pron: &Pronunciations) -> String {
    let mut s = normalize(text);
    if !opts.keep_citations {
        s = remove_citations(&s);
    }
    s = replace_links(&s);
    s = pron.apply(&s);
    s = expand_abbreviations(&s);
    s = speak_acronyms(&s, pron);
    tidy(&s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Pronunciations {
        Pronunciations::default()
    }

    #[test]
    fn normalizes_ligatures_and_spaces() {
        assert_eq!(normalize("ﬁne\u{00A0}  eﬀect\u{00AD}ive"), "fine effective");
    }

    #[test]
    fn removes_numeric_citations() {
        assert_eq!(remove_citations("as shown [12]."), "as shown.");
        assert_eq!(
            remove_citations("prior work [3, 5–7] found"),
            "prior work found"
        );
        assert_eq!(remove_citations("in [1-4], and [12a]"), "in, and");
    }

    #[test]
    fn removes_author_year_citations() {
        assert_eq!(
            remove_citations("is common (Smith et al., 2020)."),
            "is common."
        );
        assert_eq!(
            remove_citations("is common (Smith and Jones, 2019; Lee 2020a)."),
            "is common."
        );
        assert_eq!(
            remove_citations("results (see Lee, 2018, 2019) show"),
            "results show"
        );
        assert_eq!(
            remove_citations("as [Smith et al., 2021] noted"),
            "as noted"
        );
    }

    #[test]
    fn keeps_names_in_narrative_citations() {
        assert_eq!(
            remove_citations("Smith et al. (2020) showed"),
            "Smith et al. showed"
        );
        assert_eq!(
            remove_citations("Lee and Park (2019a) argued"),
            "Lee and Park argued"
        );
    }

    #[test]
    fn does_not_remove_ordinary_parentheses() {
        assert_eq!(
            remove_citations("the mean (SD) was 4 (n = 20)."),
            "the mean (SD) was 4 (n = 20)."
        );
        assert_eq!(
            remove_citations("see Table 2 (2020 cohort)."),
            "see Table 2 (2020 cohort)."
        );
    }

    #[test]
    fn expands_abbreviations() {
        assert_eq!(
            expand_abbreviations("see Fig. 3 and Figs. 4–5"),
            "see Figure 3 and Figures 4–5"
        );
        assert_eq!(
            expand_abbreviations("from Eq. (2), e.g., the loss"),
            "from Equation 2, for example, the loss"
        );
        assert_eq!(expand_abbreviations("i.e. small"), "that is small");
        assert_eq!(
            expand_abbreviations("Smith et al. showed"),
            "Smith and colleagues showed"
        );
        assert_eq!(expand_abbreviations("A vs. B"), "A versus B");
        assert_eq!(
            expand_abbreviations("cats, dogs, etc. The end"),
            "cats, dogs, et cetera. The end"
        );
        assert_eq!(
            expand_abbreviations("~5% at 37 °C"),
            "about 5 percent at 37 degrees Celsius"
        );
        assert_eq!(
            expand_abbreviations("p < 0.05, 3 × 4, 10× faster"),
            "p less than 0.05, 3 by 4, 10 times faster"
        );
        assert_eq!(
            expand_abbreviations("−2 ± 0.1"),
            "minus 2 plus or minus 0.1"
        );
    }

    #[test]
    fn replaces_links() {
        assert_eq!(
            replace_links("code at https://github.com/x/y."),
            "code at a link."
        );
        assert_eq!(
            replace_links("mail me@uni.edu today"),
            "mail an email address today"
        );
        assert_eq!(replace_links("doi: 10.1000/xyz123 end"), "end");
    }

    #[test]
    fn learns_acronyms() {
        let mut a = Acronyms::new();
        learn_acronyms(
            "We use a convolutional neural network (CNN) and magnetic resonance imaging (MRI).",
            &mut a,
        );
        learn_acronyms(
            "We fine-tune Bidirectional Encoder Representations from Transformers (BERT).",
            &mut a,
        );
        learn_acronyms("Results (ABC) unrelated words here (XYZ).", &mut a);
        learn_acronyms(
            "results are only based on the proposal network (RPN).",
            &mut a,
        );
        assert!(!a.contains_key("RPN"));
        assert_eq!(
            a.get("CNN").map(String::as_str),
            Some("convolutional neural network")
        );
        assert_eq!(
            a.get("MRI").map(String::as_str),
            Some("magnetic resonance imaging")
        );
        assert_eq!(
            a.get("BERT").map(String::as_str),
            Some("Bidirectional Encoder Representations from Transformers")
        );
        assert!(!a.contains_key("XYZ"));
    }

    #[test]
    fn spells_short_acronyms() {
        assert_eq!(spoken_acronym("CNN"), "C N N");
        assert_eq!(spoken_acronym("BERT"), "BERT");
        assert_eq!(spoken_acronym("fMRI"), "f M R I");
        assert_eq!(
            speak_acronyms("Our CNNs beat the RNN AND the BERT model.", &none()),
            "Our C N N's beat the R N N AND the BERT model."
        );
        assert_eq!(
            speak_acronyms("RESULTS AND DISCUSSION", &none()),
            "RESULTS AND DISCUSSION"
        );
    }

    #[test]
    fn pronunciations_override_and_match_whole_words() {
        let p = Pronunciations::from_json(
            r#"{"CRISPR": "crisper", "Saccharomyces": "sack-a-ro-my-sees"}"#,
        )
        .unwrap();
        assert_eq!(
            p.apply("CRISPR in saccharomyces, not CRISPRs"),
            "crisper in sack-a-ro-my-sees, not CRISPRs"
        );
        assert_eq!(speak_acronyms("CRISPR works", &p), "CRISPR works");
    }

    #[test]
    fn full_pipeline() {
        let text = "Deep models (LeCun et al., 2015) are used, e.g., in MRI [4]; see Fig. 2.";
        assert_eq!(
            clean_for_speech(text, &CleanOptions::default(), &none()),
            "Deep models are used, for example, in M R I; see Figure 2."
        );
        let keep = CleanOptions {
            keep_citations: true,
        };
        assert!(clean_for_speech(text, &keep, &none()).contains("[4]"));
    }
}

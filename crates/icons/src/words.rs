//! Words, as `icons/search.py` makes them: lowercase ASCII tokens, plurals
//! folded to a singular, British spellings folded to American, and the
//! optimal string alignment distance the fuzzy pass uses.
//!
//! Every function here is a line-by-line port; both sides of a match go
//! through the same folding, so a rule only has to agree with itself. Words
//! are ASCII after `tokens`, so byte slicing is character slicing.

/// Plurals the suffix rules get wrong (the same table as `IRREGULAR` in search.py).
const IRREGULAR: &[(&str, &str)] = &[
    ("mice", "mouse"),
    ("people", "person"),
    ("children", "child"),
    ("teeth", "tooth"),
    ("feet", "foot"),
    ("geese", "goose"),
    ("men", "man"),
    ("women", "woman"),
    ("leaves", "leaf"),
    ("knives", "knife"),
    ("axes", "axis"),
    ("analyses", "analysis"),
    ("indices", "index"),
    ("matrices", "matrix"),
    ("vertices", "vertex"),
    ("bacterium", "bacteria"),
    ("mitochondrion", "mitochondria"),
    ("nuclei", "nucleus"),
    ("fungi", "fungus"),
    ("larvae", "larva"),
    ("vertebrae", "vertebra"),
    ("algae", "alga"),
    ("antennae", "antenna"),
    ("formulae", "formula"),
    ("criteria", "criterion"),
    ("phenomena", "phenomenon"),
    ("stimuli", "stimulus"),
    ("loci", "locus"),
    ("foci", "focus"),
    ("genera", "genus"),
    ("cacti", "cactus"),
    ("viruses", "virus"),
    ("sinuses", "sinus"),
    ("fetuses", "fetus"),
    ("foetuses", "fetus"),
    ("bonuses", "bonus"),
    ("campuses", "campus"),
    ("censuses", "census"),
    ("statuses", "status"),
    ("octopuses", "octopus"),
    ("buses", "bus"),
    ("species", "species"),
    ("series", "series"),
];

/// Lowercase ASCII words; every other byte separates (non-ASCII characters too).
pub fn tokens(text: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for &ch in text {
        if ch.is_ascii_uppercase() {
            word.push((ch + 32) as char);
        } else if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            word.push(ch as char);
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// The singular a word folds to: the irregular table, then the suffix rules.
pub fn singular(word: &str) -> String {
    if let Some((_, one)) = IRREGULAR.iter().find(|(many, _)| *many == word) {
        return (*one).to_string();
    }
    let n = word.len();
    if n <= 3 {
        return word.to_string();
    }
    if word.ends_with("ies") && n > 4 {
        return format!("{}y", &word[..n - 3]);
    }
    for end in ["sses", "shes", "ches", "xes", "zes"] {
        if word.ends_with(end) {
            return word[..n - 2].to_string();
        }
    }
    if word.ends_with('s')
        && !(word.ends_with("ss") || word.ends_with("us") || word.ends_with("is"))
    {
        return word[..n - 1].to_string();
    }
    word.to_string()
}

/// British and American spellings folded to one form (oedema, tumour, analyse, centre).
pub fn spelling(word: &str) -> String {
    let mut w = word.to_string();
    if w.len() >= 5 {
        let (head, tail) = w.split_at(w.len() - 2);
        w = format!("{}{}", head.replace("ae", "e").replace("oe", "e"), tail);
    }
    if w.len() >= 5 && w.ends_with("our") {
        w = format!("{}or", &w[..w.len() - 3]);
    }
    if w.len() >= 6 {
        for (a, b) in [
            ("isation", "ization"),
            ("ising", "izing"),
            ("ised", "ized"),
            ("ise", "ize"),
            ("yse", "yze"),
        ] {
            if w.ends_with(a) {
                w = format!("{}{}", &w[..w.len() - a.len()], b);
                break;
            }
        }
    }
    if w.len() >= 5 && (w.ends_with("tre") || w.ends_with("bre")) {
        w = format!("{}er", &w[..w.len() - 2]);
    }
    w
}

/// The folded words of a text: tokens, each made singular, then its spelling folded.
pub fn words(text: &str) -> Vec<String> {
    tokens(text.as_bytes())
        .iter()
        .map(|t| spelling(&singular(t)))
        .collect()
}

/// Edits allowed for a query word: 0 up to 4 letters, 1 up to 8, else 2.
pub fn fuzzy_budget(word: &str) -> usize {
    match word.len() {
        0..=4 => 0,
        5..=8 => 1,
        _ => 2,
    }
}

/// Optimal string alignment distance (a transposition counts 1); `cap + 1` once over `cap`.
///
/// Stops at the first row whose minimum exceeds the cap, so a far word costs
/// about `cap` rows, not the whole table.
pub fn distance(a: &str, b: &str, cap: usize) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len().abs_diff(b.len()) > cap {
        return cap + 1;
    }
    let mut prev2: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![0; b.len() + 1];
        cur[0] = i;
        let mut row_min = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur[j] = v;
            row_min = row_min.min(v);
        }
        if row_min > cap {
            return cap + 1;
        }
        prev2 = std::mem::replace(&mut prev, cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_fold_ascii_only() {
        assert_eq!(
            tokens(b"Arrow_Right-circle 2x"),
            ["arrow", "right", "circle", "2x"]
        );
        assert!(tokens(b"  --  ").is_empty());
        assert_eq!(tokens("café".as_bytes()), ["caf"]);
    }

    #[test]
    fn singulars() {
        for (plural, one) in [
            ("cells", "cell"),
            ("mice", "mouse"),
            ("batteries", "battery"),
            ("boxes", "box"),
            ("glasses", "glass"),
            ("virus", "virus"),
            ("axis", "axis"),
            ("axes", "axis"),
            ("bus", "bus"),
            ("keys", "key"),
            ("watches", "watch"),
            ("people", "person"),
        ] {
            assert_eq!(singular(plural), one, "{plural}");
        }
    }

    #[test]
    fn biology_plurals_and_spelling() {
        for (word, folded) in [
            ("viruses", "virus"),
            ("species", "species"),
            ("series", "series"),
            ("bacterium", "bacteria"),
            ("mitochondrion", "mitochondria"),
            ("nuclei", "nucleus"),
            ("fungi", "fungus"),
            ("larvae", "larva"),
            ("vertebrae", "vertebra"),
            ("data", "data"),
            ("oedema", "edema"),
            ("haemoglobin", "hemoglobin"),
            ("foetuses", "fetus"),
            ("anaemia", "anemia"),
            ("tumours", "tumor"),
            ("colour", "color"),
            ("organisation", "organization"),
            ("analyse", "analyze"),
            ("centres", "center"),
            ("fibre", "fiber"),
            ("canoe", "canoe"),
            ("four", "four"),
            ("noise", "noise"),
            ("houses", "house"),
        ] {
            assert_eq!(words(word), [folded], "{word}");
        }
    }

    #[test]
    fn distances() {
        assert_eq!(distance("microscpe", "microscope", 2), 1);
        assert_eq!(distance("chemestry", "chemistry", 2), 1);
        assert_eq!(distance("ab", "ba", 2), 1);
        assert_eq!(distance("kitten", "sitting", 2), 3);
        assert_eq!(distance("abc", "abcdef", 2), 3);
        assert_eq!(distance("muose", "mouse", 1), 1);
        assert_eq!(distance("mikroskope", "microscope", 2), 2);
        assert_eq!(distance("", "", 0), 0);
    }

    #[test]
    fn budgets() {
        let got: Vec<usize> = ["hart", "mouse", "microscop", "microscope"]
            .iter()
            .map(|w| fuzzy_budget(w))
            .collect();
        assert_eq!(got, [0, 1, 2, 2]);
    }
}

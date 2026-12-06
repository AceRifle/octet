//! The person's own spelling of names and terms.
//!
//! A speech model writes "octet" or "CODEX" as it pleases. The words a
//! person gave in Settings → Voice say how they are written, and what the
//! engine wrote is put right afterwards, whichever model wrote it.

/// `text`, with every whole-word occurrence of one of `words` written the
/// way the person wrote it (`octet` → `Octet`, `CODEX` → `Codex`), compared
/// without regard to capitals. A word may be several words (`Octet
/// Connect`). Letters and digits make a word, so a match inside a longer
/// word is left alone (`octets` stays). Where two of the person's words
/// could match at the same place, the longest wins.
pub fn spell(text: &str, words: &[String]) -> String {
    // The person's words as letters, longest first.
    let mut known: Vec<Vec<char>> = words
        .iter()
        .map(|word| word.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect::<Vec<char>>())
        .filter(|word| !word.is_empty())
        .collect();
    known.sort_by_key(|word| std::cmp::Reverse(word.len()));

    let letters: Vec<char> = text.chars().collect();
    let mut written = String::with_capacity(text.len());
    let mut at = 0;
    while at < letters.len() {
        let before = at.checked_sub(1).map(|index| letters[index]);
        match known.iter().find(|word| stands_at(&letters, at, before, word)) {
            Some(word) => {
                written.extend(word.iter());
                at += word.len();
            }
            None => {
                written.push(letters[at]);
                at += 1;
            }
        }
    }
    written
}

/// Whether `word` stands at `at` as a word of its own: the same letters,
/// capitals aside, and no letter or digit running on before or after it.
fn stands_at(letters: &[char], at: usize, before: Option<char>, word: &[char]) -> bool {
    let Some(found) = letters.get(at..at + word.len()) else { return false };
    if !found.iter().zip(word).all(|(a, b)| same(*a, *b)) {
        return false;
    }
    let joined = |edge: Option<&char>, neighbour: Option<char>| {
        edge.is_some_and(|c| c.is_alphanumeric()) && neighbour.is_some_and(char::is_alphanumeric)
    };
    !joined(word.first(), before) && !joined(word.last(), letters.get(at + word.len()).copied())
}

/// The same letter, capitals aside.
fn same(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spelled(text: &str, words: &[&str]) -> String {
        let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        spell(text, &words)
    }

    #[test]
    fn the_persons_words_are_written_their_way() {
        let words = ["Octet", "Codex"];
        assert_eq!(spelled("ask octet to start CODEX.", &words), "ask Octet to start Codex.");
        assert_eq!(spelled("octet", &words), "Octet");
        assert_eq!(spelled("OCTET, codex; (oCtEt)", &words), "Octet, Codex; (Octet)");
        assert_eq!(
            spelled("Octet and Codex are right already.", &words),
            "Octet and Codex are right already."
        );
        // Without words, and without a match, nothing changes.
        assert_eq!(spelled("nothing to change here", &[]), "nothing to change here");
        assert_eq!(spelled("nothing to change here", &words), "nothing to change here");
        assert_eq!(spelled("", &words), "");
        // What stands around a word stays as it is.
        assert_eq!(spelled("octet's page, \"codex\"!", &words), "Octet's page, \"Codex\"!");
        assert_eq!(spelled("octet-codex", &words), "Octet-Codex");
    }

    #[test]
    fn a_match_inside_a_longer_word_is_left_alone() {
        let words = ["Octet", "Codex", "Åsa", "v2"];
        assert_eq!(spelled("octets and precodex", &words), "octets and precodex");
        assert_eq!(spelled("octet2 and 2octet", &words), "octet2 and 2octet");
        // Letters of any alphabet are letters.
        assert_eq!(spelled("åsa och åsas bil, ÅSA", &words), "Åsa och åsas bil, Åsa");
        assert_eq!(spelled("octetö", &words), "octetö");
        assert_eq!(spelled("use V2 not v20", &words), "use v2 not v20");
    }

    #[test]
    fn a_word_of_several_words_and_the_longest_wins() {
        let words = ["Octet", "Octet Connect", "GitHub Copilot"];
        assert_eq!(spelled("open octet connect now", &words), "open Octet Connect now");
        assert_eq!(spelled("octet connects", &words), "Octet connects");
        assert_eq!(spelled("github copilot and octet", &words), "GitHub Copilot and Octet");
        // The order the words were given in does not matter.
        assert_eq!(spelled("OCTET CONNECT", &["Octet Connect", "octet"]), "Octet Connect");
        assert_eq!(spelled("OCTET CONNECT", &["octet", "Octet Connect"]), "Octet Connect");
    }

    #[test]
    fn empty_words_are_skipped_and_odd_ones_do_no_harm() {
        assert_eq!(spelled("a b c", &["", "   ", "\t"]), "a b c");
        // Blanks around and inside a word are not part of it.
        assert_eq!(spelled("octet connect", &["  Octet   Connect \n"]), "Octet Connect");
        // A word that starts or ends with a sign needs no gap on that side.
        assert_eq!(spelled("we use c++ and .net here", &["C++", ".NET"]), "we use C++ and .NET here");
        assert_eq!(spelled("abc++", &["C++"]), "abc++");
        // Letters whose capital is longer than one letter do not break anything.
        assert_eq!(spelled("STRASSE straße", &["Straße"]), "STRASSE Straße");
        assert_eq!(spelled("İstanbul i̇stanbul", &["istanbul"]), "İstanbul i̇stanbul");
    }
}

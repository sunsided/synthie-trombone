//! Letter to sound: English spelling rules for words that the dictionary
//! does not know.
//!
//! The rules read the word from left to right. At each letter, the first
//! rule that matches gives the phonemes and the number of letters it uses.
//! The rule classes are tried in this order:
//!
//! 1. multi-letter vowel spellings ([`Word::vowel_digraph`]),
//! 2. r-coloured vowels ([`Word::r_coloured_vowel`]),
//! 3. single vowels ([`Word::vowel_ending`], [`Word::single_vowel`]),
//! 4. consonant clusters ([`Word::consonant_cluster`]),
//! 5. single consonants ([`Word::single_consonant`]).

use super::is_vowel;
use crate::phoneme::Phoneme;
use alloc::vec::Vec;

/// The result of one rule: the phonemes it makes, and the number of letters
/// it uses. The number of letters is at least 1.
type Rule = (&'static [Phoneme], usize);

/// English spelling rules for words not in the dictionary.
///
/// The function ignores all characters that are not ASCII lower-case
/// letters.
pub(super) fn letter_to_sound(word: &str) -> Vec<Phoneme> {
    let letters: Vec<u8> = word.bytes().filter(u8::is_ascii_lowercase).collect();
    let word = Word { letters: &letters };
    let mut out = Vec::new();
    let mut vowel_seen = false;

    let mut i = 0;
    while i < word.len() {
        let (ph, len) = word.rule(i, !vowel_seen);
        push_phonemes(ph, &mut out);
        if ph.iter().any(|&p| is_vowel(p) || p == Phoneme::Er) {
            vowel_seen = true;
        }

        i += len;
    }

    out
}

/// Appends `phonemes` to `out`.
///
/// A consonant that is the same as the last phoneme in `out` is dropped,
/// because double letters make one sound.
fn push_phonemes(phonemes: &[Phoneme], out: &mut Vec<Phoneme>) {
    for &p in phonemes {
        // Double letters make one sound.
        if out.last() == Some(&p) && !is_vowel(p) {
            continue;
        }

        out.push(p);
    }
}

/// Returns `true` for the vowel letters `a`, `e`, `i`, `o`, `u` and `y`.
fn is_v(c: u8) -> bool {
    matches!(c, b'a' | b'e' | b'i' | b'o' | b'u' | b'y')
}

/// Returns `true` for an ASCII lower-case letter that is not a vowel letter.
/// The 0 that [`Word::at`] returns past the end is not a consonant.
fn is_c(c: u8) -> bool {
    c.is_ascii_lowercase() && !is_v(c)
}

/// Returns `true` for letters that usually make a voiced sound: the vowel
/// letters and `b d g l m n r v w`.
fn is_voiced_letter(c: u8) -> bool {
    matches!(
        c,
        b'a' | b'e'
            | b'i'
            | b'o'
            | b'u'
            | b'y'
            | b'b'
            | b'd'
            | b'g'
            | b'l'
            | b'm'
            | b'n'
            | b'r'
            | b'v'
            | b'w'
    )
}

/// Vowel spellings that always make the same sound, in match order.
///
/// A longer spelling comes before a shorter one with the same start, for
/// example `eigh` before `ei`.
const VOWEL_DIGRAPHS: &[(&str, &[Phoneme])] = {
    use Phoneme as P;
    &[
        ("eigh", &[P::Ey]),
        ("igh", &[P::Ay]),
        ("ough", &[P::Ao]),
        ("augh", &[P::Ao]),
        ("all", &[P::Ao, P::L]),
        ("ee", &[P::Iy]),
        ("ea", &[P::Iy]),
        ("ei", &[P::Iy]),
        ("ew", &[P::Uw]),
        ("oo", &[P::Uw]),
        ("ou", &[P::Aw]),
        ("oa", &[P::Ow]),
        ("oi", &[P::Oy]),
        ("oy", &[P::Oy]),
        ("ai", &[P::Ey]),
        ("ay", &[P::Ey]),
        ("au", &[P::Ao]),
        ("aw", &[P::Ao]),
        ("ue", &[P::Uw]),
    ]
};

/// Consonant clusters that always make the same sound, in match order.
const CONSONANT_CLUSTERS: &[(&str, &[Phoneme])] = {
    use Phoneme as P;
    &[
        ("tion", &[P::Sh, P::Ax, P::N]),
        ("ture", &[P::Ch, P::Er]),
        ("tch", &[P::Ch]),
        ("ch", &[P::Ch]),
        ("sh", &[P::Sh]),
        ("ph", &[P::F]),
        ("wh", &[P::W]),
        ("ck", &[P::K]),
        ("nk", &[P::Ng, P::K]),
        ("qu", &[P::K, P::W]),
    ]
};

/// The ASCII lower-case letters of one word, with the queries that the
/// spelling rules use.
struct Word<'a> {
    /// The letters, all ASCII lower case.
    letters: &'a [u8],
}

impl Word<'_> {
    /// Number of letters.
    fn len(&self) -> usize {
        self.letters.len()
    }

    /// The letter at `i`, or 0 if `i` is past the end.
    fn at(&self, i: usize) -> u8 {
        self.letters.get(i).copied().unwrap_or(0)
    }

    /// Returns `true` if the letters from `i` start with `s`.
    fn starts(&self, i: usize, s: &str) -> bool {
        self.letters
            .get(i..)
            .is_some_and(|rest| rest.starts_with(s.as_bytes()))
    }

    /// Magic e: the vowel at `i`, one consonant, and a final `e` (or `-es`,
    /// `-ed`). The consonants `r`, `w` and `x` do not count.
    fn magic_e(&self, i: usize) -> bool {
        let n = self.len();
        is_c(self.at(i + 1))
            && self.at(i + 2) == b'e'
            && (i + 3 == n || (i + 4 == n && matches!(self.at(i + 3), b's' | b'd')))
            && !matches!(self.at(i + 1), b'r' | b'w' | b'x')
    }

    /// Returns `true` if the vowel at `i` is followed by an `r` and then
    /// not by a vowel letter.
    fn before_r(&self, i: usize) -> bool {
        self.at(i + 1) == b'r' && !is_v(self.at(i + 2))
    }

    /// Returns the rule that matches at letter `i`. `i` is less than
    /// [`Self::len`]. `first_syllable` is `true` until a vowel sound was
    /// made.
    fn rule(&self, i: usize, first_syllable: bool) -> Rule {
        self.vowel_digraph(i)
            .or_else(|| self.r_coloured_vowel(i, first_syllable))
            .or_else(|| self.vowel_ending(i))
            .or_else(|| self.single_vowel(i, first_syllable))
            .or_else(|| self.consonant_cluster(i))
            .unwrap_or_else(|| self.single_consonant(i))
    }

    /// Multi-letter vowel spellings, such as `eigh`, `ee`, `ou` and `ai`.
    ///
    /// The spellings `ey`, `ow` and `ie` depend on the position in the word.
    /// All others come from [`VOWEL_DIGRAPHS`].
    fn vowel_digraph(&self, i: usize) -> Option<Rule> {
        use Phoneme as P;

        let n = self.len();
        let rule: Rule = if self.starts(i, "ey") {
            (if i + 2 == n { &[P::Iy] } else { &[P::Ey] }, 2)
        } else if self.starts(i, "ow") {
            (if i + 2 == n { &[P::Ow] } else { &[P::Aw] }, 2)
        } else if self.starts(i, "ie") {
            (if n <= 3 { &[P::Ay] } else { &[P::Iy] }, 2)
        } else {
            return self.table_rule(i, VOWEL_DIGRAPHS);
        };

        Some(rule)
    }

    /// Returns the first entry of `table` whose spelling starts at letter
    /// `i`, or `None` if no entry matches.
    fn table_rule(&self, i: usize, table: &[(&str, &'static [Phoneme])]) -> Option<Rule> {
        table
            .iter()
            .find(|(spelling, _)| self.starts(i, spelling))
            .map(|&(spelling, phonemes)| (phonemes, spelling.len()))
    }

    /// R-coloured vowels: a vowel before `r` and a consonant or the end.
    ///
    /// In the first syllable, `ar` and `or` keep the vowel and the `r`.
    /// Elsewhere all of them reduce to `ER`.
    fn r_coloured_vowel(&self, i: usize, first_syllable: bool) -> Option<Rule> {
        use Phoneme as P;

        if !self.before_r(i) {
            return None;
        }

        let rule: Rule = match self.at(i) {
            b'a' if first_syllable => (&[P::Aa, P::R], 2),
            b'o' if first_syllable => (&[P::Ao, P::R], 2),
            b'a' | b'e' | b'i' | b'o' | b'u' => (&[P::Er], 2),
            _ => return None,
        };

        Some(rule)
    }

    /// Vowels at the end of a word: magic e, a silent final `e`, and the
    /// endings `-es` and `-ed`.
    fn vowel_ending(&self, i: usize) -> Option<Rule> {
        use Phoneme as P;

        let n = self.len();
        let c = self.at(i);
        let next = self.at(i + 1);
        let rule: Rule = match c {
            b'a' | b'e' | b'i' | b'o' | b'u' if self.magic_e(i) => (
                match c {
                    b'a' => &[P::Ey],
                    b'e' => &[P::Iy],
                    b'i' => &[P::Ay],
                    b'o' => &[P::Ow],
                    _ => &[P::Uw],
                },
                1,
            ),
            b'e' if i + 1 == n && n > 2 => (&[], 1),
            b'e' if i + 2 == n
                && next == b's'
                && n > 3
                && !matches!(self.at(i - 1), b's' | b'z' | b'x' | b'h') =>
            {
                (&[P::Z], 2)
            }
            b'e' if i + 2 == n && next == b'd' && n > 3 => (
                if matches!(self.at(i - 1), b't' | b'd') {
                    &[P::Ih, P::D]
                } else {
                    &[P::D]
                },
                2,
            ),
            _ => return None,
        };

        Some(rule)
    }

    /// Single vowel letters. Unstressed vowels after the first syllable
    /// reduce to schwa. `y` is a consonant at the start of a word.
    fn single_vowel(&self, i: usize, first_syllable: bool) -> Option<Rule> {
        use Phoneme as P;

        let n = self.len();
        let rule: Rule = match self.at(i) {
            b'a' => (if first_syllable { &[P::Ae] } else { &[P::Ax] }, 1),
            b'e' => (
                if first_syllable || i + 1 == n {
                    &[P::Eh]
                } else {
                    &[P::Ax]
                },
                1,
            ),
            b'o' => (
                if i + 1 == n {
                    &[P::Ow]
                } else if first_syllable {
                    &[P::Aa]
                } else {
                    &[P::Ax]
                },
                1,
            ),
            b'u' => (if first_syllable { &[P::Ah] } else { &[P::Ax] }, 1),
            b'y' if i == 0 => (&[P::Y], 1),
            b'y' if i + 1 == n => (if n <= 3 { &[P::Ay] } else { &[P::Iy] }, 1),
            b'i' | b'y' => (&[P::Ih], 1),
            _ => return None,
        };

        Some(rule)
    }

    /// Consonant clusters, such as `tion`, `th`, `ck`, `ng` and silent
    /// letters in `kn`, `wr` and final `mb`.
    fn consonant_cluster(&self, i: usize) -> Option<Rule> {
        self.voiced_cluster(i)
            .or_else(|| self.silent_letter_cluster(i))
            .or_else(|| self.table_rule(i, CONSONANT_CLUSTERS))
    }

    /// Clusters whose sound depends on the letters around them: `sion`,
    /// `th`, `ng` and a final `le`.
    fn voiced_cluster(&self, i: usize) -> Option<Rule> {
        use Phoneme as P;

        let n = self.len();
        let rule: Rule = if self.starts(i, "sion") {
            if is_v(self.at(i.wrapping_sub(1))) {
                (&[P::Zh, P::Ax, P::N], 4)
            } else {
                (&[P::Sh, P::Ax, P::N], 4)
            }
        } else if self.starts(i, "th") {
            (if i == 0 && n <= 4 { &[P::Dh] } else { &[P::Th] }, 2)
        } else if self.starts(i, "ng") && !is_v(self.at(i + 2)) {
            (&[P::Ng], 2)
        } else if self.starts(i, "le") && i + 2 == n && n > 3 && is_c(self.at(i - 1)) {
            (&[P::Ax, P::L], 2)
        } else {
            return None;
        };

        Some(rule)
    }

    /// Clusters with a silent letter: `gh`, and `kn`, `wr` at the start or
    /// `mb` at the end of the word.
    fn silent_letter_cluster(&self, i: usize) -> Option<Rule> {
        use Phoneme as P;

        let rule: Rule = if self.starts(i, "gh") {
            (if i == 0 { &[P::G] } else { &[] }, 2)
        } else if self.starts(i, "kn") && i == 0 {
            (&[P::N], 2)
        } else if self.starts(i, "wr") && i == 0 {
            (&[P::R], 2)
        } else if self.starts(i, "mb") && i + 2 == self.len() {
            (&[P::M], 2)
        } else {
            return None;
        };

        Some(rule)
    }

    /// Single consonant letters, with soft `c` and `g`, voiced `s`, and
    /// silent `h`. Other letters make no sound.
    fn single_consonant(&self, i: usize) -> Rule {
        use Phoneme as P;

        let next = self.at(i + 1);
        match self.at(i) {
            b'c' => (
                if matches!(next, b'e' | b'i' | b'y') {
                    &[P::S]
                } else {
                    &[P::K]
                },
                1,
            ),
            b'g' => (if self.soft_g(i) { &[P::Jh] } else { &[P::G] }, 1),
            b'h' => (if is_v(next) { &[P::Hh] } else { &[] }, 1),
            b's' => (if self.voiced_s(i) { &[P::Z] } else { &[P::S] }, 1),
            b'x' => (if i == 0 { &[P::Z] } else { &[P::K, P::S] }, 1),
            b'b' => (&[P::B], 1),
            b'd' => (&[P::D], 1),
            b'f' => (&[P::F], 1),
            b'j' => (&[P::Jh], 1),
            b'k' | b'q' => (&[P::K], 1),
            b'l' => (&[P::L], 1),
            b'm' => (&[P::M], 1),
            b'n' => (&[P::N], 1),
            b'p' => (&[P::P], 1),
            b'r' => (&[P::R], 1),
            b't' => (&[P::T], 1),
            b'v' => (&[P::V], 1),
            b'w' => (&[P::W], 1),
            b'z' => (&[P::Z], 1),
            _ => (&[], 1),
        }
    }

    /// Returns `true` if the `g` at `i` sounds as `JH`: before `y`, in a
    /// final `ge`, or in a magic-e `ge` such as "page".
    fn soft_g(&self, i: usize) -> bool {
        let next = self.at(i + 1);
        matches!(next, b'y')
            || (next == b'e' && i + 2 == self.len())
            || self.starts(i, "ge") && i > 0 && self.magic_e(i - 1)
    }

    /// Returns `true` if the `s` at `i` sounds as `Z`.
    ///
    /// This applies to a final `s` after a voiced letter other than `s`, and
    /// to an `s` between two vowel letters (but not before `y`).
    fn voiced_s(&self, i: usize) -> bool {
        let next = self.at(i + 1);
        let final_after_voiced = i > 0
            && i + 1 == self.len()
            && is_voiced_letter(self.at(i - 1))
            && self.at(i - 1) != b's';
        let between_vowels = i > 0 && is_v(self.at(i - 1)) && is_v(next) && next != b'y';

        final_after_voiced || between_vowels
    }
}

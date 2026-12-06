//! Text to tokens: splits text into words, numbers, `[ARPAbet]` spans and
//! punctuation, and turns each one into [`Token`]s.

use super::dictionary::{FUNCTION_WORDS, lookup};
use super::numbers::{digit_words, number_words};
use super::spelling::letter_to_sound;
use super::{Break, Token, is_vowel};
use crate::phoneme::Phoneme;
use alloc::string::String;
use alloc::vec::Vec;
use core::iter::Peekable;
use core::str::Chars;

/// Convert English text (with optional `[ARPAbet]` spans) to tokens.
#[must_use]
pub fn phonemize(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '[' => {
                flush_word(&mut word, &mut out);
                push_arpabet(&read_arpabet_span(&mut chars), &mut out);
            }
            c if c.is_alphabetic() || c == '\'' => {
                word.extend(c.to_lowercase());
            }
            c if c.is_ascii_digit() => {
                flush_word(&mut word, &mut out);
                let (whole, fraction) = read_number(c, &mut chars);
                push_number(&whole, &fraction, &mut out);
            }
            _ => {
                flush_word(&mut word, &mut out);
                if let Some(b) = punctuation_break(c) {
                    push_break(b, &mut out);
                }
            }
        }
    }

    flush_word(&mut word, &mut out);
    if matches!(out.last(), Some(Token::WordBreak)) {
        out.pop();
    }

    out
}

/// Pushes the collected `word` to `out` and clears it. An empty word
/// adds nothing.
fn flush_word(word: &mut String, out: &mut Vec<Token>) {
    if !word.is_empty() {
        push_word(word, out);
        word.clear();
    }
}

/// Reads the characters after a `[` up to the closing `]`.
///
/// The `]` is consumed but not returned. If the text has no `]`, the span
/// runs to the end of the text.
fn read_arpabet_span(chars: &mut impl Iterator<Item = char>) -> String {
    let mut span = String::new();
    for c in chars.by_ref() {
        if c == ']' {
            break;
        }

        span.push(c);
    }

    span
}

/// Reads a number that starts with the digit `first`.
///
/// Returns the digits of the whole part and the digits after a decimal
/// point. The second string is empty if the number has no decimal point.
///
/// A `,` with exactly three digits after it is a thousands separator: the
/// function removes it, so `"1,000"` gives `"1000"`. A `.` with a digit
/// after it is a decimal point. The function stops at the first other
/// character and leaves that character in `chars`.
fn read_number(first: char, chars: &mut Peekable<Chars<'_>>) -> (String, String) {
    let mut whole = String::from(first);
    take_digits(chars, &mut whole);
    while is_thousands_separator(chars) {
        chars.next();
        take_digits(chars, &mut whole);
    }

    let mut fraction = String::new();
    if is_decimal_point(chars) {
        chars.next();
        take_digits(chars, &mut fraction);
    }

    (whole, fraction)
}

/// Moves the ASCII digits at the start of `chars` to `out`.
fn take_digits(chars: &mut Peekable<Chars<'_>>, out: &mut String) {
    while let Some(d) = chars.next_if(char::is_ascii_digit) {
        out.push(d);
    }
}

/// Returns `true` if `chars` starts with a `,` and exactly three digits.
fn is_thousands_separator(chars: &Peekable<Chars<'_>>) -> bool {
    let mut ahead = chars.clone();
    ahead.next() == Some(',')
        && (0..3).all(|_| ahead.next().is_some_and(|c| c.is_ascii_digit()))
        && !ahead.next().is_some_and(|c| c.is_ascii_digit())
}

/// Returns `true` if `chars` starts with a `.` and a digit.
fn is_decimal_point(chars: &Peekable<Chars<'_>>) -> bool {
    let mut ahead = chars.clone();
    ahead.next() == Some('.') && ahead.next().is_some_and(|c| c.is_ascii_digit())
}

/// Pushes the spelled-out words of a number to `out`.
///
/// `whole` holds the digits before the decimal point. `fraction` holds the
/// digits after it, or is empty. The digits after the point are read one by
/// one: `"3"` and `"14"` give "three point one four".
fn push_number(whole: &str, fraction: &str, out: &mut Vec<Token>) {
    push_words(&number_words(whole), out);
    if !fraction.is_empty() {
        push_word("point", out);
        push_words(&digit_words(fraction), out);
    }
}

/// Pushes each space-separated word of `words` to `out`.
fn push_words(words: &str, out: &mut Vec<Token>) {
    for w in words.split(' ').filter(|w| !w.is_empty()) {
        push_word(w, out);
    }
}

/// Returns the phrase break that the punctuation character `c` makes, or
/// `None` if `c` makes no break.
fn punctuation_break(c: char) -> Option<Break> {
    match c {
        ',' | ';' | ':' | '—' | '–' => Some(Break::Comma),
        '.' | '\n' => Some(Break::Period),
        '?' => Some(Break::Question),
        '!' => Some(Break::Exclamation),
        _ => None,
    }
}

/// Pushes the phrase break `b` to `out`.
///
/// A break replaces a word break directly before it. A break directly after
/// another break is dropped, so runs like `"?!"` or `"..."` keep only the
/// first one. A break before the first word is dropped too.
fn push_break(b: Break, out: &mut Vec<Token>) {
    if !matches!(out.last(), None | Some(Token::Break(_))) {
        if matches!(out.last(), Some(Token::WordBreak)) {
            out.pop();
        }

        out.push(Token::Break(b));
    }
}

/// Pushes the phonemes of an `[ARPAbet]` span to `out`, then a word break.
///
/// The function ignores symbols that are not ARPAbet. A symbol with the
/// digit `1` gets stress. If no symbol has stress, the first vowel gets it.
/// A span without a valid symbol adds nothing.
fn push_arpabet(span: &str, out: &mut Vec<Token>) {
    let mut any = false;
    let mut stressed_seen = false;
    for sym in span.split_whitespace() {
        if let Some(p) = Phoneme::from_symbol(sym) {
            let stressed = sym.ends_with('1');
            stressed_seen |= stressed;
            out.push(Token::Phone {
                phoneme: p,
                stressed,
            });
            any = true;
        }
    }

    if any {
        if !stressed_seen {
            stress_first_vowel(out);
        }

        out.push(Token::WordBreak);
    }
}

/// Pushes the phonemes of one lower-case `word` to `out`, then a word break.
///
/// The dictionary has priority over the spelling rules. The first vowel
/// gets stress, except in function words. Apostrophes at the ends of the
/// word are removed. A word without phonemes adds nothing, not even a word
/// break.
fn push_word(word: &str, out: &mut Vec<Token>) {
    let word = word.trim_matches('\'');
    if word.is_empty() {
        return;
    }

    let start = out.len();
    let (phones, function_word) = match lookup(word) {
        Some(p) => (parse_arpabet(p), FUNCTION_WORDS.contains(&word)),
        None => (letter_to_sound(word), false),
    };
    if phones.is_empty() {
        return;
    }

    for p in phones {
        out.push(Token::Phone {
            phoneme: p,
            stressed: false,
        });
    }

    if !function_word {
        stress_first_vowel(&mut out[start..]);
    }

    out.push(Token::WordBreak);
}

/// Marks the first vowel of the last word in `tokens` as stressed.
///
/// The last word starts after the last token that is not a phone.
fn stress_first_vowel(tokens: &mut [Token]) {
    // Within the current word: walk back to the last break.
    let start = tokens
        .iter()
        .rposition(|t| !matches!(t, Token::Phone { .. }))
        .map_or(0, |i| i + 1);
    for t in &mut tokens[start..] {
        if let Token::Phone { phoneme, stressed } = t
            && is_vowel(*phoneme)
        {
            *stressed = true;
            return;
        }
    }
}

/// Parses a dictionary entry of space-separated ARPAbet symbols. Unknown
/// symbols are skipped.
fn parse_arpabet(s: &str) -> Vec<Phoneme> {
    s.split_whitespace()
        .filter_map(Phoneme::from_symbol)
        .collect()
}

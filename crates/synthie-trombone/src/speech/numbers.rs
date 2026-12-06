//! Numbers to words: spells out a run of digits in English.

use alloc::string::String;

/// English words for 0 to 19, indexed by value.
const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];

/// English words for the tens, indexed by the tens digit. Indices 0 and 1
/// are empty because [`ONES`] covers 0 to 19.
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// Spells out the ASCII digit string `digits` as space-separated words.
///
/// A number with at most 9 digits and no leading zero is read as a value:
/// `"42"` gives `"forty two "`. Other digit strings, such as `"007"`, are
/// read digit by digit. The result can end with a space.
pub(super) fn number_words(digits: &str) -> String {
    let mut out = String::new();
    match digits.parse::<usize>() {
        Ok(n) if digits.len() <= 9 && !(digits.len() > 1 && digits.starts_with('0')) => {
            spell_value(n, &mut out);
        }
        _ => {
            // Too long, or a code like "007": read digit by digit.
            spell_digits(digits, &mut out);
        }
    }

    out
}

/// Spells out the ASCII digit string `digits` one word per digit.
///
/// `"14"` gives `"one four "`. The result can end with a space.
pub(super) fn digit_words(digits: &str) -> String {
    let mut out = String::new();
    spell_digits(digits, &mut out);

    out
}

/// Appends the words for `n` to `out`. `n` is less than 10^9.
fn spell_value(n: usize, out: &mut String) {
    let (m, rest) = (n / 1_000_000, n % 1_000_000);
    let (k, r) = (rest / 1000, rest % 1000);
    if m > 0 {
        below_thousand(m, out);
        out.push_str("million ");
    }

    if k > 0 {
        below_thousand(k, out);
        out.push_str("thousand ");
    }

    if r > 0 || n == 0 {
        below_thousand(r, out);
    }
}

/// Appends one word per digit of the ASCII digit string `digits` to `out`.
fn spell_digits(digits: &str, out: &mut String) {
    for d in digits.bytes() {
        out.push_str(ONES[usize::from(d - b'0')]);
        out.push(' ');
    }
}

/// Appends the words for `n` to `out`. `n` is less than 1000.
///
/// Zero gives `"zero"`. Other multiples of 100 give no words for the
/// remainder.
fn below_thousand(n: usize, out: &mut String) {
    if n >= 100 {
        out.push_str(ONES[n / 100]);
        out.push_str(" hundred ");
    }

    let r = n % 100;
    if r >= 20 {
        out.push_str(TENS[r / 10]);
        out.push(' ');
        if !r.is_multiple_of(10) {
            out.push_str(ONES[r % 10]);
            out.push(' ');
        }
    } else if r > 0 || n == 0 {
        out.push_str(ONES[r]);
        out.push(' ');
    }
}

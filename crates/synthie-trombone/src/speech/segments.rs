//! Tokens to timed segments: timing, coarticulation and intonation.
//!
//! [`compile`] runs these phases in order:
//!
//! 1. [`draft_phrases`] expands the tokens into drafts and shapes the pitch
//!    contour of each phrase.
//! 2. [`lengthen_phrase_ends`] makes the last vowel of each phrase longer.
//! 3. [`coarticulate`] gives each consonant a tongue body.
//! 4. [`to_segments`] links the pitch of the segments.
//! 5. [`trim_final_pause`] shortens a pause at the end.

use super::{Break, Prosody, Segment, Token, Utterance, is_vowel};
use crate::phoneme::{Articulation, Manner, Phoneme};
use alloc::vec::Vec;

/// Base durations in seconds at rate 1.
fn base_duration(p: Phoneme, stressed: bool) -> f32 {
    let d = match p.manner() {
        Manner::Vowel => 0.085,
        Manner::Diphthong => 0.15,
        Manner::Stop | Manner::Affricate | Manner::Aspirate => 0.06,
        Manner::Nasal => 0.065,
        Manner::Fricative => {
            if p.is_voiced() {
                0.07
            } else {
                0.1
            }
        }
        Manner::Approximant => 0.055,
        Manner::Pause => 0.1,
    };
    if stressed && is_vowel(p) { d * 1.5 } else { d }
}

/// A segment under construction, before the pitch contour is final.
#[derive(Clone, Copy)]
struct Draft {
    /// The phoneme this draft realises.
    phoneme: Phoneme,
    /// Tract target. The tongue can be `None` until [`coarticulate`] runs.
    articulation: Articulation,
    /// Length in seconds.
    duration: f32,
    /// Whether the vocal folds vibrate.
    voiced: bool,
    /// Glottal tenseness override. `None` uses the tenseness of the
    /// [`Prosody`].
    tenseness: Option<f32>,
    /// Relative pitch target at the end of the segment (1.0 = baseline).
    accent: f32,
    /// Whether the phoneme is a vowel or a diphthong.
    vowel: bool,
}

/// Compiles `tokens` into an [`Utterance`] with the voice of `prosody`.
///
/// The function clamps the prosody values to safe ranges: the rate to
/// 0.2 to 5, the expressiveness to 0 to 2, and the tenseness and nasality to
/// 0 to 1.
pub(super) fn compile(tokens: &[Token], prosody: &Prosody) -> Utterance {
    let rate = prosody.rate.clamp(0.2, 5.0);
    let expr = prosody.expressiveness.clamp(0.0, 2.0);
    let tense = prosody.tenseness.clamp(0.0, 1.0);
    let nasality = prosody.nasality.clamp(0.0, 1.0);

    let mut drafts = draft_phrases(tokens, rate, expr);
    lengthen_phrase_ends(&mut drafts);
    coarticulate(&mut drafts);
    let mut segments = to_segments(drafts, prosody.pitch, tense, nasality);
    trim_final_pause(&mut segments);

    Utterance { segments }
}

/// Expands `tokens` into drafts at the speaking `rate`.
///
/// The function splits the drafts into phrases at breaks. Each phrase gets
/// its own pitch contour from [`shape_phrase`], and each break adds a pause.
/// The last phrase ends like a statement.
fn draft_phrases(tokens: &[Token], rate: f32, expr: f32) -> Vec<Draft> {
    // Split into phrases at breaks; each phrase gets its own contour.
    let mut drafts: Vec<Draft> = Vec::new();
    let mut phrase_start = 0;

    for (i, token) in tokens.iter().enumerate() {
        match *token {
            Token::Phone { phoneme, stressed } => {
                let before_vowel = next_phone_is_open(&tokens[i + 1..]);
                expand(phoneme, stressed, before_vowel, rate, &mut drafts);
            }
            Token::WordBreak => {}
            Token::Break(b) => {
                shape_phrase(&mut drafts[phrase_start..], Some(b), expr);
                let pause = match b {
                    Break::Comma => 0.18,
                    _ => 0.38,
                } / rate;
                drafts.push(silence(pause));
                phrase_start = drafts.len();
            }
        }
    }

    shape_phrase(&mut drafts[phrase_start..], Some(Break::Period), expr);

    drafts
}

/// Returns `true` if the next phone in `rest` is a vowel or an
/// approximant. Breaks between them do not count.
fn next_phone_is_open(rest: &[Token]) -> bool {
    rest.iter()
        .find_map(|t| match t {
            Token::Phone { phoneme, .. } => Some(*phoneme),
            _ => None,
        })
        .is_some_and(|p| is_vowel(p) || p.manner() == Manner::Approximant)
}

/// Lengthens the last syllable of each phrase: the last vowel before each
/// pause gets 1.4 times its duration.
///
/// Only a vowel between the pause and the pause before it counts. Thus a
/// phrase without a vowel lengthens nothing, and each vowel is lengthened at
/// most once. The function makes one pass over `drafts`.
fn lengthen_phrase_ends(drafts: &mut [Draft]) {
    let mut last_vowel = None;
    for k in 0..drafts.len() {
        if drafts[k].vowel {
            last_vowel = Some(k);
        } else if drafts[k].phoneme == Phoneme::Sil
            && let Some(v) = last_vowel.take()
        {
            drafts[v].duration *= 1.4;
        }
    }
}

/// Coarticulation: consonants borrow the tongue of the next vowel (or the
/// previous one at the end of an utterance).
///
/// After this function, every draft has a tongue body. Drafts without any
/// vowel get the tongue of `AX`.
fn coarticulate(drafts: &mut [Draft]) {
    let mut next_tongue = None;
    for d in drafts.iter_mut().rev() {
        if d.vowel {
            next_tongue = d.articulation.tongue;
        } else if d.articulation.tongue.is_none() {
            d.articulation.tongue = next_tongue;
        }
    }

    let mut prev_tongue = Phoneme::Ax.articulation().tongue;
    for d in drafts {
        match d.articulation.tongue {
            Some(t) => prev_tongue = Some(t),
            None => d.articulation.tongue = prev_tongue,
        }
    }
}

/// Turns the drafts into segments.
///
/// Each segment starts at the pitch where the last one ended. `pitch` is the
/// baseline in Hz. `tense` fills a missing tenseness. Vowels and
/// approximants get a velum opening of at least `nasality`.
fn to_segments(drafts: Vec<Draft>, pitch: f32, tense: f32, nasality: f32) -> Vec<Segment> {
    // Pitch: start each segment where the last ended.
    let mut segments = Vec::with_capacity(drafts.len() + 1);
    let mut last = pitch;
    for mut d in drafts {
        if d.vowel || d.phoneme.manner() == Manner::Approximant {
            d.articulation.velum = d.articulation.velum.max(nasality);
        }

        let target = pitch * d.accent;
        segments.push(Segment {
            phoneme: d.phoneme,
            articulation: d.articulation,
            duration: d.duration,
            pitch: (last, target),
            tenseness: d.tenseness.unwrap_or(tense),
            voiced: d.voiced,
        });
        last = target;
    }

    segments
}

/// Trims a trailing pause to a short release of 0.05 seconds.
fn trim_final_pause(segments: &mut [Segment]) {
    if let Some(s) = segments.last_mut()
        && s.phoneme == Phoneme::Sil
    {
        s.duration = 0.05;
    }
}

/// Returns a silent draft of `duration` seconds.
fn silence(duration: f32) -> Draft {
    Draft {
        phoneme: Phoneme::Sil,
        articulation: Phoneme::Sil.articulation(),
        duration,
        voiced: false,
        tenseness: None,
        accent: 1.0,
        vowel: false,
    }
}

/// Expands one phoneme into drafts and appends them to `out`.
///
/// - A diphthong becomes two drafts that glide from the first vowel to the
///   second.
/// - A voiceless stop before a vowel or approximant (`before_vowel`) gets
///   an aspiration draft after the burst.
/// - An affricate becomes a closure and a fricative.
///
/// `rate` divides all durations. The `accent` of the drafts is 1 for a
/// stressed phoneme and 0 for others. [`shape_phrase`] replaces it later.
fn expand(p: Phoneme, stressed: bool, before_vowel: bool, rate: f32, out: &mut Vec<Draft>) {
    let a = p.articulation();
    let dur = base_duration(p, stressed) / rate;
    let accent = if stressed { 1.0 } else { 0.0 };
    let draft = |phoneme: Phoneme, articulation: Articulation, duration: f32, voiced: bool| Draft {
        phoneme,
        articulation,
        duration,
        voiced,
        tenseness: articulation.tenseness,
        // Marks stress for `shape_phrase`; replaced by a pitch ratio there.
        accent,
        vowel: is_vowel(phoneme),
    };

    match p.manner() {
        Manner::Diphthong => {
            // Start on the diphthong's own shape (OW starts on /o/, not on
            // AO's more open "aw"), then glide to the second vowel.
            let (_, to) = p.glide().expect("diphthong");
            out.push(draft(p, a, dur * 0.55, true));
            let mut tail = draft(p, to.articulation(), dur * 0.45, true);
            tail.accent = 0.0;
            out.push(tail);
        }
        Manner::Stop => {
            out.push(draft(p, a, dur, a.voiced));
            if !a.voiced && before_vowel {
                // Aspiration after the burst: open tract, breathy folds.
                let mut asp = Phoneme::Hh.articulation();
                asp.tongue = a.tongue;
                out.push(draft(p, asp, 0.035 / rate, true));
            }
        }
        Manner::Affricate => {
            out.push(draft(p, a, dur * 0.6, a.voiced));
            let fric = if a.voiced { Phoneme::Zh } else { Phoneme::Sh };
            out.push(draft(p, fric.articulation(), dur, a.voiced));
        }
        _ => out.push(draft(p, a, dur, a.voiced)),
    }
}

/// Intonation for one phrase: gentle declination, accents on stressed
/// vowels, and a boundary tone.
///
/// The function replaces the stress mark in [`Draft::accent`] with a pitch
/// ratio. `brk` selects the boundary tone on the last vowel. `expr` scales
/// all pitch movements. A phrase with no duration stays as it is.
fn shape_phrase(drafts: &mut [Draft], brk: Option<Break>, expr: f32) {
    let total: f32 = drafts.iter().map(|d| d.duration).sum();
    if total <= 0.0 {
        return;
    }

    let last_vowel = drafts.iter().rposition(|d| d.vowel);
    let mut t = 0.0;
    for (k, d) in drafts.iter_mut().enumerate() {
        t += d.duration;
        let pos = t / total;
        let declination = 1.0 + expr * (0.12 - 0.22 * pos);
        let accent = if d.accent > 0.0 && d.vowel {
            1.0 + 0.18 * expr
        } else {
            1.0
        };
        let boundary = if Some(k) == last_vowel {
            boundary_tone(brk, expr)
        } else {
            1.0
        };
        d.accent = declination * accent * boundary;
    }

    // After a question rise, keep the remaining consonants up.
    if let (Some(v), Some(Break::Question)) = (last_vowel, brk) {
        let top = drafts[v].accent;
        for d in &mut drafts[v + 1..] {
            d.accent = top;
        }
    }
}

/// Returns the pitch ratio of the last vowel before the break `brk`.
///
/// A question rises, a period and an exclamation fall, and a comma rises a
/// little. `expr` scales the movement.
fn boundary_tone(brk: Option<Break>, expr: f32) -> f32 {
    match brk {
        Some(Break::Question) => 1.0 + 0.6 * expr,
        Some(Break::Period) => 1.0 - 0.18 * expr,
        Some(Break::Exclamation) => 1.0 - 0.25 * expr,
        Some(Break::Comma) => 1.0 + 0.08 * expr,
        None => 1.0,
    }
}

//! Singing: melody notes with syllables, compiled into a timed articulation
//! track that a [`Speaker`](crate::speech::Speaker) plays.
//!
//! Notes usually come from a MIDI file ([`melody`]), with lyrics from the
//! file's lyric events or from a separate syllable list
//! ([`with_syllables`]). [`compile`] then times every syllable like a
//! singer would: onset consonants start before the beat so the vowel lands on
//! it, the vowel holds the note's pitch, coda consonants close the note, and
//! notes without a syllable carry the previous vowel to a new pitch.

use crate::midi::Track;
use crate::phoneme::{Articulation, Manner, Phoneme};
use crate::preset::VoiceSettings;
use crate::speech::{Segment, Token, Utterance, is_vowel, phonemize};
use alloc::string::String;
use alloc::vec::Vec;

/// One melody note, optionally with the syllable sung on it.
#[derive(Clone, Debug, PartialEq)]
pub struct SungNote {
    /// Start in seconds.
    pub start: f64,
    /// Length in seconds.
    pub duration: f64,
    /// Pitch as a (fractional) MIDI note.
    pub key: f32,
    /// Syllable text as found in the lyrics (karaoke conventions: a trailing
    /// `-` continues the word, spaces and `/` `\` separate words). `None`, or
    /// a lone `-`, `_`, `+` or `~`, continues the previous vowel.
    pub syllable: Option<String>,
}

/// How to sing a score.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SingOptions {
    /// Semitones added to every note.
    pub transpose: f32,
    /// Tempo factor: `2.0` sings twice as fast.
    pub tempo: f32,
    /// Seconds of pitch slide into each new note; `0` jumps (the hard,
    /// auto-tuned style).
    pub portamento: f32,
    /// Silence before the first sound, in seconds.
    pub lead_in: f32,
}

impl Default for SingOptions {
    fn default() -> Self {
        Self {
            transpose: 0.0,
            tempo: 1.0,
            portamento: 0.0,
            lead_in: 0.25,
        }
    }
}

/// The melody of a MIDI track: one note at a time (the highest when notes
/// overlap), each with the lyric that starts with it.
#[must_use]
pub fn melody(track: &Track) -> Vec<SungNote> {
    melody_with(track, &MelodyOptions::default())
}

/// How to pull a melody out of a track that also holds accompaniment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MelodyOptions {
    /// Ignore notes below this MIDI key (accompaniment usually sits lower).
    pub min_key: Option<u8>,
}

/// [`melody`] with options. The melody is the "skyline": of notes starting
/// together the highest wins, and a note that starts underneath a higher
/// note still sounding is accompaniment, not melody.
#[must_use]
pub fn melody_with(track: &Track, options: &MelodyOptions) -> Vec<SungNote> {
    let mut notes: Vec<SungNote> = Vec::new();
    for n in &track.notes {
        if options.min_key.is_some_and(|k| n.key < k) {
            continue;
        }
        if let Some(last) = notes.last_mut() {
            if (n.start - last.start).abs() < 1e-4 {
                // Same onset: keep the higher note (the melody in a chord).
                continue;
            }
            let still_sounding = n.start < last.start + last.duration - 1e-4;
            if still_sounding && f32::from(n.key) < last.key {
                // Starts under a higher, held note: accompaniment.
                continue;
            }
            // Monophonic: a new note ends the previous one.
            last.duration = last.duration.min(n.start - last.start);
        }
        notes.push(SungNote {
            start: n.start,
            duration: n.duration,
            key: f32::from(n.key),
            syllable: None,
        });
    }

    for lyric in track.sung_text() {
        if let Some(i) = lyric_note(&notes, lyric.time) {
            let s = notes[i].syllable.get_or_insert_with(String::new);
            s.push_str(&lyric.text);
        }
    }

    notes
}

/// Returns the index of the note that a lyric at `time` seconds belongs to.
///
/// That is the note that starts closest to `time`, if it starts within
/// 60 ms of it. Of two notes at the same distance, the earlier one wins.
/// Otherwise it is the note that sounds at `time`. If no note sounds at
/// `time`, returns `None`.
///
/// `notes` must be sorted by start, and each note must end before the next
/// one starts. [`melody_with`] makes notes like that. The function runs in
/// O(log n).
fn lyric_note(notes: &[SungNote], time: f64) -> Option<usize> {
    let distance = |i: usize| (notes[i].start - time).abs();
    let after = notes.partition_point(|n| n.start < time);
    let nearest = match (after.checked_sub(1), after < notes.len()) {
        (Some(before), true) if distance(after) < distance(before) => after,
        (Some(before), _) => before,
        (None, true) => after,
        (None, false) => return None,
    };
    if distance(nearest) <= 0.06 {
        return Some(nearest);
    }

    let sounding = notes.partition_point(|n| n.start <= time).checked_sub(1)?;
    let n = &notes[sounding];

    (time < n.start + n.duration).then_some(sounding)
}

/// Sing a lyrics text line by line, one line per phrase of `notes`.
///
/// Each line takes notes from where its phrase starts, one syllable per
/// note; the notes after its last syllable stay silent until the next line.
/// A line starts at the first note after a gap of at least `gap` seconds
/// following the previous line, or, if it begins with `@<seconds>`, at the
/// first note from that time on. Within a line, `*` skips a note (it stays
/// silent) and `_` holds the previous vowel over one more note; words split
/// as in [`split_syllables`].
///
/// Returns only the notes that are sung.
#[must_use]
pub fn align_lines(notes: &[SungNote], lyrics: &str, gap: f64) -> Vec<SungNote> {
    let mut out = Vec::new();
    // Index of the next unused note, and the end of the last sung one.
    let mut next = 0usize;
    let mut last_end: Option<f64> = None;
    for line in lyrics.lines() {
        let mut line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut anchor = None;
        if let Some(rest) = line.strip_prefix('@') {
            let (time, words) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            anchor = time.parse::<f64>().ok();
            line = words.trim();
        }
        // Where this phrase starts: at its anchor; else at the first pause
        // of at least `gap` within a few seconds of the previous line (fills
        // in between stay silent); else right after the previous line.
        let start = if let Some(t) = anchor {
            notes.iter().position(|n| n.start >= t - 0.05)
        } else if let Some(end) = last_end {
            (next..notes.len())
                .take_while(|&j| notes[j].start < end + 6.0)
                .find(|&j| {
                    let before = if j == 0 {
                        end
                    } else {
                        notes[j - 1].start + notes[j - 1].duration
                    };
                    notes[j].start - before.max(end) >= gap
                })
                .or(Some(next))
        } else {
            Some(next)
        };
        let Some(mut j) = start else { break };
        for syllable in split_syllables(line) {
            let Some(note) = notes.get(j) else { break };
            j += 1;
            if syllable.trim() == "*" {
                continue;
            }
            last_end = Some(note.start + note.duration);
            out.push(SungNote {
                syllable: Some(syllable),
                ..note.clone()
            });
        }
        next = j;
    }
    out
}

/// Put `syllables` on the notes in order, one per note; extra notes become
/// melisma, extra syllables are dropped.
#[must_use]
pub fn with_syllables(mut notes: Vec<SungNote>, syllables: &[String]) -> Vec<SungNote> {
    for (note, syl) in notes.iter_mut().zip(syllables) {
        note.syllable = Some(syl.clone());
    }
    notes
}

/// Split lyrics text into syllables, one per note: whitespace separates
/// words, `-` splits a word into syllables (`ba-na-na`), and a lone `_` holds
/// the previous vowel over one more note. A word without hyphens takes one
/// note per vowel sound, as the phonemizer hears it.
#[must_use]
pub fn split_syllables(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.split_whitespace() {
        if word == "_" || word == "*" {
            out.push(String::from(word));
            continue;
        }
        let split;
        let parts: Vec<&str> = if word.contains('-') {
            word.split('-').collect()
        } else {
            split = auto_split(word);
            split.iter().map(String::as_str).collect()
        };
        for (k, part) in parts.iter().enumerate() {
            if k + 1 < parts.len() {
                out.push(alloc::format!("{part}-"));
            } else {
                out.push(alloc::format!("{part} "));
            }
        }
    }
    out
}

/// Split a word into as many pieces as it has vowel sounds. Only the count
/// matters: the pieces are joined again before the word is phonemized.
fn auto_split(word: &str) -> Vec<String> {
    let nuclei = phonemize(word)
        .iter()
        .filter(|t| matches!(t, Token::Phone { phoneme, .. } if is_vowel(*phoneme)))
        .count()
        .max(1);
    let chars: Vec<char> = word.chars().collect();
    let k = nuclei.min(chars.len().max(1));
    (0..k)
        .map(|i| {
            chars[i * chars.len() / k..(i + 1) * chars.len() / k]
                .iter()
                .collect()
        })
        .collect()
}

/// Returns `true` if the syllable `s` continues the previous vowel.
///
/// That is the case for no syllable, and for a syllable that is empty or a
/// lone `-`, `_`, `+` or `~` after word separators are removed.
fn is_melisma(s: Option<&str>) -> bool {
    match s {
        None => true,
        Some(s) => {
            let t = s.trim_matches(|c: char| c.is_whitespace() || c == '/' || c == '\\');
            t.is_empty() || matches!(t, "-" | "_" | "+" | "~")
        }
    }
}

/// A sung syllable: consonants before the vowel, the vowel(s), consonants
/// after, sung over one or more notes.
#[derive(Debug, Default)]
struct Syllable {
    /// Consonants before the vowel, in order.
    onset: Vec<Phoneme>,
    /// The vowels. Empty only for a word without a voiced sound.
    nucleus: Vec<Phoneme>,
    /// Consonants after the vowel, in order.
    coda: Vec<Phoneme>,
    /// (start, duration, key) per note, the first carrying the syllable.
    notes: Vec<(f64, f64, f32)>,
}

/// One sung syllable of a word, before phonemization.
struct WordPart {
    /// Index of the note that carries the syllable.
    note: usize,
    /// The syllable letters, without word separators and hyphens.
    letters: String,
    /// Indices of the melisma notes that hold this syllable.
    melisma: Vec<usize>,
}

/// Group notes into words and syllables, and give every syllable its
/// phonemes.
fn syllables(notes: &[SungNote]) -> Vec<Syllable> {
    words(notes)
        .iter()
        .flat_map(|word| word_syllables(word, notes))
        .collect()
}

/// Groups the notes into words of syllables.
///
/// Melisma notes attach to the syllable before them. Melisma notes before
/// the first syllable are dropped.
fn words(notes: &[SungNote]) -> Vec<Vec<WordPart>> {
    // Karaoke files mark word ends with spaces; others with hyphens only.
    let spaced = notes
        .iter()
        .filter_map(|n| n.syllable.as_deref())
        .any(|s| s.starts_with(' ') || s.ends_with(' '));

    // Words: runs of (note index, syllable text), melisma notes attached
    // to the syllable before them.
    let mut words: Vec<Vec<WordPart>> = Vec::new();
    let mut continues = false;
    for (i, n) in notes.iter().enumerate() {
        let syl = n.syllable.as_deref();
        if is_melisma(syl) {
            if let Some(last) = words.last_mut().and_then(|w| w.last_mut()) {
                last.melisma.push(i);
            }

            continue;
        }

        let raw = syl.unwrap_or_default();
        let starts_word = raw.starts_with(is_word_separator);
        if words.is_empty() || !continues || (spaced && starts_word) {
            words.push(Vec::new());
        }

        let trimmed = raw.trim_matches(is_word_separator);
        continues = continues_word(raw, trimmed, spaced);
        let letters = String::from(trimmed.trim_end_matches('-'));
        words.last_mut().expect("pushed above").push(WordPart {
            note: i,
            letters,
            melisma: Vec::new(),
        });
    }

    words
}

/// Returns `true` for characters that separate words in lyrics: whitespace,
/// `/` and `\`.
fn is_word_separator(c: char) -> bool {
    c.is_whitespace() || c == '/' || c == '\\'
}

/// Returns `true` if the word goes on after the syllable `raw`.
///
/// `trimmed` is `raw` without word separators at the two ends. If `spaced`
/// is `true`, trailing whitespace or a sentence mark ends the word.
/// Otherwise, only a trailing `-` continues the word.
fn continues_word(raw: &str, trimmed: &str, spaced: bool) -> bool {
    if spaced {
        !raw.ends_with(char::is_whitespace) && !trimmed.ends_with(['.', ',', '!', '?'])
    } else {
        trimmed.ends_with('-')
    }
}

/// Phonemizes one word and gives each sung syllable its phonemes and notes.
///
/// Returns one [`Syllable`] per part of `word`.
fn word_syllables(word: &[WordPart], notes: &[SungNote]) -> Vec<Syllable> {
    let text: String = word.iter().map(|part| part.letters.as_str()).collect();
    let phones: Vec<Phoneme> = phonemize(&text)
        .into_iter()
        .filter_map(|t| match t {
            Token::Phone { phoneme, .. } => Some(phoneme),
            _ => None,
        })
        .collect();
    let mut sylls = assign_phonemes(&phones, word.len());

    for (s, part) in sylls.iter_mut().zip(word) {
        for &n in core::iter::once(&part.note).chain(&part.melisma) {
            let note = &notes[n];
            s.notes.push((note.start, note.duration, note.key));
        }
    }

    sylls
}

/// Spreads the phonemes of one word over `k` syllables.
///
/// `k` is at least 1. The returned syllables have no notes yet.
fn assign_phonemes(phones: &[Phoneme], k: usize) -> Vec<Syllable> {
    let vowels: Vec<usize> = (0..phones.len()).filter(|&i| is_vowel(phones[i])).collect();
    let mut sylls: Vec<Syllable> = (0..k).map(|_| Syllable::default()).collect();

    if vowels.is_empty() {
        // "Hm", "mm": hum the last voiced sound.
        if let Some(&p) = phones.iter().rev().find(|p| p.is_voiced()) {
            sylls[0].nucleus.push(p);
        }
    } else {
        let owner = assign_vowels(&mut sylls, phones, &vowels);
        assign_consonants(&mut sylls, phones, &vowels, &owner);
    }

    sylls
}

/// Spreads the vowels over the syllables and returns the syllable index of
/// each vowel.
///
/// `vowels` holds the indices of the vowels in `phones`. It is not empty.
/// Syllables without a vowel of their own sustain the previous vowel.
fn assign_vowels(sylls: &mut [Syllable], phones: &[Phoneme], vowels: &[usize]) -> Vec<usize> {
    let k = sylls.len();

    // Nuclei per syllable: spread the vowels over the sung syllables.
    let v = vowels.len();
    let mut owner = alloc::vec![0usize; v];
    for (j, o) in owner.iter_mut().enumerate() {
        *o = (j * k / v).min(k - 1);
    }

    for (j, &vi) in vowels.iter().enumerate() {
        sylls[owner[j]].nucleus.push(phones[vi]);
    }

    // Syllables without a vowel of their own sustain the previous one.
    for s in 1..k {
        if sylls[s].nucleus.is_empty() {
            let prev = *sylls[s - 1].nucleus.last().expect("first has a vowel");
            sylls[s].nucleus.push(prev);
        }
    }

    owner
}

/// Gives the consonants of a word to the onsets and codas of its syllables.
///
/// `vowels` holds the indices of the vowels in `phones`. It is not empty.
/// `owner` holds the syllable index of each vowel.
fn assign_consonants(
    sylls: &mut [Syllable],
    phones: &[Phoneme],
    vowels: &[usize],
    owner: &[usize],
) {
    // Consonants: before the first vowel → onset of the first
    // syllable; after the last → coda of its owner; between two
    // vowels of different syllables: one consonant goes to the next
    // onset, a cluster leaves its first consonant behind.
    let v = vowels.len();
    sylls[owner[0]]
        .onset
        .extend(phones[..vowels[0]].iter().copied());
    for j in 0..v {
        let from = vowels[j] + 1;
        let to = vowels.get(j + 1).copied().unwrap_or(phones.len());
        let cons = &phones[from..to];
        if j + 1 == v || owner[j] == owner[j + 1] {
            sylls[owner[j]].coda.extend(cons.iter().copied());
        } else {
            let split = usize::from(cons.len() >= 2);
            sylls[owner[j]].coda.extend(cons[..split].iter().copied());
            sylls[owner[j + 1]]
                .onset
                .extend(cons[split..].iter().copied());
        }
    }
}

/// Typical length of a consonant in a sung syllable, in seconds.
fn consonant_length(p: Phoneme) -> f32 {
    match p.manner() {
        Manner::Stop => 0.045,
        Manner::Affricate => 0.08,
        Manner::Nasal => 0.065,
        Manner::Fricative => match p {
            Phoneme::S | Phoneme::Sh | Phoneme::Z | Phoneme::Zh => 0.09,
            _ => 0.07,
        },
        Manner::Approximant => 0.05,
        Manner::Aspirate => 0.055,
        _ => 0.06,
    }
}

/// A syllable's absolute timeline: onset start, vowel start (the beat),
/// coda start, end.
///
/// All times are in seconds on the tempo-scaled note time line.
struct Plan {
    /// Start of the first onset consonant.
    onset_start: f64,
    /// Start of the vowel: the start of the first note.
    beat: f64,
    /// Start of the first coda consonant.
    coda_start: f64,
    /// End of the syllable.
    end: f64,
}

/// Compile a melody into an articulation track sung with `voice`.
#[must_use]
pub fn compile(notes: &[SungNote], voice: &VoiceSettings, options: &SingOptions) -> Utterance {
    compile_timed(notes, voice, options).0
}

/// [`compile`], also returning where note time zero lands in the
/// utterance: a note starting at `t` seconds (before tempo scaling) begins
/// at `t / options.tempo + offset` seconds into the rendered audio. Use it to
/// play an accompaniment in step with the voice.
#[must_use]
pub fn compile_timed(
    notes: &[SungNote],
    voice: &VoiceSettings,
    options: &SingOptions,
) -> (Utterance, f64) {
    let sylls = syllables(&scale_notes(notes, options));
    if sylls.is_empty() {
        return (Utterance::default(), f64::from(options.lead_in));
    }

    let plans = plan(&sylls);
    let start = plans
        .iter()
        .map(|p| p.onset_start)
        .fold(f64::INFINITY, f64::min);
    let offset = f64::from(options.lead_in) - start;

    let mut writer = SegmentWriter {
        segments: Vec::new(),
        cursor: 0.0,
        last_hz: crate::midi_to_hz(sylls[0].notes[0].2),
        tense: voice.tenseness.clamp(0.0, 1.0),
        nasality: voice.nasality.clamp(0.0, 1.0),
    };
    for (s, p) in sylls.iter().zip(&plans) {
        writer.sing_syllable(s, p, offset, options.portamento);
    }

    // Let the last sound ring out briefly.
    writer.rest(writer.cursor + 0.15);

    (Utterance::from_segments(writer.segments), offset)
}

/// Applies the tempo factor and the transposition of `options` to `notes`.
///
/// The tempo factor is clamped to `0.1..=10`.
fn scale_notes(notes: &[SungNote], options: &SingOptions) -> Vec<SungNote> {
    let tempo = f64::from(options.tempo.clamp(0.1, 10.0));
    notes
        .iter()
        .map(|n| SungNote {
            start: n.start / tempo,
            duration: n.duration / tempo,
            key: n.key + options.transpose,
            syllable: n.syllable.clone(),
        })
        .collect()
}

/// Total typical length of the consonants `ps`, in seconds.
fn consonants_length(ps: &[Phoneme]) -> f64 {
    ps.iter().map(|&p| f64::from(consonant_length(p))).sum()
}

/// Makes the timeline of each syllable.
///
/// Onsets start before the beat, so that the vowel lands on it. A syllable
/// ends where the next onset starts. The coda takes at most 40 % of the
/// vowel time.
fn plan(sylls: &[Syllable]) -> Vec<Plan> {
    let mut plans: Vec<Plan> = sylls
        .iter()
        .map(|s| {
            let beat = s.notes[0].0;
            Plan {
                onset_start: beat - consonants_length(&s.onset),
                beat,
                coda_start: 0.0,
                end: s.notes.last().map_or(beat, |last| last.0 + last.1),
            }
        })
        .collect();

    for i in 0..plans.len() {
        // A syllable ends where the next one's onset begins.
        if let Some(next_onset) = plans.get(i + 1).map(|p| p.onset_start) {
            let next_beat = plans[i + 1].beat;
            plans[i].end = plans[i].end.min(next_onset.max(plans[i].beat));
            // Never let the next onset reach back past this vowel's middle.
            let floor = plans[i].beat + 0.5 * (plans[i].end - plans[i].beat).max(0.0);
            if plans[i + 1].onset_start < floor {
                plans[i + 1].onset_start = floor.min(next_beat);
            }
        }

        // Coda at the end, leaving the vowel at least 60 % of the note.
        let coda = consonants_length(&sylls[i].coda);
        let room = (plans[i].end - plans[i].beat) * 0.4;
        plans[i].coda_start = plans[i].end - coda.min(room.max(0.0));
    }

    plans
}

/// The articulation of `ph`, with the tongue position `tongue` if the
/// phoneme does not set one.
fn with_tongue(ph: Phoneme, tongue: Option<(f32, f32)>) -> Articulation {
    let mut a = ph.articulation();
    if a.tongue.is_none() {
        a.tongue = tongue;
    }

    a
}

/// Writes the segments of a sung utterance, one after the other.
struct SegmentWriter {
    /// The segments so far.
    segments: Vec<Segment>,
    /// End of the last segment, in seconds from the start of the utterance.
    cursor: f64,
    /// Pitch of the last sung note, in Hz.
    last_hz: f32,
    /// Default glottal tenseness, from 0 to 1.
    tense: f32,
    /// Minimum velum openness of vowels and approximants, from 0 to 1.
    nasality: f32,
}

impl SegmentWriter {
    /// Adds a segment from the cursor to `until` and moves the cursor there.
    ///
    /// If the segment is 0.5 ms or shorter, it is dropped and the cursor
    /// does not move.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "Segment lengths are a few seconds. f32 precision is enough for them."
    )]
    fn push(
        &mut self,
        until: f64,
        phoneme: Phoneme,
        articulation: Articulation,
        voiced: bool,
        pitch: (f32, f32),
    ) {
        let duration = (until - self.cursor) as f32;
        if duration <= 0.0005 {
            return;
        }

        let mut articulation = articulation;
        if is_vowel(phoneme) || phoneme.manner() == Manner::Approximant {
            articulation.velum = articulation.velum.max(self.nasality);
        }

        self.segments.push(Segment {
            phoneme,
            articulation,
            duration,
            pitch,
            tenseness: articulation.tenseness.unwrap_or(self.tense),
            voiced,
        });
        self.cursor = until;
    }

    /// Adds silence until `until`, at the last pitch.
    fn rest(&mut self, until: f64) {
        let hz = self.last_hz;
        self.push(
            until,
            Phoneme::Sil,
            Phoneme::Sil.articulation(),
            false,
            (hz, hz),
        );
    }

    /// Sings one syllable: the rest before it, the onset, the vowels over
    /// all its notes, and the coda.
    ///
    /// `offset` moves the plan times to utterance times, in seconds.
    /// `portamento` is the pitch slide time in seconds.
    fn sing_syllable(&mut self, s: &Syllable, p: &Plan, offset: f64, portamento: f32) {
        let note_hz = crate::midi_to_hz(s.notes[0].2);
        let tongue = s.nucleus.first().and_then(|v| v.articulation().tongue);

        // Rest before this syllable.
        let onset_start = p.onset_start + offset;
        if onset_start > self.cursor + 0.001 {
            self.rest(onset_start);
        }

        // Onset consonants, squeezed into the time before the beat.
        self.consonants(&s.onset, p.beat + offset, note_hz, tongue);

        // The vowel over every note of the syllable; a diphthong glides in
        // the last quarter of the syllable.
        self.nucleus(s, p.coda_start + offset, offset, portamento, tongue);

        // Coda consonants close the note.
        let hz = self.last_hz;
        self.consonants(&s.coda, p.end + offset, hz, tongue);
    }

    /// Fits the consonants `cons` between the cursor and `end`, in
    /// proportion to their typical lengths, at the pitch `hz`.
    fn consonants(&mut self, cons: &[Phoneme], end: f64, hz: f32, tongue: Option<(f32, f32)>) {
        let total = consonants_length(cons).max(1e-6);
        let span = (end - self.cursor).max(0.0);
        for (k, &c) in cons.iter().enumerate() {
            let share = f64::from(consonant_length(c)) / total * span;
            let until = if k + 1 == cons.len() {
                end
            } else {
                self.cursor + share
            };
            self.push(until, c, with_tongue(c, tongue), c.is_voiced(), (hz, hz));
        }
    }

    /// Sings the nucleus of `s` over each of its notes, until `coda_start`.
    ///
    /// If `portamento` is above 0, each pitch change starts with a slide.
    /// A syllable without a nucleus stays silent.
    fn nucleus(
        &mut self,
        s: &Syllable,
        coda_start: f64,
        offset: f64,
        portamento: f32,
        tongue: Option<(f32, f32)>,
    ) {
        let nuclei = s.nucleus.len().max(1);
        for (n, &(nstart, ndur, key)) in s.notes.iter().enumerate() {
            let target = crate::midi_to_hz(key);
            let last_note = n + 1 == s.notes.len();
            let note_end = if last_note {
                coda_start
            } else {
                (nstart + ndur + offset).min(coda_start)
            };

            // Slide into the new pitch, then hold it.
            if portamento > 0.0 && (target - self.last_hz).abs() > 0.5 {
                let slide_end = (self.cursor + f64::from(portamento)).min(note_end);
                let v = s.nucleus.first().copied().unwrap_or(Phoneme::Ax);
                let from_hz = self.last_hz;
                self.push(
                    slide_end,
                    v,
                    with_tongue(v, tongue),
                    true,
                    (from_hz, target),
                );
            }

            if s.nucleus.is_empty() {
                // Nothing to sing on (a word of unvoiced consonants): keep quiet.
                let sil = Phoneme::Sil;
                self.push(note_end, sil, sil.articulation(), false, (target, target));
            } else {
                // The nucleus vowels that fall on this note (at least one).
                let from = (n * nuclei / s.notes.len()).min(nuclei - 1);
                let to = ((n + 1) * nuclei / s.notes.len()).clamp(from + 1, nuclei);
                self.vowels(&s.nucleus[from..to], note_end, target, last_note, tongue);
            }

            self.last_hz = target;
        }
    }

    /// Shares the time until `note_end` equally between `vowels`, at the
    /// pitch `target` in Hz.
    ///
    /// If `last_note` is `true`, a diphthong at the end glides to its second
    /// vowel in the last quarter of its time.
    #[expect(
        clippy::cast_precision_loss,
        reason = "A note holds only a few vowels. The count is exact in f64."
    )]
    fn vowels(
        &mut self,
        vowels: &[Phoneme],
        note_end: f64,
        target: f32,
        last_note: bool,
        tongue: Option<(f32, f32)>,
    ) {
        let span = (note_end - self.cursor).max(0.0);
        let each = span / vowels.len() as f64;
        for (k, &v) in vowels.iter().enumerate() {
            let last_vowel = k + 1 == vowels.len();
            let until = if last_vowel {
                note_end
            } else {
                self.cursor + each
            };

            match v.glide() {
                Some((_, to_vowel)) if last_note && last_vowel => {
                    let hold = self.cursor + (until - self.cursor) * 0.75;
                    self.push(hold, v, v.articulation(), true, (target, target));
                    self.push(until, v, to_vowel.articulation(), true, (target, target));
                }
                _ => {
                    let a = if is_vowel(v) {
                        v.articulation()
                    } else {
                        with_tongue(v, tongue)
                    };
                    self.push(until, v, a, v.is_voiced(), (target, target));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::{
        self,
        tests::{lyric, smf},
    };
    use crate::speech::Speaker;
    use crate::{Preset, Trombone};
    use alloc::vec;

    /// The linear scan that [`lyric_note`] replaces. The tests compare the
    /// two.
    fn lyric_note_by_scan(notes: &[SungNote], time: f64) -> Option<usize> {
        let nearest = notes
            .iter()
            .enumerate()
            .min_by(|a, b| {
                (a.1.start - time)
                    .abs()
                    .total_cmp(&(b.1.start - time).abs())
            })
            .map(|(i, _)| i)?;
        if (notes[nearest].start - time).abs() <= 0.06 {
            return Some(nearest);
        }

        notes
            .iter()
            .rposition(|n| n.start <= time && time < n.start + n.duration)
    }

    #[test]
    fn lyric_note_matches_the_linear_scan() {
        let layouts = [
            vec![],
            vec![note(1.0, 0.5, 60.0, "")],
            vec![
                note(0.0, 0.5, 60.0, ""),
                note(0.5, 0.25, 62.0, ""),
                note(1.0, 0.0, 64.0, ""),
                note(1.1, 0.02, 65.0, ""),
                note(2.0, 1.0, 67.0, ""),
            ],
            (0..50)
                .map(|k| note(f64::from(k) * 0.07, 0.05, 60.0, ""))
                .collect(),
        ];
        for notes in &layouts {
            for k in -20..400 {
                let time = f64::from(k) * 0.01;
                assert_eq!(
                    lyric_note(notes, time),
                    lyric_note_by_scan(notes, time),
                    "{time}"
                );
            }
        }
    }

    /// A note with the syllable `syl`. An empty `syl` gives no syllable.
    fn note(start: f64, duration: f64, key: f32, syl: &str) -> SungNote {
        SungNote {
            start,
            duration,
            key,
            syllable: if syl.is_empty() {
                None
            } else {
                Some(syl.into())
            },
        }
    }

    /// The voice settings that the tests sing with.
    fn voice() -> VoiceSettings {
        Preset::Android.settings()
    }

    #[test]
    fn vowels_land_on_the_beat() {
        let notes = vec![note(1.0, 0.5, 60.0, "stop "), note(1.5, 0.5, 64.0, "go ")];
        let u = compile(
            &notes,
            &voice(),
            &SingOptions {
                lead_in: 0.0,
                ..SingOptions::default()
            },
        );
        let mut t = 0.0f64;
        let mut vowel_starts = Vec::new();
        let mut prev_vowel = false;
        for s in u.segments() {
            let v = is_vowel(s.phoneme);
            if v && !prev_vowel {
                vowel_starts.push(t);
            }
            prev_vowel = v;
            t += f64::from(s.duration);
        }
        // Offsets are relative to the first onset; the beats are 0.5 s apart.
        assert_eq!(vowel_starts.len(), 2);
        assert!(
            (vowel_starts[1] - vowel_starts[0] - 0.5).abs() < 0.01,
            "{vowel_starts:?}"
        );
    }

    #[test]
    fn vowels_hold_the_note_pitch() {
        let notes = vec![note(0.0, 0.6, 69.0, "[AA] ")];
        let u = compile(&notes, &voice(), &SingOptions::default());
        let vowel = u.segments().iter().find(|s| is_vowel(s.phoneme)).unwrap();
        assert!((vowel.pitch.0 - 440.0).abs() < 0.5 && (vowel.pitch.1 - 440.0).abs() < 0.5);
    }

    #[test]
    fn hyphens_split_a_word_over_notes() {
        let notes = vec![
            note(0.0, 0.4, 60.0, "ba-"),
            note(0.4, 0.4, 62.0, "na-"),
            note(0.8, 0.4, 64.0, "na "),
        ];
        let sylls = syllables(&notes);
        assert_eq!(sylls.len(), 3);
        assert!(sylls.iter().all(|s| !s.nucleus.is_empty()));
        assert_eq!(sylls[1].onset, vec![Phoneme::N]);
    }

    #[test]
    fn notes_without_syllables_extend_the_vowel() {
        let notes = vec![
            note(0.0, 0.3, 60.0, "oh "),
            note(0.3, 0.3, 64.0, ""),
            note(0.6, 0.3, 67.0, "_"),
        ];
        let sylls = syllables(&notes);
        assert_eq!(sylls.len(), 1);
        assert_eq!(sylls[0].notes.len(), 3);
        let u = compile(&notes, &voice(), &SingOptions::default());
        let pitches: Vec<f32> = u
            .segments()
            .iter()
            .filter(|s| is_vowel(s.phoneme))
            .map(|s| s.pitch.1)
            .collect();
        assert!(
            pitches.windows(2).any(|w| w[1] > w[0] + 10.0),
            "{pitches:?}"
        );
    }

    #[test]
    fn lines_follow_phrases_and_skip_the_fills() {
        // Phrase one: 3 notes; a piano fill of 2 notes right after it;
        // a rest; phrase two: 2 notes.
        let notes: Vec<SungNote> = [
            (0.0, 60.0),
            (0.3, 62.0),
            (0.6, 64.0),
            (0.9, 67.0),
            (1.2, 65.0),
            (2.0, 64.0),
            (2.3, 62.0),
        ]
        .iter()
        .map(|&(t, k)| note(t, 0.3, k, ""))
        .collect();
        let sung = align_lines(&notes, "one two three\nfour five\n", 0.3);
        let starts: Vec<f64> = sung.iter().map(|n| n.start).collect();
        assert_eq!(
            starts,
            vec![0.0, 0.3, 0.6, 2.0, 2.3],
            "the fill stays silent"
        );

        // No pause to find: the next line follows right after the last.
        let tight: Vec<SungNote> = (0..6)
            .map(|i| note(f64::from(i) * 0.3, 0.3, 60.0, ""))
            .collect();
        let sung = align_lines(&tight, "one two\nthree four\n", 0.3);
        assert_eq!(sung.len(), 4, "the second line is still sung");

        // `@` anchors a line; `*` skips a note.
        let sung = align_lines(&notes, "one * three\n@2.3 five\n", 0.3);
        let starts: Vec<f64> = sung.iter().map(|n| n.start).collect();
        assert_eq!(starts, vec![0.0, 0.6, 2.3]);
    }

    #[test]
    fn skyline_drops_notes_under_a_held_melody_note() {
        let track = Track {
            notes: vec![
                midi::Note {
                    start: 0.0,
                    duration: 1.0,
                    key: 72,
                    velocity: 90,
                    channel: 0,
                },
                midi::Note {
                    start: 0.25,
                    duration: 0.25,
                    key: 60,
                    velocity: 90,
                    channel: 0,
                },
                midi::Note {
                    start: 0.5,
                    duration: 0.25,
                    key: 64,
                    velocity: 90,
                    channel: 0,
                },
                midi::Note {
                    start: 1.0,
                    duration: 0.5,
                    key: 71,
                    velocity: 90,
                    channel: 0,
                },
            ],
            ..Track::default()
        };
        let keys: Vec<f32> = melody(&track).iter().map(|n| n.key).collect();
        assert_eq!(keys, vec![72.0, 71.0]);
        let floor = melody_with(&track, &MelodyOptions { min_key: Some(71) });
        assert_eq!(floor.len(), 2);
    }

    #[test]
    fn split_syllables_marks_word_ends() {
        let s = split_syllables("la-la land");
        assert_eq!(s, vec!["la-", "la ", "land "]);
    }

    #[test]
    fn words_without_hyphens_take_one_note_per_vowel() {
        // "banana" has three vowel sounds, "cat" one; "_" holds.
        let s = split_syllables("banana cat _");
        assert_eq!(s.len(), 5, "{s:?}");
        assert!(s[0].ends_with('-') && s[1].ends_with('-') && s[2].ends_with(' '));
        assert_eq!(s[3], "cat ");
        assert_eq!(s[4], "_");
        // Joined again, the word sings as one word over three notes.
        let notes: Vec<SungNote> = s
            .iter()
            .enumerate()
            .map(|(i, syl)| note(f64::from(u8::try_from(i).unwrap()) * 0.3, 0.3, 60.0, syl))
            .collect();
        let sylls = syllables(&notes);
        assert_eq!(sylls.len(), 4);
        assert_eq!(sylls[3].notes.len(), 2, "cat holds over the _ note");
    }

    #[test]
    fn sings_a_midi_file() {
        // An original four-note phrase, one syllable per note.
        let mut events = vec![(0, vec![0xff, 0x51, 0x03, 0x07, 0xa1, 0x20])];
        for (key, syl) in [(60u8, "Sing "), (62, "a "), (64, "lit-"), (67, "tle ")] {
            events.push((0, lyric(syl)));
            events.push((0, vec![0x90, key, 100]));
            events.push((240, vec![0x80, key, 0]));
        }
        let file = midi::parse(&smf(&[events])).unwrap();
        let notes = melody(&file.tracks[0]);
        assert_eq!(notes.len(), 4);
        assert_eq!(notes[2].syllable.as_deref(), Some("lit-"));

        let u = compile(&notes, &voice(), &SingOptions::default());
        let mut speaker = Speaker::new();
        let mut v = Trombone::new(16_000.0);
        Speaker::prepare(&mut v);
        Preset::Android.settings().apply(&mut v);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "The utterance is a few seconds long and not negative. The sample count fits in usize."
        )]
        let mut buf = vec![0.0; ((u.duration() + 0.2) * 16_000.0) as usize];
        speaker.speak(u);
        speaker.render(&mut v, &mut buf);
        assert!(buf.iter().all(|s| s.is_finite()));
        assert!(buf.iter().map(|s| s * s).sum::<f32>() > 1.0);
    }
}

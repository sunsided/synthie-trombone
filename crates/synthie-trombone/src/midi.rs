//! A small Standard MIDI File reader: notes, lyrics and track names, with
//! times in seconds.
//!
//! Reads format 0 and 1 files with tick-based timing, follows the tempo map
//! (tempo changes in any track), handles running status, and collects lyric
//! meta events (`FF 05`) as well as text events (`FF 01`), which karaoke
//! (`.kar`) files use for their lyrics.
//!
//! With the `midi` feature, `MidiPlayer` plays a [`Trombone`](crate::Trombone)
//! live from a MIDI controller.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

#[cfg(feature = "midi")]
mod player;

#[cfg(feature = "midi")]
pub use player::{MidiPlayer, PADS};

/// A note with absolute timing.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// Start in seconds.
    pub start: f64,
    /// Length in seconds.
    pub duration: f64,
    /// MIDI key, 60 is middle C.
    pub key: u8,
    /// Note-on velocity.
    pub velocity: u8,
    /// MIDI channel, 0-based.
    pub channel: u8,
}

/// A lyric or text event.
#[derive(Clone, Debug, PartialEq)]
pub struct Lyric {
    /// Time in seconds.
    pub time: f64,
    /// The text, as stored in the file.
    pub text: String,
}

/// One track of a MIDI file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    /// The track name meta event, if any.
    pub name: Option<String>,
    /// Notes, sorted by start time.
    pub notes: Vec<Note>,
    /// Lyric meta events (`FF 05`), in order.
    pub lyrics: Vec<Lyric>,
    /// Text events (`FF 01`), in order; karaoke files keep lyrics here.
    pub texts: Vec<Lyric>,
}

/// A parsed MIDI file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiFile {
    /// The tracks, in file order.
    pub tracks: Vec<Track>,
}

/// Why a file could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MidiError {
    /// The data does not start with an `MThd` header.
    NotMidi,
    /// The file ends in the middle of a chunk or event.
    Truncated,
    /// SMPTE time division is not supported.
    SmpteTiming,
    /// Format 2 (independent sequences) is not supported.
    Format2,
    /// A variable-length number runs past its four-byte limit.
    Malformed,
}

impl fmt::Display for MidiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MidiError::NotMidi => "not a Standard MIDI File (no MThd header)",
            MidiError::Truncated => "the MIDI file is truncated",
            MidiError::SmpteTiming => "SMPTE time division is not supported",
            MidiError::Format2 => "MIDI format 2 is not supported",
            MidiError::Malformed => {
                "the MIDI file is malformed (a variable-length number is too long)"
            }
        })
    }
}

#[cfg(feature = "std")]
impl std::error::Error for MidiError {}

/// A cursor over a byte slice. Every read checks the bounds.
struct Reader<'a> {
    /// The bytes to read.
    data: &'a [u8],
    /// Index of the next byte in `data`. It can be equal to `data.len()`.
    pos: usize,
}

impl<'a> Reader<'a> {
    /// A reader at the start of `data`.
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// Returns `true` if no bytes are left.
    fn done(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// Reads one byte.
    ///
    /// If no byte is left, returns [`MidiError::Truncated`].
    fn u8(&mut self) -> Result<u8, MidiError> {
        let b = *self.data.get(self.pos).ok_or(MidiError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    /// Returns the next byte, but does not move the cursor.
    ///
    /// If no byte is left, returns [`MidiError::Truncated`].
    fn peek(&self) -> Result<u8, MidiError> {
        self.data.get(self.pos).copied().ok_or(MidiError::Truncated)
    }

    /// Reads the next `n` bytes as one slice.
    ///
    /// If fewer than `n` bytes are left, returns [`MidiError::Truncated`].
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], MidiError> {
        let end = self.pos.checked_add(n).ok_or(MidiError::Truncated)?;
        let b = self.data.get(self.pos..end).ok_or(MidiError::Truncated)?;
        self.pos = end;
        Ok(b)
    }

    /// Reads a big-endian `u32`.
    ///
    /// If fewer than 4 bytes are left, returns [`MidiError::Truncated`].
    fn u32(&mut self) -> Result<u32, MidiError> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Variable-length quantity: at most four bytes, the last one without
    /// the continuation bit. Anything longer is malformed, and failing here
    /// keeps the parser from reading the rest of the event as a new one.
    fn vlq(&mut self) -> Result<u32, MidiError> {
        let mut v = 0u32;
        for _ in 0..4 {
            let b = self.u8()?;
            v = (v << 7) | u32::from(b & 0x7f);
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(MidiError::Malformed)
    }

    /// The bytes that are not read yet. Empty at the end.
    fn rest(&self) -> &'a [u8] {
        &self.data[self.pos.min(self.data.len())..]
    }
}

/// An event before tick-to-seconds conversion.
enum Raw {
    /// A note-on with a velocity above 0.
    NoteOn {
        /// Absolute time in ticks from the start of the track.
        tick: u64,
        /// MIDI key, 60 is middle C.
        key: u8,
        /// Note-on velocity, from 1 to 127.
        velocity: u8,
        /// MIDI channel, 0-based.
        channel: u8,
    },
    /// A note-off, or a note-on with velocity 0.
    NoteOff {
        /// Absolute time in ticks from the start of the track.
        tick: u64,
        /// MIDI key, 60 is middle C.
        key: u8,
        /// MIDI channel, 0-based.
        channel: u8,
    },
    /// A lyric meta event (`FF 05`).
    Lyric {
        /// Absolute time in ticks from the start of the track.
        tick: u64,
        /// The decoded text, without control characters.
        text: String,
    },
    /// A text meta event (`FF 01`).
    Text {
        /// Absolute time in ticks from the start of the track.
        tick: u64,
        /// The decoded text, without control characters.
        text: String,
    },
}

/// The name and the events of one track, before tick-to-seconds conversion.
struct RawTrack {
    /// The first track name meta event (`FF 03`), if any.
    name: Option<String>,
    /// Note, lyric and text events, in file order.
    events: Vec<Raw>,
}

/// Decode MIDI text. It is nominally ASCII, with Latin-1 the common practice
/// beyond it. Control characters (C0, DEL, C1) are dropped, so text from an
/// untrusted file cannot carry terminal escape sequences.
fn text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| char::from(b))
        .filter(|c| !c.is_control())
        .collect()
}

/// Parse a Standard MIDI File.
///
/// # Errors
///
/// See [`MidiError`]. A malformed event in any `MTrk` chunk fails the whole
/// parse, also when other tracks are valid.
pub fn parse(data: &[u8]) -> Result<MidiFile, MidiError> {
    let mut r = Reader::new(data);
    let ppq = read_header(&mut r)?;

    let mut tempo: Vec<(u64, u32)> = Vec::new(); // (tick, microseconds per quarter)
    let mut raw_tracks: Vec<RawTrack> = Vec::new();

    while !r.done() {
        // Some writers pad files with zero bytes; any other leftover that is
        // too short for a chunk header means the file was cut off. Longer
        // zero runs read as empty chunks, so this check stays O(1).
        let rest = r.rest();
        if rest.len() < 8 && rest.iter().all(|&b| b == 0) {
            break;
        }

        let id = r.bytes(4)?;
        let len = r.u32()? as usize;
        let chunk = r.bytes(len)?;
        if id == b"MTrk" {
            raw_tracks.push(read_track(chunk, &mut tempo)?);
        }
    }

    let map = TempoMap::new(tempo, ppq);
    let tracks = raw_tracks
        .into_iter()
        .map(|raw| build_track(raw, &map))
        .collect();

    Ok(MidiFile { tracks })
}

/// Reads the `MThd` chunk and returns the ticks per quarter note.
///
/// A division of 0 becomes 1, so that the tempo map never divides by 0.
///
/// # Errors
///
/// - If the data does not start with `MThd`, returns [`MidiError::NotMidi`].
/// - If the header is shorter than 6 bytes, returns [`MidiError::Truncated`].
/// - If the file is format 2, returns [`MidiError::Format2`].
/// - If the division is SMPTE-based, returns [`MidiError::SmpteTiming`].
fn read_header(r: &mut Reader<'_>) -> Result<f64, MidiError> {
    if r.bytes(4).map_err(|_| MidiError::NotMidi)? != b"MThd" {
        return Err(MidiError::NotMidi);
    }

    let header_len = r.u32()? as usize;
    let header = r.bytes(header_len)?;
    if header.len() < 6 {
        return Err(MidiError::Truncated);
    }

    let format = u16::from_be_bytes([header[0], header[1]]);
    let division = u16::from_be_bytes([header[4], header[5]]);
    if format == 2 {
        return Err(MidiError::Format2);
    }

    if division & 0x8000 != 0 {
        return Err(MidiError::SmpteTiming);
    }

    Ok(f64::from(division.max(1)))
}

/// Reads the events of one `MTrk` chunk.
///
/// Tempo events go to `tempo` as `(tick, microseconds per quarter)`, because
/// a tempo change in one track applies to all tracks. The track stops at the
/// end-of-track meta event or at the end of the chunk.
///
/// # Errors
///
/// If an event is cut off, returns [`MidiError::Truncated`]. If a
/// variable-length number is too long, returns [`MidiError::Malformed`].
fn read_track(chunk: &[u8], tempo: &mut Vec<(u64, u32)>) -> Result<RawTrack, MidiError> {
    let mut t = Reader::new(chunk);
    let mut tick = 0u64;
    let mut status = 0u8;
    let mut track = RawTrack {
        name: None,
        events: Vec::new(),
    };

    while !t.done() {
        tick += u64::from(t.vlq()?);
        let b = read_status(&mut t, &mut status)?;
        let end_of_track = match b {
            0xff => read_meta(&mut t, tick, tempo, &mut track)?,
            0xf0 | 0xf7 => {
                let len = t.vlq()? as usize;
                t.bytes(len)?;
                false
            }
            0x80..=0xef => {
                read_channel_event(&mut t, tick, b, &mut track.events)?;
                false
            }
            // A data byte with no running status to apply: skip it.
            _ => {
                t.pos += 1;
                false
            }
        };
        if end_of_track {
            break;
        }
    }

    Ok(track)
}

/// Returns the status byte of the next event.
///
/// If the next byte is a status byte, the reader moves past it. A channel
/// status byte (below `0xF0`) also becomes the new running status. If the
/// next byte is a data byte, the reader does not move, and the function
/// returns the running status.
///
/// # Errors
///
/// If no byte is left, returns [`MidiError::Truncated`].
fn read_status(t: &mut Reader<'_>, running: &mut u8) -> Result<u8, MidiError> {
    let b = t.peek()?;
    if b & 0x80 == 0 {
        // Running status: reuse the last channel status.
        return Ok(*running);
    }

    t.pos += 1;
    if b < 0xf0 {
        *running = b;
    }

    Ok(b)
}

/// Reads one meta event (after the `FF` byte) at `tick`.
///
/// Keeps tempo, the first track name, lyric and text events. Skips all
/// other meta events. Returns `true` for the end-of-track event.
///
/// # Errors
///
/// If the event is cut off, returns [`MidiError::Truncated`]. If its length
/// is too long, returns [`MidiError::Malformed`].
fn read_meta(
    t: &mut Reader<'_>,
    tick: u64,
    tempo: &mut Vec<(u64, u32)>,
    track: &mut RawTrack,
) -> Result<bool, MidiError> {
    let kind = t.u8()?;
    let len = t.vlq()? as usize;
    let data = t.bytes(len)?;
    match kind {
        0x51 if data.len() == 3 => {
            let us = u32::from_be_bytes([0, data[0], data[1], data[2]]);
            tempo.push((tick, us));
        }
        0x03 if track.name.is_none() => track.name = Some(text(data)),
        0x05 => track.events.push(Raw::Lyric {
            tick,
            text: text(data),
        }),
        0x01 => track.events.push(Raw::Text {
            tick,
            text: text(data),
        }),
        0x2f => return Ok(true),
        _ => {}
    }

    Ok(false)
}

/// Reads the data bytes of one channel event with status `b` at `tick`.
///
/// Keeps note-on and note-off events. A note-on with velocity 0 becomes a
/// note-off. Skips the data bytes of all other channel events.
///
/// # Errors
///
/// If the event is cut off, returns [`MidiError::Truncated`].
fn read_channel_event(
    t: &mut Reader<'_>,
    tick: u64,
    b: u8,
    events: &mut Vec<Raw>,
) -> Result<(), MidiError> {
    let channel = b & 0x0f;
    match b & 0xf0 {
        0x80 => {
            let key = t.u8()?;
            t.u8()?;
            events.push(Raw::NoteOff { tick, key, channel });
        }
        0x90 => {
            let key = t.u8()?;
            let velocity = t.u8()?;
            events.push(if velocity == 0 {
                Raw::NoteOff { tick, key, channel }
            } else {
                Raw::NoteOn {
                    tick,
                    key,
                    velocity,
                    channel,
                }
            });
        }
        0xc0 | 0xd0 => {
            t.u8()?;
        }
        _ => {
            t.bytes(2)?;
        }
    }

    Ok(())
}

/// Converts ticks to seconds with the tempo changes of all tracks.
///
/// Each entry is `(tick, seconds, seconds per tick)`. The entries are sorted
/// by tick, and the first entry is at tick 0. The map is never empty.
struct TempoMap(Vec<(u64, f64, f64)>);

impl TempoMap {
    /// Builds the map from `(tick, microseconds per quarter)` tempo events.
    ///
    /// If no tempo event is at tick 0, the map starts at 120 bpm. If two
    /// events have the same tick, the later one in sort order wins.
    fn new(mut tempo: Vec<(u64, u32)>, ppq: f64) -> Self {
        tempo.sort_by_key(|&(tick, _)| tick);
        if tempo.first().is_none_or(|&(tick, _)| tick > 0) {
            tempo.insert(0, (0, 500_000));
        }

        let mut map: Vec<(u64, f64, f64)> = Vec::with_capacity(tempo.len());
        let mut seconds = 0.0;
        for (k, &(tick, us)) in tempo.iter().enumerate() {
            if let Some(&(prev_tick, prev_s, rate)) = map.last() {
                seconds = prev_s + ticks_as_f64(tick - prev_tick) * rate;
            }

            let rate = f64::from(us) / 1_000_000.0 / ppq;
            if k > 0 && map.last().is_some_and(|m| m.0 == tick) {
                map.pop();
            }

            map.push((tick, seconds, rate));
        }

        Self(map)
    }

    /// The time in seconds of `tick`.
    fn seconds(&self, tick: u64) -> f64 {
        let i = self.0.partition_point(|m| m.0 <= tick).saturating_sub(1);
        let (t0, s0, rate) = self.0[i];
        s0 + ticks_as_f64(tick - t0) * rate
    }
}

/// Converts a tick count to `f64`.
#[expect(
    clippy::cast_precision_loss,
    reason = "Tick counts are exact up to 2^53. Above that, the value rounds to the nearest f64. No real song gets near this limit."
)]
fn ticks_as_f64(ticks: u64) -> f64 {
    ticks as f64
}

/// Pairs note-ons with note-offs and converts all times to seconds.
///
/// A note-off closes the oldest open note with the same channel and key.
/// A note-off without an open note is ignored. Notes that never close are
/// dropped. The notes are sorted by start time, then by key, highest first.
fn build_track(raw: RawTrack, map: &TempoMap) -> Track {
    let mut track = Track {
        name: raw.name,
        ..Track::default()
    };
    // Open notes per (channel, key), oldest first: start tick and velocity.
    let mut open: BTreeMap<(u8, u8), VecDeque<(u64, u8)>> = BTreeMap::new();
    for e in raw.events {
        match e {
            Raw::NoteOn {
                tick,
                key,
                velocity,
                channel,
            } => {
                open.entry((channel, key))
                    .or_default()
                    .push_back((tick, velocity));
            }
            Raw::NoteOff { tick, key, channel } => {
                if let Some((start, velocity)) =
                    open.get_mut(&(channel, key)).and_then(VecDeque::pop_front)
                {
                    let s = map.seconds(start);
                    track.notes.push(Note {
                        start: s,
                        duration: (map.seconds(tick) - s).max(0.0),
                        key,
                        velocity,
                        channel,
                    });
                }
            }
            Raw::Lyric { tick, text } => track.lyrics.push(Lyric {
                time: map.seconds(tick),
                text,
            }),
            Raw::Text { tick, text } => track.texts.push(Lyric {
                time: map.seconds(tick),
                text,
            }),
        }
    }

    track
        .notes
        .sort_by(|a, b| a.start.total_cmp(&b.start).then(b.key.cmp(&a.key)));
    track
}

/// Write a single-track MIDI file (format 0, 120 bpm) with `notes` given
/// as `(start seconds, duration seconds, key, lyric)`. Lyrics become lyric
/// meta events on their notes.
///
/// Times after about 77 hours (2^28 ticks) are clamped, so that [`parse`]
/// can read every delta time back.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "Lyric and track lengths stay far below 4 GiB for any song that this function writes."
)]
pub fn write(notes: &[(f64, f64, u8, Option<&str>)]) -> Vec<u8> {
    // (tick, order, bytes): note-offs before note-ons at the same tick.
    let mut events: Vec<(u32, u8, Vec<u8>)> = Vec::new();
    for &(start, duration, key, lyric) in notes {
        // Keep one tick after the note-on for its note-off.
        let on = seconds_to_tick(start).min(MAX_TICK - 1);
        let off = seconds_to_tick(start + duration).max(on + 1);
        if let Some(text) = lyric {
            let mut e = alloc::vec![0xff, 0x05];
            let bytes: Vec<u8> = text
                .chars()
                .map(|c| u8::try_from(c).unwrap_or(b'?'))
                .collect();
            push_vlq(bytes.len() as u32, &mut e);
            e.extend(bytes);
            events.push((on, 1, e));
        }
        events.push((on, 2, alloc::vec![0x90, key & 0x7f, 96]));
        events.push((off, 0, alloc::vec![0x80, key & 0x7f, 0]));
    }
    events.sort_by_key(|e| (e.0, e.1));

    let mut body = Vec::new();
    // Tempo: 500000 us per quarter (120 bpm).
    body.extend([0x00, 0xff, 0x51, 0x03, 0x07, 0xa1, 0x20]);
    let mut now = 0u32;
    for (t, _, bytes) in events {
        push_vlq(t - now, &mut body);
        body.extend(bytes);
        now = t;
    }
    body.extend([0x00, 0xff, 0x2f, 0x00]);

    let mut out = b"MThd".to_vec();
    out.extend(6u32.to_be_bytes());
    out.extend(0u16.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out.extend(480u16.to_be_bytes());
    out.extend(b"MTrk");
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

/// The largest tick that [`write()`] uses.
///
/// A variable-length quantity of at most 4 bytes, which is what [`parse`]
/// reads, holds 28 bits. No delta time can be larger than the largest
/// absolute tick, so every delta time fits.
const MAX_TICK: u32 = 0x0FFF_FFFF;

/// Converts seconds to ticks of the file that [`write()`] makes.
///
/// The file has 480 ticks per quarter at 120 bpm, which is 960 ticks per
/// second. Negative times become tick 0. Times after [`MAX_TICK`] (about
/// 77 hours) become [`MAX_TICK`].
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "The value is not negative after max(0.0). The cast saturates values above u32::MAX."
)]
fn seconds_to_tick(s: f64) -> u32 {
    // 480 ticks per quarter at 120 bpm: 960 ticks per second.
    const TICKS_PER_SECOND: f64 = 960.0;
    // Round half up by hand: `f64::round` is not in `core`.
    ((s.max(0.0) * TICKS_PER_SECOND + 0.5) as u32).min(MAX_TICK)
}

/// Appends `v` to `out` as a MIDI variable-length quantity.
///
/// The most significant 7-bit group comes first. All bytes except the last
/// have the continuation bit set.
fn push_vlq(mut v: u32, out: &mut Vec<u8>) {
    let mut bytes = [0u8; 5];
    let mut n = 0;
    loop {
        bytes[n] = (v & 0x7f) as u8;
        n += 1;
        v >>= 7;
        if v == 0 {
            break;
        }
    }
    for k in (0..n).rev() {
        out.push(bytes[k] | if k > 0 { 0x80 } else { 0 });
    }
}

impl Track {
    /// The track's sung text: lyric events if there are any, otherwise text
    /// events that look like karaoke lyrics (not `@` header fields).
    #[must_use]
    pub fn sung_text(&self) -> Vec<Lyric> {
        if !self.lyrics.is_empty() {
            return self.lyrics.clone();
        }
        self.texts
            .iter()
            .filter(|t| !t.text.starts_with('@'))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use alloc::vec;

    /// Appends `v` to `out` as a variable-length quantity. This is a second
    /// encoder, independent of [`push_vlq`].
    fn vlq(mut v: u32, out: &mut Vec<u8>) {
        let mut stack = vec![(v & 0x7f) as u8];
        v >>= 7;
        while v > 0 {
            stack.push(((v & 0x7f) as u8) | 0x80);
            v >>= 7;
        }
        out.extend(stack.into_iter().rev());
    }

    /// A one-track file: (delta ticks, raw event bytes) pairs, 480 ppq.
    pub(crate) fn smf(tracks: &[Vec<(u32, Vec<u8>)>]) -> Vec<u8> {
        let mut out = b"MThd".to_vec();
        out.extend(6u32.to_be_bytes());
        out.extend(1u16.to_be_bytes());
        out.extend(u16::try_from(tracks.len()).unwrap().to_be_bytes());
        out.extend(480u16.to_be_bytes());
        for events in tracks {
            let mut body = Vec::new();
            for (delta, bytes) in events {
                vlq(*delta, &mut body);
                body.extend(bytes);
            }
            body.extend([0x00, 0xff, 0x2f, 0x00]);
            out.extend(b"MTrk");
            out.extend(u32::try_from(body.len()).unwrap().to_be_bytes());
            out.extend(body);
        }
        out
    }

    /// The bytes of a lyric meta event with the text `s`.
    pub(crate) fn lyric(s: &str) -> Vec<u8> {
        let mut v = vec![0xff, 0x05, u8::try_from(s.len()).unwrap()];
        v.extend(s.bytes());
        v
    }

    #[test]
    fn reads_notes_lyrics_and_tempo() {
        // 120 bpm (500000 us/quarter) then 60 bpm after one quarter.
        let conductor = vec![
            (0, vec![0xff, 0x51, 0x03, 0x07, 0xa1, 0x20]),
            (480, vec![0xff, 0x51, 0x03, 0x0f, 0x42, 0x40]),
        ];
        let melody = vec![
            (0, vec![0xff, 0x03, 0x03, b'V', b'o', b'x']),
            (0, lyric("La ")),
            (0, vec![0x90, 60, 100]),
            (480, vec![0x80, 60, 0]),
            (0, lyric("lu")),
            // Running status, and note-on with velocity 0 as note-off.
            (0, vec![0x90, 64, 90]),
            (0, vec![67, 80]),
            (480, vec![64, 0]),
            (0, vec![67, 0]),
        ];
        let f = parse(&smf(&[conductor, melody])).unwrap();
        let t = &f.tracks[1];
        assert_eq!(t.name.as_deref(), Some("Vox"));
        assert_eq!(t.notes.len(), 3);
        assert!((t.notes[0].start - 0.0).abs() < 1e-9);
        assert!((t.notes[0].duration - 0.5).abs() < 1e-9, "120 bpm quarter");
        assert!((t.notes[1].start - 0.5).abs() < 1e-9);
        assert!((t.notes[1].duration - 1.0).abs() < 1e-9, "60 bpm quarter");
        // Simultaneous notes: higher key first.
        assert_eq!((t.notes[1].key, t.notes[2].key), (67, 64));
        assert_eq!(t.lyrics.len(), 2);
        assert_eq!(t.lyrics[1].text, "lu");
        assert!((t.lyrics[1].time - 0.5).abs() < 1e-9);
    }

    #[test]
    fn strips_control_characters_from_text() {
        let mut name = vec![0xff, 0x03, 0x07];
        name.extend(b"\x1b[2JVox");
        let mut syl = vec![0xff, 0x05, 0x03];
        syl.extend([b'L', 0x9b, b'a']);
        let f = parse(&smf(&[vec![(0, name), (0, syl)]])).unwrap();
        assert_eq!(f.tracks[0].name.as_deref(), Some("[2JVox"));
        assert_eq!(f.tracks[0].lyrics[0].text, "La");
    }

    #[test]
    fn written_files_read_back() {
        let bytes = write(&[
            (0.0, 0.5, 60, Some("Sing ")),
            (0.5, 1.0, 64, None),
            (2.0, 0.25, 67, Some("la ")),
        ]);
        let f = parse(&bytes).unwrap();
        let t = &f.tracks[0];
        assert_eq!(t.notes.len(), 3);
        assert!(
            (t.notes[1].start - 0.5).abs() < 0.002 && (t.notes[1].duration - 1.0).abs() < 0.002
        );
        assert!((t.notes[2].start - 2.0).abs() < 0.002);
        assert_eq!(t.lyrics.len(), 2);
        assert_eq!(t.lyrics[1].text, "la ");
    }

    #[test]
    fn written_files_with_late_notes_read_back() {
        for start in [300_000.0, 4.5e6, 1e30, f64::INFINITY] {
            let bytes = write(&[(0.0, 1.0, 60, None), (start, 1.0, 62, Some("la"))]);
            let t = &parse(&bytes).unwrap().tracks[0];
            assert_eq!(t.notes.len(), 2, "{start}");
            assert!(t.notes[1].duration > 0.0, "{start}");
            assert_eq!(t.lyrics.len(), 1, "{start}");
        }
    }

    #[test]
    fn note_offs_close_the_oldest_open_note() {
        // Two overlapping notes on the same key and a third on another key.
        let f = parse(&smf(&[vec![
            (0, vec![0x90, 60, 10]),
            (0, vec![0x90, 62, 30]),
            (480, vec![0x90, 60, 20]),
            (480, vec![0x80, 60, 0]),
            (480, vec![0x80, 60, 0]),
            (0, vec![0x80, 62, 0]),
        ]]))
        .unwrap();
        let notes: Vec<_> = f.tracks[0]
            .notes
            .iter()
            .map(|n| (n.key, n.velocity, n.start, n.duration))
            .collect();
        assert_eq!(
            notes,
            vec![(62, 30, 0.0, 1.5), (60, 10, 0.0, 1.0), (60, 20, 0.5, 1.0)]
        );
    }

    #[test]
    fn many_empty_chunks_parse_in_linear_time() {
        let mut f = smf(&[vec![(0, vec![0x90, 60, 100]), (480, vec![0x80, 60, 0])]]);
        f.resize(f.len() + 100_000 * 8, 0);
        assert!(parse(&f).is_ok());
        f.push(1);
        assert_eq!(parse(&f), Err(MidiError::Truncated));
    }

    #[test]
    fn rejects_overlong_variable_length_numbers() {
        // A delta time whose fourth byte still carries the continuation bit.
        let body = [0x81, 0x81, 0x81, 0x81, 0x01, 0x90, 60, 100];
        let mut f = b"MThd".to_vec();
        f.extend(6u32.to_be_bytes());
        f.extend([0, 0, 0, 1, 0x01, 0xe0]);
        f.extend(b"MTrk");
        f.extend(u32::try_from(body.len()).unwrap().to_be_bytes());
        f.extend(body);
        assert_eq!(parse(&f), Err(MidiError::Malformed));
    }

    #[test]
    fn trailing_bytes_are_padding_or_truncation() {
        let f = smf(&[vec![(0, vec![0x90, 60, 100]), (480, vec![0x80, 60, 0])]]);
        let mut padded = f.clone();
        padded.extend([0, 0, 0]);
        assert!(parse(&padded).is_ok(), "zero padding is fine");
        let mut cut = f;
        cut.extend(b"MT");
        assert_eq!(parse(&cut), Err(MidiError::Truncated));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse(b"nope"), Err(MidiError::NotMidi));
        assert_eq!(parse(b"MThd\0\0\0\x06\0"), Err(MidiError::Truncated));
        let mut f = smf(&[vec![(0, vec![0x90, 60, 100])]]);
        f.truncate(f.len() - 3);
        assert!(parse(&f).is_err());
    }

    #[test]
    fn karaoke_text_events_count_as_lyrics() {
        let mut header = vec![0xff, 0x01, 0x05];
        header.extend(b"@KMID");
        let mut syl = vec![0xff, 0x01, 0x03];
        syl.extend(b"Hey");
        let f = parse(&smf(&[vec![
            (0, header),
            (0, syl),
            (0, vec![0x90, 60, 100]),
            (480, vec![0x80, 60, 0]),
        ]]))
        .unwrap();
        let sung = f.tracks[0].sung_text();
        assert_eq!(sung.len(), 1);
        assert_eq!(sung[0].text, "Hey");
    }
}

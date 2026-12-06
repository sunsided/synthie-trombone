//! Fuzz the Standard MIDI File reader with arbitrary bytes: `sing` reads
//! `.mid` and `.kar` files the user hands it.
//!
//! A file that reads also goes through the rest of the `sing` pipeline:
//! lyrics alignment, compilation, and a write and read round trip.

#![no_main]

use libfuzzer_sys::fuzz_target;
use synthie_trombone::VoiceSettings;
use synthie_trombone::midi::{self, Track};
use synthie_trombone::sing::{self, SingOptions};

fuzz_target!(|data: &[u8]| {
    // Any input reads as a file or an error, never a panic or a hang.
    if let Ok(file) = midi::parse(data) {
        for track in &file.tracks {
            sing_track(track);
            round_trip(track);
        }
    }
});

/// Sings `track` with its own lyrics and with its text events as a lyrics
/// text. Neither may panic.
fn sing_track(track: &Track) {
    let notes = sing::melody(track);
    let _ = sing::compile(&notes, &VoiceSettings::default(), &SingOptions::default());

    let lyrics: Vec<String> = track.texts.iter().map(|t| t.text.clone()).collect();
    let aligned = sing::align_lines(&notes, &lyrics.join("\n"), 0.5);
    let _ = sing::compile(&aligned, &VoiceSettings::default(), &SingOptions::default());
}

/// Writes the notes of `track` to a new file. The file must read back.
fn round_trip(track: &Track) {
    let notes: Vec<_> = track
        .notes
        .iter()
        .map(|n| (n.start, n.duration, n.key, None))
        .collect();
    let bytes = midi::write(&notes);
    assert!(midi::parse(&bytes).is_ok(), "a written file must read back");
}

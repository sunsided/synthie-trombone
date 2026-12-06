//! Fuzz the Standard MIDI File reader with arbitrary bytes: `sing` reads
//! `.mid` and `.kar` files the user hands it.

#![no_main]

use libfuzzer_sys::fuzz_target;
use synthie_trombone::midi;
use synthie_trombone::sing;

fuzz_target!(|data: &[u8]| {
    // Any input reads as a file or an error, never a panic or a hang; a file
    // that reads must also yield a melody.
    if let Ok(file) = midi::parse(data) {
        for track in &file.tracks {
            let _ = sing::melody(track);
        }
    }
});

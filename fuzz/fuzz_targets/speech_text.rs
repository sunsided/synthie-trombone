//! Fuzz the text-to-speech front end with arbitrary UTF-8: the terminal and
//! web apps speak whatever the user types.

#![no_main]

use libfuzzer_sys::fuzz_target;
use synthie_trombone::speech::{Prosody, Utterance};

fuzz_target!(|text: &str| {
    // Every text compiles to a finite, non-negative track.
    let utterance = Utterance::from_text(text, &Prosody::default());
    let duration = utterance.duration();
    assert!(
        duration.is_finite() && duration >= 0.0,
        "duration {duration}"
    );
});

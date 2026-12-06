//! Measure F1/F2/F3 of every vowel, for tuning the phoneme table.
//!
//! ```sh
//! cargo run -p synthie-trombone --example formants --release
//! ```

#[path = "support/lpc.rs"]
mod lpc;

use synthie_trombone::{Manner, Phoneme, Trombone};

/// Sample rate of the analysis, in Hz.
const SR: f32 = 16_000.0;

/// Returns the number of samples in `seconds` at [`SR`].
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "callers pass short positive times, so the count fits in usize"
)]
fn samples(seconds: f32) -> usize {
    (SR * seconds) as usize
}

fn main() {
    println!("       F1    F2    F3");
    for &p in Phoneme::ALL {
        if !matches!(p.manner(), Manner::Vowel) && p != Phoneme::W && p != Phoneme::Y {
            continue;
        }
        let mut t = Trombone::new(SR);
        t.set_frequency(100.0);
        t.set_vibrato(0.0, 0.0);
        t.articulate_phoneme(p);
        t.note_on();
        let mut buf = vec![0.0; samples(0.6)];
        t.render(&mut buf);
        let mut x = vec![0.0; samples(0.5)];
        t.render(&mut x);
        let f = lpc::formants(&x, SR, 4000.0);
        print!("{:<5}", p.symbol());
        for f in f.iter().take(3) {
            print!(" {f:5.0}");
        }
        println!();
    }
}

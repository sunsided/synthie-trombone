//! Property tests: whatever a host does with a voice, its output stays
//! finite, and live MIDI never panics.

use proptest::prelude::*;
use synthie_trombone::{
    Articulation, Constriction, MAX_CONSTRICTIONS, MIN_SAMPLE_RATE, Phoneme, Trombone,
};

/// Samples rendered after each action.
const BLOCK: usize = 256;

/// One thing a host can do to a voice.
#[derive(Clone, Debug)]
enum Action {
    /// Start phonating at a MIDI note.
    NoteOn(f32),
    /// Stop phonating.
    NoteOff,
    /// Move the tongue body.
    Tongue(f32, f32),
    /// Place or release a constriction.
    Constrict(usize, Option<(f32, f32)>),
    /// Open or close the velum.
    Velum(f32),
    /// Set the glottal tenseness.
    Tenseness(f32),
    /// Set the vocal tract length.
    TractLength(f32),
    /// Set the vibrato depth and rate.
    Vibrato(f32, f32),
    /// Set the pitch jitter.
    Jitter(f32),
    /// Set the glide speed.
    Glide(f32),
    /// Move to a phoneme's articulation.
    Articulate(usize),
    /// Move to an arbitrary articulation, with any `f32` in its fields.
    Custom(Articulation),
}

/// Any `f32`, NaN and infinities included, or a value in a playable range.
fn value(range: core::ops::Range<f32>) -> impl Strategy<Value = f32> {
    prop_oneof![any::<f32>(), range]
}

/// One action with arbitrary, partly out-of-range arguments.
fn action() -> impl Strategy<Value = Action> {
    prop_oneof![
        value(20.0..100.0).prop_map(Action::NoteOn),
        Just(Action::NoteOff),
        (value(0.0..50.0), value(0.0..5.0)).prop_map(|(i, d)| Action::Tongue(i, d)),
        (
            0..MAX_CONSTRICTIONS + 2,
            proptest::option::of((value(0.0..50.0), value(0.0..3.0)))
        )
            .prop_map(|(slot, c)| Action::Constrict(slot, c)),
        value(0.0..1.0).prop_map(Action::Velum),
        value(0.0..1.0).prop_map(Action::Tenseness),
        value(0.4..1.8).prop_map(Action::TractLength),
        (value(0.0..0.1), value(0.0..10.0)).prop_map(|(a, hz)| Action::Vibrato(a, hz)),
        value(0.0..3.0).prop_map(Action::Jitter),
        value(0.0..2.0).prop_map(Action::Glide),
        (0..Phoneme::ALL.len()).prop_map(Action::Articulate),
        articulation().prop_map(Action::Custom),
    ]
}

/// Any constriction, NaN and infinities included.
fn constriction() -> impl Strategy<Value = Option<Constriction>> {
    proptest::option::of(
        (value(0.0..50.0), value(-1.0..3.0)).prop_map(|(i, d)| Constriction::new(i, d)),
    )
}

/// An articulation with any `f32` in its fields.
fn articulation() -> impl Strategy<Value = Articulation> {
    (
        proptest::option::of((value(0.0..50.0), value(0.0..5.0))),
        constriction(),
        constriction(),
        value(0.0..1.0),
        any::<bool>(),
        proptest::option::of(value(0.0..1.0)),
    )
        .prop_map(
            |(tongue, constriction, lips, velum, voiced, tenseness)| Articulation {
                tongue,
                constriction,
                lips,
                velum,
                voiced,
                tenseness,
            },
        )
}

/// Apply `action` to `voice`.
fn apply(voice: &mut Trombone, action: &Action) {
    match *action {
        Action::NoteOn(note) => voice.note_on_midi(note),
        Action::NoteOff => voice.note_off(),
        Action::Tongue(index, diameter) => voice.set_tongue(index, diameter),
        Action::Constrict(slot, c) => {
            voice.set_constriction(slot, c.map(|(i, d)| Constriction::new(i, d)));
        }
        Action::Velum(openness) => voice.set_velum(openness),
        Action::Tenseness(tenseness) => voice.set_tenseness(tenseness),
        Action::TractLength(length) => voice.set_tract_length(length),
        Action::Vibrato(amount, hz) => voice.set_vibrato(amount, hz),
        Action::Jitter(amount) => voice.set_jitter(amount),
        Action::Glide(speed) => voice.set_glide(speed),
        Action::Articulate(k) => voice.articulate_phoneme(Phoneme::ALL[k]),
        Action::Custom(ref a) => voice.articulate(a),
    }
}

proptest! {
    /// No sequence of parameter changes, sane or not, makes the voice emit
    /// NaN or infinity, or gives the nose a negative diameter.
    #[test]
    fn output_stays_finite(
        sample_rate in MIN_SAMPLE_RATE..192_000.0,
        actions in proptest::collection::vec(action(), 1..24),
    ) {
        let mut voice = Trombone::new(sample_rate);
        let mut buf = [0.0f32; BLOCK];
        for action in &actions {
            apply(&mut voice, action);
            voice.render(&mut buf);
            prop_assert!(buf.iter().all(|s| s.is_finite()), "after {action:?}");
            prop_assert!(
                voice.nose_diameters().iter().all(|d| *d >= 0.0),
                "nose after {action:?}"
            );
        }
    }
}

/// Live MIDI properties; they need the `midi` feature.
#[cfg(feature = "midi")]
mod midi {
    use super::BLOCK;
    use proptest::prelude::*;
    use synthie::midi::MidiMessage;
    use synthie_trombone::Trombone;
    use synthie_trombone::midi::MidiPlayer;

    proptest! {
        /// Any stream of three-byte messages plays without a panic and
        /// keeps the output finite.
        #[test]
        fn any_message_stream_plays(
            messages in proptest::collection::vec(any::<[u8; 3]>(), 1..64),
        ) {
            let mut voice = Trombone::new(48_000.0);
            let mut player = MidiPlayer::new();
            let mut buf = [0.0f32; BLOCK];
            for bytes in &messages {
                if let Some(message) = MidiMessage::parse(bytes) {
                    player.play(&mut voice, message);
                }
                voice.render(&mut buf);
                prop_assert!(buf.iter().all(|s| s.is_finite()), "after {bytes:?}");
            }
        }
    }
}

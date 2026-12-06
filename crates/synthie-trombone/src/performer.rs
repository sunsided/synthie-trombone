//! A playable instrument: one voice with speech, MIDI and reverb, as the
//! terminal and web apps run it.
//!
//! [`Performer`] owns the rules that both apps share. Speech borrows the
//! voice and gives it back with the instrument settings when it ends. A key,
//! a pad or a played note stops speech first, so the event applies to the
//! instrument and speech cannot undo it later.
//!
//! ```mermaid
//! stateDiagram-v2
//!     Instrument --> Speaking: speak
//!     Speaking --> Instrument: speech ends, restore settings
//!     Speaking --> Instrument: stop_speaking, note_on or a MIDI key, restore settings
//! ```

use synthie::audio::fx::Reverb;
use synthie::midi::MidiMessage;

use crate::midi::MidiPlayer;
use crate::speech::{Speaker, Utterance};
use crate::{Phoneme, Trombone, VoiceSettings};

/// Vibrato rate in Hz for a voice that has no vibrato rate of its own.
const DEFAULT_VIBRATO_HZ: f32 = 5.5;
/// Glide speed of a new [`Trombone`], which the instrument starts with.
const DEFAULT_GLIDE: f32 = 0.1;
/// Gain on the reverb output. It keeps headroom before the clamp to -1..=1.
const OUTPUT_GAIN: f32 = 0.9;
/// Reverb room size of a new performer, from 0 to 1.
const ROOM_SIZE: f32 = 0.55;
/// Reverb damping of a new performer, from 0 to 1.
const ROOM_DAMPING: f32 = 0.45;
/// Reverb wet mix of a new performer, from 0 (dry) to 1 (wet).
const REVERB_MIX: f32 = 0.18;

/// Instrument settings that speech changes and that come back when it ends.
///
/// The velum is not here: [`MidiPlayer::velum`] keeps it, because each
/// articulation of the player also needs it.
#[derive(Clone, Copy, Debug)]
struct Instrument {
    /// Glottal tenseness, from 0 to 1.
    tenseness: f32,
    /// Glide speed: relative pitch change per 512-sample block.
    glide: f32,
    /// Large, slow pitch wobble on or off.
    wobble: bool,
    /// Continuous phonation on or off.
    drone: bool,
}

/// One [`Trombone`] played as an instrument, by a [`Speaker`] and by a
/// [`MidiPlayer`], with a reverb on the output.
///
/// The terminal app and the web app both wrap one performer. The rules:
///
/// - Speech holds the tenseness and the drone. Changes while it speaks are
///   kept and apply when speech ends.
/// - When speech ends or stops, the voice gets back the instrument settings:
///   tenseness, glide, wobble, velum and drone.
/// - A played note, and a MIDI key or pad that goes down or up, stop speech
///   first. Then the event applies to the instrument.
/// - The tenseness, nasality and glide knobs of the [`MidiPlayer`] change
///   the instrument settings, so speech does not undo them.
/// - The vibrato uses the rate of the voice settings, or 5.5 Hz when that
///   rate is 0.
///
/// The performer does not allocate after [`Performer::new`]. Old utterances
/// go back to the caller, which can free them on another thread.
///
/// ```
/// use synthie_trombone::Trombone;
/// use synthie_trombone::performer::Performer;
/// use synthie_trombone::speech::{Prosody, Utterance};
///
/// let mut performer = Performer::new(Trombone::new(48_000.0));
/// let old = performer.speak(Utterance::from_text("Hi.", &Prosody::default()));
/// drop(old);
/// let mut out = [0.0; 480];
/// performer.render(&mut out);
/// assert!(out.iter().all(|s| s.abs() <= 1.0));
/// ```
pub struct Performer {
    /// The vocal tract and glottis that make every sound.
    voice: Trombone,
    /// Plays utterances on `voice`. It is idle when no text plays.
    speaker: Speaker,
    /// Plays `voice` from MIDI controller messages. It also keeps the velum.
    midi: MidiPlayer,
    /// Room reverb on the dry voice output.
    reverb: Reverb,
    /// Reverb wet mix, from 0 (dry) to 1 (wet).
    reverb_mix: f32,
    /// Instrument settings to restore after speech.
    instrument: Instrument,
    /// The speaker was active at the last sample. A change to `false` restores `instrument`.
    was_speaking: bool,
    /// Vibrato rate in Hz of the voice settings. 0 selects [`DEFAULT_VIBRATO_HZ`].
    vibrato_rate: f32,
}

impl Performer {
    /// Makes a performer that plays `voice`.
    ///
    /// The current tenseness of `voice` becomes the instrument tenseness. The
    /// reverb starts with room size 0.55, damping 0.45 and wet mix 0.18.
    /// This allocates the reverb buffers.
    #[must_use]
    pub fn new(voice: Trombone) -> Self {
        let mut reverb = Reverb::new();
        reverb.set_params(ROOM_SIZE, ROOM_DAMPING);
        let instrument = Instrument {
            tenseness: voice.tenseness(),
            glide: DEFAULT_GLIDE,
            wobble: false,
            drone: false,
        };

        Self {
            voice,
            speaker: Speaker::new(),
            midi: MidiPlayer::new(),
            reverb,
            reverb_mix: REVERB_MIX,
            instrument,
            was_speaking: false,
            vibrato_rate: 0.0,
        }
    }

    /// The voice, for display.
    #[must_use]
    pub fn voice(&self) -> &Trombone {
        &self.voice
    }

    /// The voice, for changes that speech and the instrument settings do not hold.
    ///
    /// Use it for pitch, tongue, constrictions, tract length and jitter.
    /// Use the setters of the performer for tenseness, velum, vibrato,
    /// wobble and drone, so that speech does not undo them.
    pub fn voice_mut(&mut self) -> &mut Trombone {
        &mut self.voice
    }

    /// The speaker, for the speech progress.
    #[must_use]
    pub fn speaker(&self) -> &Speaker {
        &self.speaker
    }

    /// Stops speech, sets the pitch to a fractional MIDI note and starts to phonate.
    ///
    /// Returns the utterance that speech stopped, if any.
    #[must_use = "the old utterance must be freed: drop it or send it away from the audio thread"]
    pub fn note_on(&mut self, note: f32) -> Option<Utterance> {
        let old = self.stop_speaking();
        self.voice.set_note(note);
        self.voice.note_on();

        old
    }

    /// Plays one MIDI controller message.
    ///
    /// A key or a pad stops speech first, when it goes down and when it comes
    /// up, because it changes the voice. Knob changes to tenseness, nasality
    /// and glide become instrument settings. Returns the utterance that
    /// speech stopped, if any.
    #[must_use = "the old utterance must be freed: drop it or send it away from the audio thread"]
    pub fn midi(&mut self, message: MidiMessage) -> Option<Utterance> {
        let old = if matches!(
            message,
            MidiMessage::NoteOn { .. } | MidiMessage::NoteOff { .. }
        ) {
            self.stop_speaking()
        } else {
            None
        };

        self.midi.play(&mut self.voice, message);
        self.keep_knob_settings();

        old
    }

    /// Shapes the tract for `phoneme` and keeps the velum at least as open as the instrument velum.
    pub fn articulate(&mut self, phoneme: Phoneme) {
        self.midi
            .articulate(&mut self.voice, &phoneme.articulation());
    }

    /// Sets the instrument velum, from 0 (closed) to 1 (open).
    pub fn set_velum(&mut self, openness: f32) {
        self.midi.set_velum(&mut self.voice, openness);
    }

    /// Sets the instrument tenseness, from 0 to 1. Speech holds it until it ends.
    pub fn set_tenseness(&mut self, tenseness: f32) {
        self.instrument.tenseness = tenseness;
        if !self.speaker.is_speaking() {
            self.voice.set_tenseness(tenseness);
        }
    }

    /// Sets the vibrato depth (relative pitch).
    ///
    /// The rate is the one of the last [`Performer::set_voice`] settings, or
    /// 5.5 Hz when that rate is 0, so that the depth always has an effect.
    pub fn set_vibrato(&mut self, amount: f32) {
        self.voice
            .set_vibrato(amount, vibrato_hz(self.vibrato_rate));
    }

    /// Turns the large, slow pitch wobble on or off.
    pub fn set_wobble(&mut self, on: bool) {
        self.instrument.wobble = on;
        self.voice.set_wobble(on);
    }

    /// Turns continuous phonation on or off. Speech holds it until it ends.
    pub fn set_drone(&mut self, on: bool) {
        self.instrument.drone = on;
        if !self.speaker.is_speaking() {
            self.voice.set_always_voice(on);
        }
    }

    /// Sets the reverb wet mix. The value is clamped to 0 (dry) to 1 (wet).
    pub fn set_reverb(&mut self, mix: f32) {
        self.reverb_mix = mix.clamp(0.0, 1.0);
    }

    /// Sets the reverb room size and damping, each from 0 to 1.
    pub fn set_room(&mut self, size: f32, damping: f32) {
        self.reverb.set_params(size, damping);
    }

    /// Applies voice settings. Their tenseness becomes the instrument tenseness.
    pub fn set_voice(&mut self, settings: &VoiceSettings) {
        settings.apply(&mut self.voice);
        self.instrument.tenseness = settings.tenseness;
        self.vibrato_rate = settings.vibrato_rate;
    }

    /// Starts to speak `utterance` and stops the utterance that plays.
    ///
    /// Returns the old utterance. Free it off the audio thread if the
    /// caller has one.
    #[must_use = "the old utterance must be freed: drop it or send it away from the audio thread"]
    pub fn speak(&mut self, utterance: Utterance) -> Utterance {
        Speaker::prepare(&mut self.voice);
        self.was_speaking = true;

        self.speaker.speak(utterance)
    }

    /// Stops speech and restores the instrument settings.
    ///
    /// Returns the utterance that speech stopped, or `None` if no speech plays.
    #[must_use = "the old utterance must be freed: drop it or send it away from the audio thread"]
    pub fn stop_speaking(&mut self) -> Option<Utterance> {
        if !self.speaker.is_speaking() {
            return None;
        }

        let old = self.speaker.stop(&mut self.voice);
        self.was_speaking = false;
        self.restore_instrument();

        Some(old)
    }

    /// Renders one output sample, from -1 to 1, after the reverb.
    ///
    /// Restores the instrument settings at the sample where speech ends.
    pub fn process(&mut self) -> f32 {
        let dry = self.speaker.process(&mut self.voice);
        if self.was_speaking && !self.speaker.is_speaking() {
            self.was_speaking = false;
            self.restore_instrument();
        }

        (self.reverb.process(dry, self.reverb_mix) * OUTPUT_GAIN).clamp(-1.0, 1.0)
    }

    /// Fills `out` with mono samples from [`Performer::process`].
    pub fn render(&mut self, out: &mut [f32]) {
        for s in out {
            *s = self.process();
        }
    }

    /// Keeps the tenseness and glide that the MIDI knobs set as instrument
    /// settings, and applies the mod wheel depth at the vibrato rate of the voice.
    fn keep_knob_settings(&mut self) {
        if let Some(depth) = self.midi.take_vibrato() {
            self.set_vibrato(depth);
        }

        if let Some(tenseness) = self.midi.take_tenseness() {
            self.instrument.tenseness = tenseness;
        }

        if let Some(glide) = self.midi.take_glide() {
            self.instrument.glide = glide;
        }
    }

    /// Gives the voice back to the instrument after speech.
    ///
    /// Restores the voicing rates, articulation speed, glide, wobble,
    /// tenseness, velum and drone that [`Speaker::prepare`] and speech changed.
    fn restore_instrument(&mut self) {
        let v = &mut self.voice;
        v.reset_voicing_rates();
        v.set_articulation_speed(1.0);
        v.set_glide(self.instrument.glide);
        v.set_wobble(self.instrument.wobble);
        v.set_tenseness(self.instrument.tenseness);
        v.set_velum(self.midi.velum());
        v.set_always_voice(self.instrument.drone);
    }
}

impl core::fmt::Debug for Performer {
    /// Formats the state of the performer. The reverb has no `Debug` output, so it is left out.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Performer")
            .field("voice", &self.voice)
            .field("speaker", &self.speaker)
            .field("midi", &self.midi)
            .field("reverb_mix", &self.reverb_mix)
            .field("instrument", &self.instrument)
            .field("was_speaking", &self.was_speaking)
            .field("vibrato_rate", &self.vibrato_rate)
            .finish_non_exhaustive()
    }
}

/// Returns the vibrato rate in Hz for the voice settings rate `rate`.
///
/// A rate that is not more than 0, or NaN, gives [`DEFAULT_VIBRATO_HZ`].
fn vibrato_hz(rate: f32) -> f32 {
    if rate > 0.0 { rate } else { DEFAULT_VIBRATO_HZ }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::Prosody;

    /// Sample rate of the tests, in Hz.
    const RATE: f32 = 48_000.0;

    /// A performer on a new voice at [`RATE`].
    fn performer() -> Performer {
        Performer::new(Trombone::new(RATE))
    }

    /// Plays raw MIDI bytes and drops the utterance that speech stopped.
    fn send(p: &mut Performer, bytes: &[u8]) {
        let message = MidiMessage::parse(bytes).expect("a channel voice message");
        drop(p.midi(message));
    }

    /// Starts to speak `text` with the default prosody.
    fn say(p: &mut Performer, text: &str) {
        drop(p.speak(Utterance::from_text(text, &Prosody::default())));
    }

    /// Renders `seconds` of output and drops it.
    fn run(p: &mut Performer, seconds: f32) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "The tests use short, positive durations, so the sample count fits in usize."
        )]
        let samples = (seconds * RATE) as usize;
        for _ in 0..samples {
            p.process();
        }
    }

    #[test]
    fn a_nasal_pad_during_speech_keeps_the_velum_open() {
        let mut p = performer();
        say(&mut p, "Hello there, how are you?");
        run(&mut p, 0.1);
        assert!(p.speaker().is_speaking());
        send(&mut p, &[0x99, 47, 100]); // M
        run(&mut p, 0.5);
        assert!(!p.speaker().is_speaking());
        assert!(p.voice().velum() > 0.3, "velum {}", p.voice().velum());
    }

    #[test]
    fn the_tenseness_knob_survives_speech() {
        let mut p = performer();
        send(&mut p, &[0xB0, 72, 127]);
        say(&mut p, "Hi.");
        run(&mut p, 2.0);
        assert!(!p.speaker().is_speaking());
        assert!(
            (p.voice().tenseness() - 1.0).abs() < 1e-6,
            "{}",
            p.voice().tenseness()
        );
    }

    #[test]
    fn the_nasality_knob_survives_speech() {
        let mut p = performer();
        send(&mut p, &[0xB0, 76, 127]);
        say(&mut p, "Hi.");
        run(&mut p, 2.0);
        assert!(p.voice().velum() > 0.95, "velum {}", p.voice().velum());
    }

    #[test]
    fn the_mod_wheel_keeps_the_vibrato_rate_of_the_voice() {
        let mut p = performer();
        p.set_voice(&crate::Preset::Child.into());
        send(&mut p, &[0xB0, 1, 127]);
        assert!(
            (p.voice().vibrato_hz() - 6.0).abs() < f32::EPSILON,
            "the mod wheel sets {} Hz, the Child voice has 6 Hz",
            p.voice().vibrato_hz()
        );
    }

    #[test]
    fn the_glide_knob_survives_speech() {
        let mut p = performer();
        // The drone keeps the voice on, so the pitch glides and does not jump.
        p.set_drone(true);
        send(&mut p, &[0xB0, 77, 0]);
        say(&mut p, "Hi.");
        run(&mut p, 2.0);
        let start = p.voice().frequency();
        p.voice_mut().set_frequency(2.0 * start);
        run(&mut p, 0.05);
        assert!(
            p.voice().frequency() < 1.2 * start,
            "the slow glide moves from {start} Hz to {} Hz",
            p.voice().frequency()
        );
    }

    #[test]
    fn a_ui_setting_during_speech_applies_when_speech_ends() {
        let mut p = performer();
        say(&mut p, "Hi.");
        p.set_tenseness(0.1);
        p.set_drone(true);
        run(&mut p, 2.0);
        assert!((p.voice().tenseness() - 0.1).abs() < 1e-6);
        assert!(p.voice().intensity() > 0.9, "the drone phonates again");
    }

    #[test]
    fn stop_speaking_returns_the_utterance_once() {
        let mut p = performer();
        say(&mut p, "Hello.");
        assert!(p.stop_speaking().is_some_and(|u| !u.is_empty()));
        assert!(p.stop_speaking().is_none());
    }

    #[test]
    fn the_vibrato_rate_falls_back_for_a_voice_without_one() {
        assert!((vibrato_hz(0.0) - DEFAULT_VIBRATO_HZ).abs() < f32::EPSILON);
        assert!((vibrato_hz(f32::NAN) - DEFAULT_VIBRATO_HZ).abs() < f32::EPSILON);
        assert!((vibrato_hz(6.0) - 6.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_output_stays_in_range() {
        let mut p = performer();
        p.set_reverb(2.0);
        say(&mut p, "Hello there.");
        let mut out = [0.0; 2400];
        p.render(&mut out);
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }
}

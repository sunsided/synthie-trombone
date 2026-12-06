//! Live MIDI performance: [`MidiPlayer`] plays a [`Trombone`] from the
//! messages of a MIDI controller, read with [`MidiMessage::parse`].

use synthie::midi::{DRUM_CHANNEL, MOD_WHEEL, MidiMessage, SUSTAIN};

use crate::math::{lerp, powf};
use crate::{
    Articulation, Constriction, Manner, Phoneme, SLOT_LIPS, TONGUE_DIAMETER, TONGUE_INDEX, Trombone,
};

/// Pitch bend range, in semitones either way.
const BEND_RANGE: f32 = 2.0;
/// Vibrato depth with the mod wheel all the way up (relative pitch).
const MAX_VIBRATO: f32 = 0.05;
/// Vibrato rate of the mod wheel, in Hz.
const VIBRATO_HZ: f32 = 5.5;
/// Controller number of the first knob; the eight knobs follow it.
const FIRST_KNOB: u8 = 70;
/// Note of the first drum pad.
const FIRST_PAD: u8 = 36;
/// Tract length range of the tract length knob.
const TRACT_LENGTH: core::ops::RangeInclusive<f32> = 0.5..=1.6;
/// Cell the lip knob narrows.
const LIPS: f32 = 41.0;
/// Lip opening of the lip knob just below fully open.
const LIPS_OPEN: f32 = 1.5;
/// Jitter with the jitter knob all the way up.
const MAX_JITTER: f32 = 2.0;
/// Glide speed range of the glide knob, slowest first; turned on an
/// exponential scale.
const GLIDE: (f32, f32) = (0.01, 1.0);
/// Keys remembered for falling back to; older ones are forgotten.
const MAX_HELD: usize = 16;
/// Controller number of the All Sound Off channel mode message.
const ALL_SOUND_OFF: u8 = 120;
/// Controller number of the All Notes Off channel mode message.
const ALL_NOTES_OFF: u8 = 123;

/// What the pads articulate, first pad first: bank A vowels, bank B
/// consonants.
pub const PADS: [Phoneme; 16] = [
    Phoneme::Iy,
    Phoneme::Ih,
    Phoneme::Eh,
    Phoneme::Ae,
    Phoneme::Aa,
    Phoneme::Ao,
    Phoneme::Uw,
    Phoneme::Er,
    Phoneme::B,
    Phoneme::D,
    Phoneme::G,
    Phoneme::M,
    Phoneme::N,
    Phoneme::Ng,
    Phoneme::L,
    Phoneme::S,
];

/// Plays a [`Trombone`] from live MIDI.
///
/// The layout follows the Akai MPK mini defaults and stays generic MIDI
/// where it can, so other controllers work too:
///
/// | Control | Message | Plays |
/// |---------|---------|-------|
/// | keys | notes, any channel but 10 | the pitch; one voice, so the last key held sings and releasing it falls back to the key held before |
/// | sustain pedal | CC 64 | holds the note after its key comes up |
/// | pitch bend (joystick left/right) | pitch bend | ±2 semitones |
/// | mod wheel (joystick up/down) | CC 1 | vibrato depth |
/// | knobs, bank A | CC 70–73 | tongue position, tongue height, tenseness, jitter |
/// | knobs, bank B | CC 74–77 | tract length, lip opening, nasality, glide speed |
/// | panic | CC 120, CC 123 | releases all keys and the pedal, and stops the note |
/// | pads, bank A | notes 36–43, channel 10 | vowels `IY IH EH AE AA AO UW ER` |
/// | pads, bank B | notes 44–51, channel 10 | consonants `B D G M N NG L S`, held while the pad is down |
///
/// A consonant pad shapes the tract while it is held and returns to the last
/// vowel pad when it comes up, so a stop pad bursts on release: hold `B`,
/// sing, let go for "ba".
///
/// Keeps only fixed-size state and never allocates, so it can run on the
/// audio thread next to the voice it plays.
///
/// ```
/// use synthie::midi::MidiMessage;
/// use synthie_trombone::Trombone;
/// use synthie_trombone::midi::MidiPlayer;
///
/// let mut voice = Trombone::new(48_000.0);
/// let mut player = MidiPlayer::new();
/// // Middle C on channel 1.
/// if let Some(message) = MidiMessage::parse(&[0x90, 60, 100]) {
///    player.play(&mut voice, message);
/// }
/// assert!(voice.is_voiced());
/// ```
#[derive(Clone, Debug, Default)]
pub struct MidiPlayer {
    /// Keys held down, oldest first; `held[..len]` is in use.
    held: [u8; MAX_HELD],
    /// Number of keys held down.
    len: usize,
    /// The sustain pedal is down.
    sustain: bool,
    /// The last key came up while the pedal was down, so the note still
    /// sounds.
    sustained: bool,
    /// Key the pitch follows, held or not.
    note: Option<u8>,
    /// Pitch bend in semitones.
    bend: f32,
    /// Nasality the knob set; articulations open the velum at least this far.
    velum: f32,
    /// Vowel of the last vowel pad, which consonants return to.
    vowel: Option<Phoneme>,
    /// Note of the consonant pad held down.
    consonant: Option<u8>,
    /// Tenseness the knob set last, from 0 to 1. `None` after [`MidiPlayer::take_tenseness`].
    tenseness: Option<f32>,
    /// Glide speed the knob set last. `None` after [`MidiPlayer::take_glide`].
    glide: Option<f32>,
    /// Vibrato depth the mod wheel set last. `None` after [`MidiPlayer::take_vibrato`].
    vibrato: Option<f32>,
}

impl MidiPlayer {
    /// A player with no keys held, no bend and the pedal up.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Play one message on `voice`.
    pub fn play(&mut self, voice: &mut Trombone, message: MidiMessage) {
        match message {
            MidiMessage::NoteOn {
                channel: DRUM_CHANNEL,
                note,
                ..
            } => self.pad_down(voice, note.0),
            MidiMessage::NoteOff {
                channel: DRUM_CHANNEL,
                note,
            } => self.pad_up(voice, note.0),
            MidiMessage::NoteOn { note, .. } => self.key_down(voice, note.0),
            MidiMessage::NoteOff { note, .. } => self.key_up(voice, note.0),
            MidiMessage::PitchBend { value, .. } => {
                self.bend = f32::from(value) / 8192.0 * BEND_RANGE;
                self.retune(voice);
            }
            MidiMessage::ControlChange {
                controller, value, ..
            } => {
                let amount = f32::from(value) / 127.0;
                match controller {
                    MOD_WHEEL => {
                        self.vibrato = Some(amount * MAX_VIBRATO);
                        voice.set_vibrato(amount * MAX_VIBRATO, VIBRATO_HZ);
                    }
                    SUSTAIN => self.set_sustain(voice, value >= 64),
                    ALL_SOUND_OFF | ALL_NOTES_OFF => self.all_notes_off(voice),
                    _ => self.turn_knob(voice, controller, amount),
                }
            }
        }
    }

    /// A key went down: it sings, gliding from the note before.
    fn key_down(&mut self, voice: &mut Trombone, note: u8) {
        self.forget(note);
        if self.len == MAX_HELD {
            self.held.copy_within(1.., 0);
            self.len -= 1;
        }
        self.held[self.len] = note;
        self.len += 1;
        self.note = Some(note);
        self.sustained = false;
        self.retune(voice);
        voice.note_on();
    }

    /// A key came up: fall back to the key held before it, hold on for the
    /// pedal, or stop.
    fn key_up(&mut self, voice: &mut Trombone, note: u8) {
        if !self.forget(note) {
            return;
        }
        if let Some(&top) = self.held[..self.len].last() {
            self.note = Some(top);
            self.retune(voice);
        } else if self.sustain {
            self.sustained = true;
        } else {
            voice.note_off();
        }
    }

    /// Drop `note` from the held keys; `false` if it was not held.
    fn forget(&mut self, note: u8) -> bool {
        let Some(at) = self.held[..self.len].iter().position(|&n| n == note) else {
            return false;
        };
        self.held.copy_within(at + 1..self.len, at);
        self.len -= 1;
        true
    }

    /// Pedal down (`true`) or up; a note it held stops when it comes up.
    fn set_sustain(&mut self, voice: &mut Trombone, down: bool) {
        self.sustain = down;
        if !down && self.sustained {
            self.sustained = false;
            voice.note_off();
        }
    }

    /// Releases all keys and the pedal, and stops the note.
    ///
    /// All Sound Off (CC 120) and All Notes Off (CC 123) call this. A
    /// controller sends them to clear a note that sticks.
    fn all_notes_off(&mut self, voice: &mut Trombone) {
        self.len = 0;
        self.sustain = false;
        self.sustained = false;
        voice.note_off();
    }

    /// Set the voice to the current key plus the bend.
    fn retune(&self, voice: &mut Trombone) {
        if let Some(note) = self.note {
            voice.set_note(f32::from(note) + self.bend);
        }
    }

    /// A pad went down: a vowel moves the tract there, a consonant shapes it
    /// until the pad comes up.
    fn pad_down(&mut self, voice: &mut Trombone, note: u8) {
        let Some(&phoneme) = note
            .checked_sub(FIRST_PAD)
            .and_then(|pad| PADS.get(usize::from(pad)))
        else {
            return;
        };
        if phoneme.manner() == Manner::Vowel {
            self.vowel = Some(phoneme);
            self.consonant = None;
        } else {
            self.consonant = Some(note);
        }
        self.articulate(voice, &phoneme.articulation());
    }

    /// A pad came up: the consonant it held opens into the last vowel.
    fn pad_up(&mut self, voice: &mut Trombone, note: u8) {
        if self.consonant != Some(note) {
            return;
        }
        self.consonant = None;
        let open = Articulation {
            tongue: None,
            constriction: None,
            lips: None,
            velum: 0.0,
            voiced: true,
            tenseness: None,
        };
        let vowel = self.vowel.map_or(open, Phoneme::articulation);
        self.articulate(voice, &vowel);
    }

    /// Velum openness that the nasality knob or [`MidiPlayer::set_velum`] set last.
    ///
    /// The value is from 0 (closed) to 1 (open). Each articulation opens the
    /// velum at least this far.
    #[must_use]
    pub fn velum(&self) -> f32 {
        self.velum
    }

    /// Sets the velum openness of the player and of `voice`, from 0 (closed) to 1 (open).
    ///
    /// Later articulations keep the velum at least this open.
    pub fn set_velum(&mut self, voice: &mut Trombone, openness: f32) {
        self.velum = openness;
        voice.set_velum(openness);
    }

    /// Removes and returns the tenseness that the tenseness knob set.
    ///
    /// Returns `None` if the knob did not move since the last call. A caller
    /// that changes the voice for speech keeps this value to restore it later.
    pub fn take_tenseness(&mut self) -> Option<f32> {
        self.tenseness.take()
    }

    /// Removes and returns the glide speed that the glide knob set.
    ///
    /// Returns `None` if the knob did not move since the last call. A caller
    /// that changes the voice for speech keeps this value to restore it later.
    pub fn take_glide(&mut self) -> Option<f32> {
        self.glide.take()
    }

    /// Removes and returns the vibrato depth that the mod wheel set.
    ///
    /// Returns `None` if the wheel did not move since the last call. The player
    /// sets the vibrato at a fixed 5.5 Hz. A caller with its own vibrato rate
    /// applies the depth again at that rate.
    pub fn take_vibrato(&mut self) -> Option<f32> {
        self.vibrato.take()
    }

    /// Moves `voice` to `a` and keeps the velum at least as open as [`MidiPlayer::velum`].
    pub fn articulate(&self, voice: &mut Trombone, a: &Articulation) {
        voice.articulate(a);
        voice.set_velum(a.velum.max(self.velum));
    }

    /// Knob `controller` turned to `amount` (`0‥1`).
    fn turn_knob(&mut self, voice: &mut Trombone, controller: u8, amount: f32) {
        let (index, diameter) = voice.tongue();
        let span =
            |range: &core::ops::RangeInclusive<f32>| lerp(*range.start(), *range.end(), amount);
        match controller.wrapping_sub(FIRST_KNOB) {
            0 => voice.set_tongue(span(&TONGUE_INDEX), diameter),
            1 => voice.set_tongue(index, span(&TONGUE_DIAMETER)),
            2 => {
                self.tenseness = Some(amount);
                voice.set_tenseness(amount);
            }
            3 => voice.set_jitter(amount * MAX_JITTER),
            4 => voice.set_tract_length(span(&TRACT_LENGTH)),
            5 => voice.set_constriction(
                SLOT_LIPS,
                (amount < 1.0).then(|| Constriction::new(LIPS, amount * LIPS_OPEN)),
            ),
            6 => self.set_velum(voice, amount),
            7 => {
                let speed = GLIDE.0 * powf(GLIDE.1 / GLIDE.0, amount);
                self.glide = Some(speed);
                voice.set_glide(speed);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi_to_hz;

    /// A fresh voice and player.
    fn setup() -> (Trombone, MidiPlayer) {
        (Trombone::new(48_000.0), MidiPlayer::new())
    }

    /// Play raw MIDI bytes.
    fn send(voice: &mut Trombone, player: &mut MidiPlayer, bytes: &[u8]) {
        let message = MidiMessage::parse(bytes).expect("a channel voice message");
        player.play(voice, message);
    }

    /// Whether the voice's target pitch is `note`.
    fn sings(voice: &Trombone, note: f32) -> bool {
        (voice.target_frequency() - midi_to_hz(note)).abs() < 0.01
    }

    #[test]
    fn releasing_a_key_falls_back_to_the_one_held_before() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0x90, 60, 100]);
        send(&mut voice, &mut player, &[0x90, 64, 100]);
        assert!(sings(&voice, 64.0));
        send(&mut voice, &mut player, &[0x80, 64, 0]);
        assert!(sings(&voice, 60.0));
        assert!(voice.is_voiced());
        send(&mut voice, &mut player, &[0x90, 60, 0]);
        assert!(!voice.is_voiced());
    }

    #[test]
    fn a_stray_release_changes_nothing() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0x90, 60, 100]);
        send(&mut voice, &mut player, &[0x80, 62, 0]);
        assert!(voice.is_voiced());
        assert!(sings(&voice, 60.0));
    }

    #[test]
    fn the_pedal_holds_the_note_until_it_comes_up() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0xB0, SUSTAIN, 127]);
        send(&mut voice, &mut player, &[0x90, 60, 100]);
        send(&mut voice, &mut player, &[0x80, 60, 0]);
        assert!(voice.is_voiced());
        send(&mut voice, &mut player, &[0xB0, SUSTAIN, 0]);
        assert!(!voice.is_voiced());
    }

    #[test]
    fn all_notes_off_stops_a_held_and_sustained_note() {
        for controller in [ALL_SOUND_OFF, ALL_NOTES_OFF] {
            let (mut voice, mut player) = setup();
            send(&mut voice, &mut player, &[0xB0, SUSTAIN, 127]);
            send(&mut voice, &mut player, &[0x90, 60, 100]);
            send(&mut voice, &mut player, &[0xB0, controller, 0]);
            assert!(!voice.is_voiced(), "CC {controller} stops the note");
            send(&mut voice, &mut player, &[0x90, 62, 100]);
            send(&mut voice, &mut player, &[0x80, 62, 0]);
            assert!(!voice.is_voiced(), "CC {controller} releases the pedal");
        }
    }

    #[test]
    fn pitch_bend_moves_the_held_note_two_semitones() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0x90, 69, 100]);
        send(&mut voice, &mut player, &[0xE0, 0, 0]);
        assert!(sings(&voice, 67.0));
        send(&mut voice, &mut player, &[0xE0, 0, 64]);
        assert!(sings(&voice, 69.0));
    }

    #[test]
    fn many_held_keys_forget_the_oldest() {
        let (mut voice, mut player) = setup();
        for note in 40..60 {
            send(&mut voice, &mut player, &[0x90, note, 100]);
        }
        assert!(sings(&voice, 59.0));
        send(&mut voice, &mut player, &[0x80, 59, 0]);
        assert!(sings(&voice, 58.0));
    }

    #[test]
    fn the_ng_pad_opens_the_nose_and_closes_the_back_of_the_mouth() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0x99, 49, 100]);
        assert_eq!(
            voice.constriction(0),
            Phoneme::Ng.articulation().constriction
        );
        assert_eq!(PADS[13], Phoneme::Ng);
    }

    #[test]
    fn a_consonant_pad_returns_to_the_vowel_pad() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0x99, 36, 100]); // IY
        assert_eq!(Some(voice.tongue()), Phoneme::Iy.articulation().tongue);
        send(&mut voice, &mut player, &[0x99, 44, 100]); // B
        assert_eq!(
            voice.constriction(0),
            Phoneme::B.articulation().constriction
        );
        send(&mut voice, &mut player, &[0x89, 44, 0]);
        assert_eq!(voice.constriction(0), None);
        assert_eq!(Some(voice.tongue()), Phoneme::Iy.articulation().tongue);
    }

    #[test]
    fn pads_keep_the_nasality_knob() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0xB0, 76, 127]);
        send(&mut voice, &mut player, &[0x99, 40, 100]); // AA
        // The velum moves there over a few blocks.
        let mut buf = [0.0; 480];
        for _ in 0..100 {
            voice.render(&mut buf);
        }
        assert!(voice.velum() > 0.99, "{}", voice.velum());
    }

    #[test]
    fn knobs_span_their_ranges() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0xB0, 70, 0]);
        send(&mut voice, &mut player, &[0xB0, 71, 127]);
        assert_eq!(
            voice.tongue(),
            (*TONGUE_INDEX.start(), *TONGUE_DIAMETER.end())
        );
        send(&mut voice, &mut player, &[0xB0, 72, 127]);
        assert!((voice.tenseness() - 1.0).abs() < 1e-6);
        send(&mut voice, &mut player, &[0xB0, 74, 0]);
        assert!((voice.tract_length() - 0.5).abs() < 1e-6);
        send(&mut voice, &mut player, &[0xB0, 75, 0]);
        assert_eq!(
            voice.constriction(SLOT_LIPS),
            Some(Constriction::new(LIPS, 0.0))
        );
        send(&mut voice, &mut player, &[0xB0, 75, 127]);
        assert_eq!(voice.constriction(SLOT_LIPS), None);
    }

    #[test]
    fn the_player_reports_each_knob_setting_once() {
        let (mut voice, mut player) = setup();
        send(&mut voice, &mut player, &[0xB0, 72, 127]);
        send(&mut voice, &mut player, &[0xB0, 77, 0]);
        assert_eq!(player.take_tenseness(), Some(1.0));
        assert_eq!(player.take_glide(), Some(GLIDE.0));
        assert_eq!(player.take_tenseness(), None);
        assert_eq!(player.take_glide(), None);
    }
}

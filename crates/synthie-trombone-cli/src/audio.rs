//! Audio thread: one [`Trombone`], a [`Speaker`] for typed text, and
//! synthie's reverb. Talks to the UI over bounded channels; the callback
//! never allocates or blocks.

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, bounded};
use synthie::audio::fx::Reverb;
use synthie::midi::MidiMessage;
use synthie_trombone::midi::MidiPlayer;
use synthie_trombone::speech::{Speaker, Utterance};
use synthie_trombone::{Constriction, MAX_CONSTRICTIONS, N, NOSE_LEN, Trombone, VoiceSettings};

/// Samples kept for the oscilloscope.
pub const SCOPE_LEN: usize = 1024;

/// UI → audio commands.
#[derive(Debug)]
pub enum Cmd {
    /// Stops speech, sets the pitch to a fractional MIDI note and starts to phonate.
    NoteOn(f32),
    /// Stops phonation.
    NoteOff,
    /// Sets the pitch to a fractional MIDI note. Phonation does not change.
    Note(f32),
    /// Sets the tongue body to `(index, diameter)`: index in cells, diameter in tract units.
    Tongue(f32, f32),
    /// Sets or clears the constriction in a slot, from 0 to [`MAX_CONSTRICTIONS`] - 1.
    Constriction(usize, Option<Constriction>),
    /// Sets the velum target, from 0 (closed) to 1 (open). The engine keeps it for after speech.
    Velum(f32),
    /// Sets the glottal tenseness, from 0 to 1. Speech holds it until it ends.
    Tenseness(f32),
    /// Sets the vibrato depth (relative pitch) at a fixed 5.5 Hz rate.
    Vibrato(f32),
    /// Turns the large, slow pitch wobble on or off.
    Wobble(bool),
    /// Turns continuous phonation on or off. Speech holds it until it ends.
    Drone(bool),
    /// Sets the reverb wet mix, from 0 (dry) to 1 (wet).
    Reverb(f32),
    /// Applies a voice preset. The preset tenseness becomes the instrument tenseness.
    Voice(VoiceSettings),
    /// Starts to speak an utterance. The old utterance goes back to the UI to be freed.
    Speak(Utterance),
    /// Stops speech and restores the instrument settings.
    StopSpeaking,
    /// A three-byte message from a MIDI controller.
    Midi([u8; 3]),
}

/// Audio → UI state, sent about 60 times a second. `Copy`, so sending it
/// through a bounded channel never allocates.
#[derive(Clone, Copy, Debug)]
pub struct Snapshot {
    /// Current oral tract diameters, glottis to lips.
    pub diameters: [f32; N],
    /// Oral tract diameters that the tract moves towards.
    pub targets: [f32; N],
    /// Recent peak pressure per oral cell. The peak decays slowly.
    pub amplitudes: [f32; N],
    /// Nasal tract diameters, velum to nostrils.
    pub nose: [f32; NOSE_LEN],
    /// Recent peak pressure per nasal cell.
    pub nose_amplitudes: [f32; NOSE_LEN],
    /// Active constriction per slot. `None` marks a free slot.
    pub constrictions: [Option<Constriction>; MAX_CONSTRICTIONS],
    /// Tongue body `(index, diameter)`: index in cells, diameter in tract units.
    pub tongue: (f32, f32),
    /// Current velum openness, from 0 (closed) to 1 (open).
    pub velum: f32,
    /// Glottal intensity, from 0 to 1.
    pub intensity: f32,
    /// Current pitch in Hz, after glide, vibrato and jitter.
    pub frequency: f32,
    /// Glottal target tenseness, from 0 (breathy) to 1 (pressed).
    pub tenseness: f32,
    /// Segment index while speaking.
    pub speaking: Option<usize>,
    /// The last [`SCOPE_LEN`] output samples, oldest first.
    pub scope: [f32; SCOPE_LEN],
    /// Output peak level with a slow decay, from 0 to 1.
    pub level: f32,
}

impl Snapshot {
    /// Copies the display state out of the voice, the speaker and the scope.
    ///
    /// The engine calls this on the audio thread. It does not allocate.
    pub(crate) fn capture(voice: &Trombone, speaker: &Speaker, scope: &Scope) -> Self {
        let mut constrictions = [None; MAX_CONSTRICTIONS];
        for (k, c) in constrictions.iter_mut().enumerate() {
            *c = voice.constriction(k);
        }
        Self {
            diameters: *voice.diameters(),
            targets: *voice.target_diameters(),
            amplitudes: *voice.amplitudes(),
            nose: *voice.nose_diameters(),
            nose_amplitudes: *voice.nose_amplitudes(),
            constrictions,
            tongue: voice.tongue(),
            velum: voice.velum(),
            intensity: voice.intensity(),
            frequency: voice.frequency(),
            tenseness: voice.tenseness(),
            speaking: speaker.current().map(|(i, _)| i),
            scope: scope.ordered(),
            level: scope.level,
        }
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self::capture(&Trombone::new(48_000.0), &Speaker::new(), &Scope::default())
    }
}

/// Ring buffer of the last output samples, plus a peak meter.
pub(crate) struct Scope {
    /// Sample ring. `pos` is the next write index.
    buf: [f32; SCOPE_LEN],
    /// Next write index into `buf`, from 0 to [`SCOPE_LEN`] - 1. It also marks the oldest sample.
    pos: usize,
    /// Peak of the absolute sample value. It decays by 0.9995 per sample.
    level: f32,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            buf: [0.0; SCOPE_LEN],
            pos: 0,
            level: 0.0,
        }
    }
}

impl Scope {
    /// Writes one output sample and updates the peak level.
    pub(crate) fn push(&mut self, s: f32) {
        self.buf[self.pos] = s;
        self.pos = (self.pos + 1) % SCOPE_LEN;
        self.level = (self.level * 0.9995).max(s.abs());
    }

    /// Returns the ring contents, oldest sample first.
    fn ordered(&self) -> [f32; SCOPE_LEN] {
        let mut out = [0.0; SCOPE_LEN];
        let (a, b) = self.buf.split_at(self.pos);
        out[..b.len()].copy_from_slice(b);
        out[b.len()..].copy_from_slice(a);
        out
    }
}

/// Instrument settings to restore after speaking.
struct Instrument {
    /// Glottal tenseness, from 0 to 1.
    tenseness: f32,
    /// Velum target, from 0 (closed) to 1 (open).
    velum: f32,
    /// Large, slow pitch wobble on or off.
    wobble: bool,
    /// Speech turns the drone off while it talks; restored afterwards.
    drone: bool,
}

/// State of the audio callback. The cpal stream owns it and calls [`Engine::render`].
struct Engine {
    /// The synthesized vocal tract.
    voice: Trombone,
    /// Plays typed text on `voice`.
    speaker: Speaker,
    /// Maps MIDI controller messages to `voice`.
    midi: MidiPlayer,
    /// Reverb on the dry voice output.
    reverb: Reverb,
    /// Reverb wet mix, from 0 (dry) to 1 (wet).
    reverb_mix: f32,
    /// Instrument settings to restore after speech.
    instrument: Instrument,
    /// The speaker was active at the last sample. A change to `false` restores `instrument`.
    was_speaking: bool,
    /// Recent output samples for the oscilloscope.
    scope: Scope,
    /// Samples between two snapshots, about the sample rate / 60.
    snapshot_every: usize,
    /// Samples since the last snapshot.
    since_snapshot: usize,
    /// Commands from the UI.
    cmd_rx: Receiver<Cmd>,
    /// Snapshots to the UI. A full channel drops the snapshot.
    snap_tx: Sender<Snapshot>,
    /// Old utterances back to the UI thread, which frees them.
    trash_tx: Sender<Utterance>,
}

impl Engine {
    /// Makes an engine with the start settings: 110 Hz, tenseness 0.6, reverb mix 0.18.
    fn new(
        sample_rate: f32,
        cmd_rx: Receiver<Cmd>,
        snap_tx: Sender<Snapshot>,
        trash_tx: Sender<Utterance>,
    ) -> Self {
        let mut reverb = Reverb::new();
        reverb.set_params(0.55, 0.45);
        let mut voice = Trombone::new(sample_rate);
        voice.set_frequency(110.0);
        voice.set_tenseness(0.6);

        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "The sample rate is positive and less than 2^24 Hz, so the quotient fits in usize."
        )]
        let snapshot_every = (sample_rate / 60.0) as usize;

        Self {
            voice,
            speaker: Speaker::new(),
            midi: MidiPlayer::new(),
            reverb,
            reverb_mix: 0.18,
            instrument: Instrument {
                tenseness: 0.6,
                velum: 0.0,
                wobble: false,
                drone: false,
            },
            was_speaking: false,
            scope: Scope::default(),
            snapshot_every,
            since_snapshot: 0,
            cmd_rx,
            snap_tx,
            trash_tx,
        }
    }

    /// Applies one UI command to the voice. Runs on the audio thread and does not block.
    fn apply(&mut self, cmd: Cmd) {
        let v = &mut self.voice;
        match cmd {
            Cmd::NoteOn(note) => {
                self.stop_speaking();
                let v = &mut self.voice;
                v.set_note(note);
                v.note_on();
            }
            Cmd::NoteOff => v.note_off(),
            Cmd::Note(note) => v.set_note(note),
            Cmd::Tongue(i, d) => v.set_tongue(i, d),
            Cmd::Constriction(slot, c) => v.set_constriction(slot, c),
            Cmd::Velum(x) => {
                self.instrument.velum = x;
                v.set_velum(x);
            }
            Cmd::Tenseness(t) => {
                self.instrument.tenseness = t;
                if !self.speaker.is_speaking() {
                    v.set_tenseness(t);
                }
            }
            Cmd::Vibrato(a) => v.set_vibrato(a, 5.5),
            Cmd::Wobble(w) => {
                self.instrument.wobble = w;
                v.set_wobble(w);
            }
            Cmd::Drone(on) => {
                self.instrument.drone = on;
                if !self.speaker.is_speaking() {
                    v.set_always_voice(on);
                }
            }
            Cmd::Reverb(mix) => self.reverb_mix = mix,
            Cmd::Voice(settings) => {
                settings.apply(v);
                self.instrument.tenseness = settings.tenseness;
            }
            Cmd::Speak(u) => {
                Speaker::prepare(&mut self.voice);
                let old = self.speaker.speak(u);
                self.was_speaking = true;
                // Hand the old track back so it is freed off this thread.
                let _ = self.trash_tx.try_send(old);
            }
            Cmd::StopSpeaking => self.stop_speaking(),
            Cmd::Midi(bytes) => {
                let Some(message) = MidiMessage::parse(&bytes) else {
                    return;
                };
                // Releases too: a key or pad coming up reshapes or silences the voice,
                // which would fight the speaker for it.
                if matches!(
                    message,
                    MidiMessage::NoteOn { .. } | MidiMessage::NoteOff { .. }
                ) {
                    self.stop_speaking();
                }
                self.midi.play(&mut self.voice, message);
            }
        }
    }

    /// Stops speech if it is active and sends the old utterance to the UI thread.
    fn stop_speaking(&mut self) {
        if self.speaker.is_speaking() {
            let old = self.speaker.stop(&mut self.voice);
            let _ = self.trash_tx.try_send(old);
        }
    }

    /// Resets the voice to the instrument settings after speech ends.
    fn restore_instrument(&mut self) {
        let v = &mut self.voice;
        v.reset_voicing_rates();
        v.set_articulation_speed(1.0);
        v.set_glide(0.1);
        v.set_wobble(self.instrument.wobble);
        v.set_tenseness(self.instrument.tenseness);
        v.set_velum(self.instrument.velum);
        v.set_always_voice(self.instrument.drone);
    }

    /// Fills one interleaved output buffer. The cpal callback calls this.
    ///
    /// First applies all queued commands. Then renders one sample per frame and writes it to
    /// all `channels`. Sends a [`Snapshot`] every `snapshot_every` samples.
    fn render(&mut self, data: &mut [f32], channels: usize) {
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            self.apply(cmd);
        }
        for frame in data.chunks_mut(channels) {
            let dry = self.speaker.process(&mut self.voice);
            if self.was_speaking && !self.speaker.is_speaking() {
                self.was_speaking = false;
                self.restore_instrument();
            }
            let s = (self.reverb.process(dry, self.reverb_mix) * 0.9).clamp(-1.0, 1.0);
            frame.fill(s);
            self.scope.push(s);

            self.since_snapshot += 1;
            if self.since_snapshot >= self.snapshot_every {
                self.since_snapshot = 0;
                let snap = Snapshot::capture(&self.voice, &self.speaker, &self.scope);
                let _ = self.snap_tx.try_send(snap);
            }
        }
    }
}

/// Channels the UI keeps.
pub struct Link {
    /// Commands to the audio thread. Capacity 256.
    pub cmd: Sender<Cmd>,
    /// Snapshots from the audio thread, about 60 per second. Capacity 4.
    pub snapshots: Receiver<Snapshot>,
    /// Old utterances from the audio thread. The UI drops them to free them. Capacity 16.
    pub trash: Receiver<Utterance>,
    /// Output sample rate in Hz.
    pub sample_rate: f32,
}

/// Open the default output device and start the engine.
pub fn start() -> Result<(cpal::Stream, Link)> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .context("no default audio output device")?;
    let config = device
        .default_output_config()
        .context("failed to query default output config")?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "Sample rates are less than 2^24 Hz, so f32 holds them exactly."
    )]
    let sample_rate = config.sample_rate() as f32;
    let channels = usize::from(config.channels());
    let stream_config = cpal::StreamConfig {
        channels: config.channels(),
        sample_rate: config.sample_rate(),
        buffer_size: cpal::BufferSize::Default,
    };

    let (cmd_tx, cmd_rx) = bounded(256);
    let (snap_tx, snap_rx) = bounded(4);
    let (trash_tx, trash_rx) = bounded(16);
    let mut engine = Engine::new(sample_rate, cmd_rx, snap_tx, trash_tx);

    let stream = device
        .build_output_stream(
            stream_config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| engine.render(data, channels),
            |_err| {},
            None,
        )
        .context("failed to build output stream")?;
    stream.play().context("failed to start audio stream")?;

    Ok((
        stream,
        Link {
            cmd: cmd_tx,
            snapshots: snap_rx,
            trash: trash_rx,
            sample_rate,
        },
    ))
}

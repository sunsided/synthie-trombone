//! Audio thread: one [`Performer`] plays a [`Trombone`] with speech, MIDI
//! and reverb. Talks to the UI over bounded channels; the callback never
//! allocates or blocks.

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, bounded};
use synthie::midi::MidiMessage;
use synthie_trombone::performer::Performer;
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
    /// Sets the vibrato depth (relative pitch) at the rate of the voice preset, or 5.5 Hz.
    Vibrato(f32),
    /// Turns the large, slow pitch wobble on or off.
    Wobble(bool),
    /// Turns continuous phonation on or off. Speech holds it until it ends.
    Drone(bool),
    /// Sets the reverb wet mix, from 0 (dry) to 1 (wet).
    Reverb(f32),
    /// Sets the tract size: `(length, larynx, lips)`. The tract glides there.
    Size(f32, f32, f32),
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

/// State of the audio callback. The cpal stream owns it and calls [`Engine::render`].
struct Engine {
    /// The voice with speech, MIDI and reverb.
    performer: Performer,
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
            performer: Performer::new(voice),
            scope: Scope::default(),
            snapshot_every,
            since_snapshot: 0,
            cmd_rx,
            snap_tx,
            trash_tx,
        }
    }

    /// Applies one UI command to the performer. Runs on the audio thread and does not block.
    fn apply(&mut self, cmd: Cmd) {
        let p = &mut self.performer;
        match cmd {
            Cmd::NoteOn(note) => {
                let old = p.note_on(note);
                self.trash(old);
            }
            Cmd::NoteOff => p.voice_mut().note_off(),
            Cmd::Note(note) => p.voice_mut().set_note(note),
            Cmd::Tongue(i, d) => p.voice_mut().set_tongue(i, d),
            Cmd::Constriction(slot, c) => p.voice_mut().set_constriction(slot, c),
            Cmd::Velum(x) => p.set_velum(x),
            Cmd::Tenseness(t) => p.set_tenseness(t),
            Cmd::Vibrato(a) => p.set_vibrato(a),
            Cmd::Wobble(w) => p.set_wobble(w),
            Cmd::Drone(on) => p.set_drone(on),
            Cmd::Reverb(mix) => p.set_reverb(mix),
            Cmd::Size(length, larynx, lips) => {
                let v = p.voice_mut();
                v.set_tract_length(length);
                v.set_larynx(larynx);
                v.set_lips(lips);
            }
            Cmd::Voice(settings) => p.set_voice(&settings),
            Cmd::Speak(u) => {
                let old = p.speak(u);
                self.trash(Some(old));
            }
            Cmd::StopSpeaking => {
                let old = p.stop_speaking();
                self.trash(old);
            }
            Cmd::Midi(bytes) => {
                let old = MidiMessage::parse(&bytes).and_then(|message| p.midi(message));
                self.trash(old);
            }
        }
    }

    /// Sends an old utterance to the UI thread, which frees it.
    ///
    /// A full channel drops the utterance here. That frees it on the audio
    /// thread, which only occurs when the UI stops to read the channel.
    fn trash(&self, old: Option<Utterance>) {
        if let Some(old) = old {
            let _ = self.trash_tx.try_send(old);
        }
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
            let s = self.performer.process();
            frame.fill(s);
            self.scope.push(s);

            self.since_snapshot += 1;
            if self.since_snapshot >= self.snapshot_every {
                self.since_snapshot = 0;
                let p = &self.performer;
                let snap = Snapshot::capture(p.voice(), p.speaker(), &self.scope);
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

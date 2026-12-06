//! `synthie-trombone sing`: sing the melody of a MIDI file.
//!
//! Lyrics come from the file's lyric events (karaoke files work too) or from
//! a text file given with `--lyrics`: whitespace separates words, `-` splits
//! a word into syllables, and a lone `_` holds a vowel over one more note.

use anyhow::{Context, Result, bail};
use clap::Args;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use synthie::audio::fx::Reverb;
use synthie_trombone::midi::{self, MidiFile};
use synthie_trombone::sing::{self, SingOptions};
use synthie_trombone::speech::{Speaker, Utterance};
use synthie_trombone::{Preset, Trombone, VoiceSettings, normalize};

/// Sing a MIDI melody.
#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is one independent command-line switch"
)]
pub struct SingArgs {
    /// The MIDI file (.mid, .kar).
    pub midi: PathBuf,
    /// List the file's tracks and exit.
    #[arg(long)]
    pub list: bool,
    /// Track to sing (see --list); defaults to the first track with lyrics.
    #[arg(long)]
    pub track: Option<usize>,
    /// Lyrics text file to use instead of the MIDI's lyric events.
    #[arg(long)]
    pub lyrics: Option<PathBuf>,
    /// Start at this time in the MIDI file, in seconds.
    #[arg(long, default_value_t = 0.0)]
    pub from: f64,
    /// Stop at this time in the MIDI file, in seconds.
    #[arg(long)]
    pub until: Option<f64>,
    /// Semitones to shift the melody by.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    pub transpose: f32,
    /// Tempo factor (2 sings twice as fast).
    #[arg(long, default_value_t = 1.0)]
    pub tempo: f32,
    /// Seconds of pitch slide into each note; 0 jumps.
    #[arg(long, default_value_t = 0.0)]
    pub portamento: f32,
    /// Voice preset.
    #[arg(long, default_value = "android")]
    pub voice: String,
    /// Throat length relative to the native tract (overrides the preset).
    #[arg(long)]
    pub tract: Option<f32>,
    /// Larynx height, -1 (raised) to 1 (lowered); lowering darkens the voice.
    #[arg(long, allow_hyphen_values = true)]
    pub larynx: Option<f32>,
    /// Lip protrusion, 0 (neutral) to 1 (pushed forward about 1 cm).
    #[arg(long)]
    pub lips: Option<f32>,
    /// Glottal tenseness, 0..1 (overrides the preset).
    #[arg(long)]
    pub tenseness: Option<f32>,
    /// Room reverb amount, 0..1.
    #[arg(long, default_value_t = 0.12)]
    pub room: f32,
    /// Write a WAV file instead of singing aloud (add --play for both).
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Sing aloud even when writing a WAV file.
    #[arg(long)]
    pub play: bool,
    /// Sample rate of the WAV file (singing aloud uses the device's rate).
    #[arg(long, default_value_t = 48_000)]
    pub rate: u32,
    /// Print the syllables as they map onto notes.
    #[arg(long)]
    pub verbose: bool,
    /// Print the melody notes (numbered, with gaps) in the range and exit;
    /// use it to place `@<seconds>` anchors and `*` skips in the lyrics.
    #[arg(long)]
    pub notes: bool,
    /// Ignore notes below this MIDI key when finding the melody.
    #[arg(long)]
    pub min_key: Option<u8>,
    /// Silence in seconds that ends a phrase when lining up lyrics lines.
    #[arg(long, default_value_t = 0.3)]
    pub gap: f64,
    /// Also write the sung notes, with their syllables, as a new MIDI file.
    #[arg(long)]
    pub export: Option<PathBuf>,
    /// Level of the band (the notes that aren't sung, played by synthie)
    /// against the voice, 0..1.
    #[arg(long, default_value_t = 0.35)]
    pub band: f32,
    /// Sing alone, without the band.
    #[arg(long)]
    pub no_band: bool,
    /// synthie preset for the band (e.g. "music box", "tri pad", "plucky pulse").
    #[arg(long, default_value = "music box")]
    pub band_patch: String,
}

/// Prints one row per track: note count, lyric count, key range and name.
///
/// `run` calls it for `--list`.
fn list(file: &MidiFile) {
    println!("track  notes  lyrics  range     name");
    for (i, t) in file.tracks.iter().enumerate() {
        let range = match (
            t.notes.iter().map(|n| n.key).min(),
            t.notes.iter().map(|n| n.key).max(),
        ) {
            (Some(lo), Some(hi)) => format!("{lo}–{hi}"),
            _ => "–".into(),
        };
        println!(
            "{i:>5}  {:>5}  {:>6}  {range:<8}  {}",
            t.notes.len(),
            t.sung_text().len(),
            t.name.as_deref().unwrap_or("")
        );
    }
}

/// Run the `sing` subcommand.
pub fn run(args: &SingArgs) -> Result<()> {
    let file = read_midi(&args.midi)?;
    if args.list {
        list(&file);
        return Ok(());
    }

    let index = pick_track(&file, args.track)?;
    let lyrics = read_lyrics(args.lyrics.as_ref())?;
    let track = &file.tracks[index];
    let notes = melody_in_range(track, lyrics.as_deref(), args);
    if args.notes {
        print_notes(&notes);
        return Ok(());
    }

    let notes = attach_lyrics(notes, lyrics.as_deref(), args, index)?;
    if args.verbose {
        print_syllables(&notes, args.transpose);
    }

    let settings = voice_settings(args)?;
    let options = SingOptions {
        transpose: args.transpose,
        tempo: args.tempo,
        portamento: args.portamento,
        ..SingOptions::default()
    };
    if let Some(path) = &args.export {
        export(path, &notes)?;
    }

    let (utterance, offset) = sing::compile_timed(&notes, &settings, &options);
    let band = if args.no_band {
        None
    } else {
        Some(Band::new(&track.notes, &notes, args, offset)?)
    };
    let song = Song {
        utterance,
        settings,
        band,
    };
    deliver(args, &song, notes.len(), index)
}

/// Reads and parses the MIDI file at `path`.
///
/// # Errors
///
/// If the file cannot be read or is not a valid MIDI file, returns an error.
fn read_midi(path: &PathBuf) -> Result<MidiFile> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    midi::parse(&bytes).with_context(|| format!("parsing {}", path.display()))
}

/// Returns the index of the track to sing.
///
/// If `wanted` is `None`, returns the first track with notes and lyrics.
/// If no track has lyrics, returns the first track with notes.
///
/// # Errors
///
/// If `wanted` is not a track of `file`, or if `file` has no notes, returns an error.
fn pick_track(file: &MidiFile, wanted: Option<usize>) -> Result<usize> {
    Ok(match wanted {
        Some(i) if i < file.tracks.len() => i,
        Some(i) => bail!(
            "track {i} does not exist; the file has {} (see --list)",
            file.tracks.len()
        ),
        None => file
            .tracks
            .iter()
            .position(|t| !t.notes.is_empty() && !t.sung_text().is_empty())
            .or_else(|| file.tracks.iter().position(|t| !t.notes.is_empty()))
            .context("the file has no notes")?,
    })
}

/// Reads the `--lyrics` text file, if the user gave one.
///
/// # Errors
///
/// If the file cannot be read as UTF-8 text, returns an error.
fn read_lyrics(path: Option<&PathBuf>) -> Result<Option<String>> {
    path.map(|path| {
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
    })
    .transpose()
}

/// Returns the melody of `track` between `--from` and `--until`.
///
/// Notes below `--min-key` go to the band. Without `--min-key`, the first
/// lyrics line sets the floor (see [`voice_floor`]).
fn melody_in_range(
    track: &midi::Track,
    lyrics: Option<&str>,
    args: &SingArgs,
) -> Vec<sing::SungNote> {
    let in_range =
        |n: &sing::SungNote| n.start + 1e-6 >= args.from && args.until.is_none_or(|u| n.start < u);
    let min_key = args
        .min_key
        .or_else(|| voice_floor(track, lyrics?, &in_range, args.gap));
    let mut notes = sing::melody_with(track, &sing::MelodyOptions { min_key });
    notes.retain(in_range);
    notes
}

/// Lines up the `--lyrics` text with `notes`, if the user gave one.
///
/// Track `index` only appears in the error messages.
///
/// # Errors
///
/// If no notes are left, or if no note has a syllable, returns an error.
fn attach_lyrics(
    mut notes: Vec<sing::SungNote>,
    lyrics: Option<&str>,
    args: &SingArgs,
    index: usize,
) -> Result<Vec<sing::SungNote>> {
    if let Some(text) = lyrics {
        notes = sing::align_lines(&notes, text, args.gap);
    }

    if notes.is_empty() {
        bail!(
            "no notes between {}s and {} on track {index}",
            args.from,
            range_end(args.until)
        );
    }

    if notes.iter().all(|n| n.syllable.is_none()) {
        bail!("track {index} has no lyrics in that range; give a lyrics file with --lyrics");
    }

    Ok(notes)
}

/// Returns the end of the `--until` range for messages: `"12.5s"`, or
/// `"the end"` if the user gave no `--until`.
fn range_end(until: Option<f64>) -> String {
    until.map_or_else(|| String::from("the end"), |u| format!("{u}s"))
}

/// Prints each note with its syllable, for `--verbose`.
///
/// `transpose` is in semitones and shifts the printed key.
fn print_syllables(notes: &[sing::SungNote], transpose: f32) {
    for n in notes {
        println!(
            "{:>8.3}s {:>6.3}s  key {:>5.1}  {}",
            n.start,
            n.duration,
            n.key + transpose,
            n.syllable.as_deref().unwrap_or("·")
        );
    }
}

/// Returns the voice of `--voice`, with `--tract`, `--larynx`, `--lips` and
/// `--tenseness` applied.
///
/// # Errors
///
/// If `--voice` names no known preset, returns an error that lists the names.
fn voice_settings(args: &SingArgs) -> Result<VoiceSettings> {
    let preset = Preset::from_name(&args.voice).with_context(|| {
        let names: Vec<_> = Preset::ALL.iter().map(|p| p.name()).collect();
        format!(
            "unknown voice {:?}; try one of {}",
            args.voice,
            names.join(", ")
        )
    })?;
    let mut settings = preset.settings();
    if let Some(t) = args.tract {
        settings.tract_length = t;
    }

    if let Some(l) = args.larynx {
        settings.larynx = l;
    }

    if let Some(l) = args.lips {
        settings.lips = l;
    }

    if let Some(t) = args.tenseness {
        settings.tenseness = t;
    }

    Ok(settings)
}

/// What gets rendered: the voice and, optionally, the band.
struct Song {
    /// The sung phonemes, timed by [`sing::compile_timed`].
    utterance: Utterance,
    /// The voice that sings the utterance.
    settings: VoiceSettings,
    /// The accompaniment. `None` for `--no-band`.
    band: Option<Band>,
}

/// The notes that aren't sung, played by synthie in step with the voice.
struct Band {
    /// (start, duration, key) in render seconds.
    notes: Vec<(f64, f64, u8)>,
    /// The synthie patch that plays every note (`--band-patch`).
    patch: synthie::prelude::SynthParams,
    /// Peak level of the band against the voice, from 0 to 1 (`--band`).
    level: f32,
}

impl Band {
    /// Every note of the track in the sung range that the voice doesn't
    /// sing. Without --until it stops shortly after the last sung note.
    fn new(
        track_notes: &[midi::Note],
        sung: &[sing::SungNote],
        args: &SingArgs,
        offset: f64,
    ) -> Result<Self> {
        use synthie::presets::sid::Preset as Patch;
        let wanted = args.band_patch.to_lowercase().replace(['-', '_'], " ");
        let patch = Patch::ALL
            .iter()
            .find(|p| p.name().to_lowercase() == wanted)
            .with_context(|| {
                let names: Vec<_> = Patch::ALL.iter().map(|p| p.name().to_lowercase()).collect();
                format!(
                    "unknown band patch {:?}; try one of {}",
                    args.band_patch,
                    names.join(", ")
                )
            })?;
        let end = args
            .until
            .or_else(|| sung.last().map(|n| n.start + n.duration + 1.5))
            .unwrap_or(f64::INFINITY);
        let tempo = f64::from(args.tempo.clamp(0.1, 10.0));
        let is_sung = |n: &midi::Note| {
            sung.iter()
                .any(|s| (s.start - n.start).abs() < 1e-3 && (s.key - f32::from(n.key)).abs() < 0.5)
        };
        let notes = track_notes
            .iter()
            .filter(|n| n.start + 1e-6 >= args.from && n.start < end && !is_sung(n))
            .map(|n| {
                let key = midi_key(f32::from(n.key) + args.transpose);
                (n.start / tempo + offset, n.duration / tempo, key)
            })
            .collect();
        Ok(Self {
            notes,
            patch: patch.params(),
            level: args.band.clamp(0.0, 1.0),
        })
    }

    /// End of the last note, in render seconds.
    fn end(&self) -> f64 {
        self.notes.iter().map(|n| n.0 + n.1).fold(0.0, f64::max)
    }

    /// Render the band to `out` (mono) at `rate`.
    ///
    /// `rate` is in Hz. [`render`] checks it with [`check_rate`] first.
    fn render(&self, rate: u32, out: &mut [f32]) {
        use synthie::prelude::{AudioEvent, MidiNote, NUM_CHANNELS, SynthProcessor};
        const BLOCK: usize = 32;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "t is not negative and the render length is limited, so the frame fits in usize"
        )]
        let frame = |t: f64| (t.max(0.0) * f64::from(rate)).round() as usize;

        // Spread the notes over synthie's channels, least busy first, so
        // chords don't steal each other's voices.
        let mut busy: Vec<Vec<f64>> = vec![Vec::new(); NUM_CHANNELS];
        let mut events: Vec<(usize, u8, AudioEvent)> = Vec::new();
        for c in 0..NUM_CHANNELS {
            let ch = channel(c);
            events.push((
                0,
                0,
                AudioEvent::LoadPatchChannel(ch, Box::new(self.patch.clone())),
            ));
        }
        let mut sorted = self.notes.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (start, duration, key) in sorted {
            for ends in &mut busy {
                ends.retain(|&e| e > start);
            }
            let c = (0..NUM_CHANNELS)
                .min_by_key(|&c| busy[c].len())
                .unwrap_or(0);
            busy[c].push(start + duration);
            let ch = channel(c);
            events.push((
                frame(start),
                2,
                AudioEvent::NoteOnChannel(ch, MidiNote(key)),
            ));
            events.push((
                frame(start + duration),
                1,
                AudioEvent::NoteOffChannel(ch, MidiNote(key)),
            ));
        }
        events.sort_by_key(|e| (e.0, e.1));

        #[expect(
            clippy::cast_precision_loss,
            reason = "rate is at most 192 000 Hz (check_rate), so it is exact in f32"
        )]
        let mut synth = SynthProcessor::<NUM_CHANNELS>::new(rate as f32);
        let mut next = 0;
        let mut due = Vec::new();
        for (b, block) in out.chunks_mut(BLOCK).enumerate() {
            let end = (b + 1) * BLOCK;
            due.clear();
            while next < events.len() && events[next].0 < end {
                due.push(events[next].2.clone());
                next += 1;
            }
            synth.process_block(&due, block, 1);
        }
    }
}

/// Returns the synthie channel with number `c`.
///
/// `c` is less than `NUM_CHANNELS`. [`Band::render`] makes sure of this.
#[expect(
    clippy::cast_possible_truncation,
    reason = "c is less than NUM_CHANNELS, which is far below 256"
)]
fn channel(c: usize) -> synthie::prelude::ChannelNo {
    synthie::prelude::ChannelNo(c as u8)
}

/// Rounds a fractional MIDI key to the nearest key from 0 to 127.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is rounded and clamped to 0..=127 first, so it fits in u8"
)]
fn midi_key(key: f32) -> u8 {
    key.round().clamp(0.0, 127.0) as u8
}

/// The bottom of the voice's register, from the first lyrics line: its
/// lowest note minus a fifth, so later phrases may go a little lower. Notes
/// below it are the accompaniment's top line where the singer rests, and go
/// to the band.
fn voice_floor(
    track: &midi::Track,
    lyrics: &str,
    in_range: &dyn Fn(&sing::SungNote) -> bool,
    gap: f64,
) -> Option<u8> {
    let first_line = lyrics.lines().find(|l| !l.trim().is_empty())?;
    let mut notes = sing::melody(track);
    notes.retain(|n| in_range(n));
    let lowest = sing::align_lines(&notes, first_line, gap)
        .iter()
        .map(|n| n.key)
        .fold(f32::INFINITY, f32::min);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is finite and clamped to 0..=127 first, so it fits in u8"
    )]
    let floor = lowest
        .is_finite()
        .then(|| (lowest - 7.0).clamp(0.0, 127.0) as u8);
    if let Some(k) = floor {
        println!("voice register from key {k} up (set --min-key to change)");
    }
    floor
}

/// Write the WAV file and/or sing aloud, as asked.
fn deliver(args: &SingArgs, song: &Song, count: usize, index: usize) -> Result<()> {
    if let Some(path) = &args.output {
        let out = render(song, args.rate, args.room)?;
        write_wav(path, args.rate, &out)?;
        println!(
            "sang {} notes from track {index} ({:.1} s) into {}",
            count,
            seconds(out.len(), args.rate),
            path.display()
        );
    }
    if args.play || args.output.is_none() {
        let player = Player::open()?;
        let out = render(song, player.rate, args.room)?;
        println!(
            "singing {} notes from track {index} ({:.1} s)…",
            count,
            seconds(out.len(), player.rate)
        );
        player.play(out)?;
    }
    Ok(())
}

/// Returns the length of `samples` samples at `rate` Hz, in seconds.
///
/// The value is for display and for the playback deadline. Both can lose
/// a little precision.
#[expect(
    clippy::cast_precision_loss,
    reason = "the value is printed with one decimal place or used for a deadline with 2 s of slack"
)]
fn seconds(samples: usize, rate: u32) -> f32 {
    samples as f32 / rate as f32
}

/// The default audio output, for singing aloud.
struct Player {
    /// The default output device of the default host.
    device: cpal::Device,
    /// The default stream configuration of `device`.
    config: cpal::SupportedStreamConfig,
    /// Sample rate of `config`, in Hz.
    rate: u32,
}

impl Player {
    /// Opens the default audio output with its default configuration.
    ///
    /// # Errors
    ///
    /// If there is no output device, or its configuration is not available, returns an error.
    fn open() -> Result<Self> {
        use cpal::traits::{DeviceTrait, HostTrait};
        let device = cpal::default_host()
            .default_output_device()
            .context("no audio output device; write a WAV file with -o instead")?;
        let config = device
            .default_output_config()
            .context("could not query the audio output")?;
        let rate = config.sample_rate();
        Ok(Self {
            device,
            config,
            rate,
        })
    }

    /// Play `samples` (mono) to the end, then return.
    fn play(self, samples: Vec<f32>) -> Result<()> {
        use cpal::traits::{DeviceTrait, StreamTrait};
        use std::sync::Arc;

        let channels = usize::from(self.config.channels());
        let total = samples.len();
        // A device with a sample rate of 0 gives no valid length; it cannot
        // play anyway, so it gets only the 2 s of slack.
        let length = Duration::try_from_secs_f32(seconds(total, self.rate)).unwrap_or_default();
        let deadline = Instant::now() + length + Duration::from_secs(2);
        let position = Arc::new(AtomicUsize::new(0));
        let cursor = Arc::clone(&position);
        let failed = Arc::new(AtomicBool::new(false));
        let failure = Arc::clone(&failed);
        let stream = self
            .device
            .build_output_stream(
                cpal::StreamConfig {
                    channels: self.config.channels(),
                    sample_rate: self.config.sample_rate(),
                    buffer_size: cpal::BufferSize::Default,
                },
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    let mut i = cursor.load(Ordering::Relaxed);
                    for frame in data.chunks_mut(channels) {
                        frame.fill(samples.get(i).copied().unwrap_or(0.0));
                        i += 1;
                    }
                    cursor.store(i, Ordering::Relaxed);
                },
                move |err| {
                    eprintln!("audio error: {err}");
                    failure.store(true, Ordering::Relaxed);
                },
                None,
            )
            .context("could not open the audio output")?;
        stream.play().context("could not start the audio output")?;
        wait_for_playback(&position, total, &failed, deadline)?;
        // Let the device drain its last buffer.
        std::thread::sleep(Duration::from_millis(250));
        Ok(())
    }
}

/// Waits until the audio callback has played `total` samples.
///
/// `position` is the number of samples that the callback has played.
/// `failed` is set by the error callback of the stream.
///
/// # Errors
///
/// If the stream reports an error, or if `deadline` passes before the end,
/// returns an error. Thus a device that stops, for example because it was
/// unplugged, does not make the program wait forever.
fn wait_for_playback(
    position: &AtomicUsize,
    total: usize,
    failed: &AtomicBool,
    deadline: Instant,
) -> Result<()> {
    while position.load(Ordering::Relaxed) < total {
        if failed.load(Ordering::Relaxed) {
            bail!("the audio output failed during playback");
        }

        if Instant::now() > deadline {
            bail!("the audio output stopped before the end of the song");
        }

        std::thread::sleep(Duration::from_millis(50));
    }

    Ok(())
}

/// Pitch class names, from C at index 0 to B at index 11.
const NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Returns the name and octave of the nearest key, for example `C4` for key 60.
#[expect(
    clippy::cast_possible_truncation,
    reason = "MIDI keys are far inside the i32 range"
)]
fn note_name(key: f32) -> String {
    let k = key.round() as i32;
    format!(
        "{}{}",
        NAMES[k.rem_euclid(12) as usize],
        k.div_euclid(12) - 1
    )
}

/// The melody as a numbered list: time, length, pitch, and the silence
/// before each note (phrases start after the longer ones).
fn print_notes(notes: &[sing::SungNote]) {
    println!("    #    start  length  key   gap");
    let mut prev_end: Option<f64> = None;
    for (i, n) in notes.iter().enumerate() {
        let gap = prev_end.map_or(String::new(), |e| {
            let g = n.start - e;
            if g > 0.005 {
                format!("{g:5.2}s")
            } else {
                String::new()
            }
        });
        println!(
            "{i:>5}  {:>6.2}s  {:>5.2}s  {:<4}  {gap}",
            n.start,
            n.duration,
            note_name(n.key)
        );
        prev_end = Some(n.start + n.duration);
    }
}

/// Write the sung notes, starting at zero, as a small MIDI file with lyrics.
fn export(path: &PathBuf, notes: &[sing::SungNote]) -> Result<()> {
    let t0 = notes.first().map_or(0.0, |n| n.start);
    let rows: Vec<(f64, f64, u8, Option<&str>)> = notes
        .iter()
        .map(|n| {
            (
                n.start - t0,
                n.duration,
                midi_key(n.key),
                n.syllable.as_deref(),
            )
        })
        .collect();
    std::fs::write(path, midi::write(&rows))
        .with_context(|| format!("writing {}", path.display()))?;
    println!("wrote {} sung notes to {}", rows.len(), path.display());
    Ok(())
}

/// Sample rates accepted for rendering, in Hz.
const RATES: std::ops::RangeInclusive<u32> = 8_000..=192_000;

/// Makes sure that `rate` (in Hz) is in [`RATES`].
///
/// # Errors
///
/// If `rate` is out of range, returns an error.
fn check_rate(rate: u32) -> Result<()> {
    if !RATES.contains(&rate) {
        bail!(
            "sample rate {rate} Hz is out of range ({} to {} Hz)",
            RATES.start(),
            RATES.end()
        );
    }
    Ok(())
}

/// Longest render accepted, in seconds.
const MAX_SECONDS: f64 = 3600.0;

/// Sing `utterance` through a short room, normalised to -1 dBFS.
fn render(song: &Song, rate: u32, room: f32) -> Result<Vec<f32>> {
    // Check the length before allocating: a hostile or broken MIDI file
    // could otherwise ask for an enormous buffer.
    let band_end = song.band.as_ref().map_or(0.0, Band::end);
    let seconds = f64::from(song.utterance.duration()).max(band_end) + 0.6;
    if !seconds.is_finite() || seconds > MAX_SECONDS {
        bail!(
            "the song would be {seconds:.0} s long; the limit is {MAX_SECONDS:.0} s \
             (narrow it with --from/--until)"
        );
    }
    // The rate comes from --rate or the device; bound it too, so the
    // length cap above really bounds the buffer.
    check_rate(rate)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "seconds is finite and at most MAX_SECONDS, and rate is checked, so the count fits in usize"
    )]
    let samples = (seconds * f64::from(rate)).ceil() as usize;
    #[expect(
        clippy::cast_precision_loss,
        reason = "rate is at most 192 000 Hz (check_rate), so it is exact in f32"
    )]
    let sr = rate as f32;
    let mut voice = Trombone::new(sr);
    Speaker::prepare(&mut voice);
    song.settings.apply(&mut voice);
    let mut out = vec![0.0f32; samples];
    let mut speaker = Speaker::new();
    speaker.speak(song.utterance.clone());
    for s in &mut out {
        *s = speaker.process(&mut voice);
    }
    // Level voice and band separately, so --band sets a predictable balance.
    normalize(&mut out, 1.0);
    if let Some(band) = &song.band {
        let mut accompaniment = vec![0.0f32; samples];
        band.render(rate, &mut accompaniment);
        normalize(&mut accompaniment, band.level);
        for (s, a) in out.iter_mut().zip(&accompaniment) {
            *s += a;
        }
    }
    let mut reverb = Reverb::new();
    reverb.set_params(0.35, 0.3);
    for s in &mut out {
        *s = reverb.process(*s, room.clamp(0.0, 1.0));
    }
    normalize(&mut out, 0.89);
    Ok(out)
}

/// 16-bit PCM mono WAV.
fn write_wav(path: &PathBuf, sample_rate: u32, samples: &[f32]) -> Result<()> {
    let data_len = u32::try_from(samples.len() * 2).context("output too long for WAV")?;
    let mut f = std::io::BufWriter::new(
        std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?,
    );
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&(sample_rate * 2).to_le_bytes())?;
    f.write_all(&2u16.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for s in samples {
        f.write_all(&pcm16(*s).to_le_bytes())?;
    }
    f.flush()?;
    Ok(())
}

/// Converts a sample to 16-bit PCM. Values outside -1 to 1 are clipped.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is clamped to -32 767..=32 767 first, so it fits in i16"
)]
fn pcm16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32_767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_ranges_print_as_the_end() {
        assert_eq!(range_end(None), "the end");
        assert_eq!(range_end(Some(30.0)), "30s");
        assert_eq!(range_end(Some(1.5)), "1.5s");
    }

    #[test]
    fn playback_stops_when_the_device_fails() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let failed = AtomicBool::new(true);
        let waited = wait_for_playback(&AtomicUsize::new(0), 10, &failed, deadline);
        assert!(waited.is_err());
    }

    #[test]
    fn playback_stops_at_the_deadline() {
        let failed = AtomicBool::new(false);
        let waited = wait_for_playback(&AtomicUsize::new(0), 10, &failed, Instant::now());
        assert!(waited.is_err());
    }

    #[test]
    fn playback_ends_when_all_samples_play() {
        let failed = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(wait_for_playback(&AtomicUsize::new(10), 10, &failed, deadline).is_ok());
    }

    #[test]
    fn sample_rates_are_bounded() {
        assert!(check_rate(48_000).is_ok());
        assert!(check_rate(0).is_err());
        assert!(check_rate(4_000_000_000).is_err());
    }
}

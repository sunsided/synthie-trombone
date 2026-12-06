//! Throughput of the hot paths: rendering a sung vowel, and baking a
//! sentence of speech. Real-time headroom is the ratio of audio length to
//! the measured time.

use std::hint::black_box;

use criterion::{Criterion, Throughput};
use synthie_trombone::{Phoneme, Preset, Talker, Trombone};

/// Output sample rate of every benchmark.
const SAMPLE_RATE: f32 = 48_000.0;

/// One second of audio at [`SAMPLE_RATE`].
const SECOND: usize = 48_000;

/// Render one second of a sung "ah" at A3.
fn bench_render(criterion: &mut Criterion) {
    let mut voice = Trombone::new(SAMPLE_RATE);
    voice.articulate_phoneme(Phoneme::Aa);
    voice.note_on_midi(57.0);
    let mut buf = vec![0.0f32; SECOND];

    let mut group = criterion.benchmark_group("trombone");
    group.throughput(Throughput::Elements(SECOND as u64));
    group.bench_function("render 1 s", |b| {
        b.iter(|| voice.render(black_box(&mut buf)));
    });
    group.finish();
}

/// Compile and render a short sentence into a buffer.
fn bench_bake(criterion: &mut Criterion) {
    let mut talker = Talker::new(SAMPLE_RATE, Preset::Deep);

    criterion.bench_function("talker bake sentence", |b| {
        b.iter(|| talker.bake(black_box("Stay a while, and listen.")));
    });
}

/// Runs every benchmark in this file with criterion's command-line flags.
fn main() {
    let mut criterion = Criterion::default().configure_from_args();

    bench_render(&mut criterion);
    bench_bake(&mut criterion);
    criterion.final_summary();
}

---
title: Real-time audio
applyTo: "crates/synthie-trombone/src/**,crates/synthie-trombone-cli/src/audio.rs,crates/synthie-trombone-wasm/src/**,web/src/lib/audio/**"
summary: No allocation, locks or panics in the audio path; finite output; sample-rate independence.
---

# Real-time audio

- `Trombone::process`, `Trombone::render`, `Speaker::process` and `MidiPlayer::play` run on
  the audio thread or in the AudioWorklet. They must not allocate, lock, block or do I/O.
  Flag a new `Vec`, `String`, `Box`, `format!` or channel send that can block on this path.
- The CLI audio callback gets commands through bounded `crossbeam_channel`s with
  `try_recv`/`try_send`. Commands are `Copy` or move owned data in. Old utterances go back
  to the UI thread through the trash channel, so the audio thread never frees them.
- Setters take any `f32`. They ignore NaN and infinity and clamp to the documented range.
  A new setter does the same and documents its range and unit.
- The output stays finite for any input. Non-finite state resets itself. The property
  tests in `crates/synthie-trombone/tests/it/` check this. Extend them for new controls.
- The model runs at `INTERNAL_RATE` and resamples. Do not add constants that depend on the
  host sample rate or on the host buffer size.
- Parameters change once per block and interpolate inside the block. A new parameter that
  changes per sample must say why.
- Speech owns the voice while it talks. Live input (keys, mouse, MIDI notes) interrupts it
  first, then plays. Knob and bend messages modulate the voice and do not interrupt.

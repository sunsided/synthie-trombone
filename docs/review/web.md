---
title: Web app and wasm engine
applyTo: "web/**,crates/synthie-trombone-wasm/**"
summary: Main thread and worklet talk only through protocol.ts; the wasm engine mirrors the CLI engine.
---

# Web app and wasm engine

- The main thread and the AudioWorklet talk only through the message types in
  `web/src/lib/audio/protocol.ts`. A new message gets a type there, a case in
  `worklet.ts` and a method on `Engine` in `crates/synthie-trombone-wasm`.
- The wasm `Engine` and the CLI `audio::Engine` apply the same instrument rules (speech
  interrupts, instrument restore after speech, MIDI). A behavior change in one needs the
  same change in the other, or a reason.
- Nothing touches wasm in the worklet before `initSync` runs.
- Audio starts only on a user gesture (`Voice.start`). Web MIDI access is requested after
  that, and a refusal leaves the page working without MIDI.
- Svelte components use Svelte 5 runes. `svelte-check` (`task web:check`, the CI `web`
  job) must pass.
- The page is a static SvelteKit build for GitHub Pages under `BASE_PATH`. Do not add
  server routes.

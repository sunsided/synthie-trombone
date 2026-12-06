# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.0](https://github.com/sunsided/synthie-trombone/compare/v0.3.0...v0.4.0) - 2026-12-06

### Added

- Add larynx height and lip protrusion with live tract length

### Changed

- Compare F0 at each tract size with the native tract
- Skip the F0 peak refinement when the peak is not a strict maximum
- Test that glottal timing does not depend on tract size

## [0.3.0](https://github.com/sunsided/synthie-trombone/compare/v0.2.0...v0.3.0) - 2026-12-06

### Added

- Add a shared Performer for the terminal and web engines

### Changed

- Relicense under EUPL-1.2 OR MIT OR Apache-2.0
- Apply the mod wheel at the vibrato rate of the voice
- Import String in the speech tests for no_std builds
- Run the library unit tests without std in CI
- Stop held notes on MIDI All Notes Off and All Sound Off
- Find the note of each lyric with a binary search
- Test seven- and nine-digit numbers and document track errors
- Scope lint expectations in the examples to the casts that need them
- Split Trombone by concern and break up the MIDI and song parsers
- Split text-to-speech into tokens, spelling, numbers and segments
- Document the synthesis core and justify each lossy cast
- Tighten lints: docs everywhere, no allow, no mod.rs, no unsafe
- Badge the READMEs, use absolute image URLs, set homepage and CLI MSRV
- Draw the signal flow on docs.rs and render-check diagrams
- Fuzz the parsers, property-test the voice, bench rendering
- Record every file's license with REUSE
- Keep the MSRV check off the midi feature
- Give MIDI nasals their own pad and a bank B knob
- Play a voice live from MIDI controllers
- Iterate the nose diameters directly when shaping the nasal cavity

### Fixed

- Fix voice edge cases: sample rate, NaN velum, reset and glide
- Fix MIDI write for late notes and make parsing linear
- Fix phrase-end lengthening, empty words and number reading in speech

### Removed

- Remove the duplicate is_vowel and a dead ER check

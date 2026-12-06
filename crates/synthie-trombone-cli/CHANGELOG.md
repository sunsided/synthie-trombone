# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.2](https://github.com/sunsided/synthie-trombone/compare/synthie-trombone-cli-v0.2.1...synthie-trombone-cli-v0.2.2) - 2026-12-06

### Changed

- Control tract size from the terminal app

## [0.2.1](https://github.com/sunsided/synthie-trombone/compare/synthie-trombone-cli-v0.2.0...synthie-trombone-cli-v0.2.1) - 2026-12-06

### Changed

- Relicense under EUPL-1.2 OR MIT OR Apache-2.0
- Run the terminal audio engine on the shared Performer
- Restore the terminal on every early return from the TUI
- Stop sing playback when the audio device fails
- Document the terminal app and break up its long functions
- Tighten lints: docs everywhere, no allow, no mod.rs, no unsafe
- Badge the READMEs, use absolute image URLs, set homepage and CLI MSRV
- Record every file's license with REUSE
- Let MIDI note releases interrupt speech too
- Give MIDI nasals their own pad and a bank B knob
- Play the web app from MIDI controllers via Web MIDI
- Play the terminal app from MIDI controllers

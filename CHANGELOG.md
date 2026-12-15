# Changelog

All notable changes to streamit-emulation are recorded here. Every change gets
an entry under **Unreleased** as it is made; when a release is cut, that
section is renamed to the release's version and date.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Sections: **Added**, **Changed**, **Fixed**, **Removed**, **Build**.

## [Unreleased]

### Added
- `streamit-emulation` — the facade the StreamIt client uses. Holds the
  libretro buildbot core catalogue:
  - **Stable** channel (default): cores come out of the RetroArch stable
    release's `RetroArch_cores.7z` bundle (pinned to 1.22.2, every offered core
    verified against the real bundle listings for Windows and Linux).
  - **Nightly** channel: per-core zips, verified against each platform's
    nightly index.
  - Archived stable builds for cores libretro no longer publishes
    (DuckStation from 1.10.1, Windows).
  - `extract_from_bundle` takes one core out of a downloaded bundle (pure-Rust
    7z, no external tools). Network access stays in the client.
- `emu-gamedb` — per-game fixes database, keyed by the game id the server
  supplies. Ships the converted PCSX2, DuckStation and Dolphin databases plus
  StreamIt's own overlay (`crates/emu-gamedb/data/`).
- `emu-romfetch` — hash-keyed local ROM cache and progressive range fetcher,
  so disc images can start before they have finished downloading.
- `libretro-host` — libretro core discovery and loading.
- `emu-input` — the input binding vocabulary and device model.
- `emu-input-hid` — controller capability probe and report codecs
  (DualSense adaptive triggers, lightbar, rumble).
- `emu-input-gilrs` — gamepad backend over gilrs.
- This changelog, and the README's crate list.

## [0.1.0] - 2026-08-24

### Added
- `libretro-sys` — hand-written FFI declarations for the libretro API.

# Changelog

All notable changes to streamit-emulation are recorded here. Every change gets
an entry under **Unreleased** as it is made; when a release is cut, that
section is renamed to the release's version and date.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Sections: **Added**, **Changed**, **Fixed**, **Removed**, **Build**.

## [Unreleased]

### Added
- `streamit-emulation::native_config`: a core's own config files and an INI
  editor that keeps comments, order and unknown keys. Dolphin's `Dolphin.ini`
  and `GFX.ini` are described, with where the core keeps them (save folder,
  else `system/dolphin-emu`) and the 82 keys it overwrites from its libretro
  options at every launch, taken from `libretro/dolphin` at `255dd775a`.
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
- `streamit-emulation::core_info`: libretro's core info files for every core
  in `PUBLISHED_CORES`, embedded (`data/core-info/`, copied unmodified from
  `libretro/libretro-core-info` at `949b1ff`, MIT, with the licence alongside
  as `COPYING`) and parsed into `CoreInfo`: name, authors, licence,
  description, extensions, cheat support, and the firmware list with
  known-good MD5s.
- `streamit-emulation::bios`: `check_bios` reports each firmware file as
  present, missing, wrong version (MD5 mismatch) or unreadable, with a
  required/optional summary. Uses `md-5`.
- `streamit-emulation::core_options`: `OptFile`, RetroArch's per-core `.opt`
  format (read and write, with unknown keys kept), plus `core_options_path`
  for RetroArch's `config/<core>/<core>.opt` layout.
- `libretro-host::options`: `probe_core_options` loads a core, records the
  options it declares (`SET_VARIABLES`, `SET_CORE_OPTIONS[_INTL]`,
  `SET_CORE_OPTIONS_V2[_INTL]` with categories, `SET_CORE_OPTIONS_DISPLAY`)
  and unloads it. Only one probe runs at a time per process. Checked against
  real Snes9x, mGBA and SwanStation builds; an ignored test downloads and
  probes Snes9x and mGBA.
- `libretro-sys`: the core-options structs, and the remaining environment
  command numbers the probe answers.
- `emu-gamedb`: `FixesDatabase::game_count`, the number of games with fixes
  on one system.

### Fixed
- `libretro-host`: reading a core's options crashed the whole process for
  Mesen and VBA-M. The probe now follows RetroArch's order (video, audio
  and input callbacks are set after `retro_init`, where Mesen expects
  them), runs `retro_init`/`retro_deinit` only for a core that has not
  declared its options yet (VBA-M's deinit assumes a game was loaded), and
  answers `GET_VARIABLE` with each option's default as every frontend does.
  Checked against all 32 catalogued cores, nightly and 1.22.2 stable, each in
  its own process: none crash.
- `libretro-host`: `examples/probe_core.rs` probes one core and prints what it
  declared; `STREAMIT_PROBE_TRACE=1` prints every step and environment
  command, showing where a crashing core stopped.
- `libretro-sys`: `env::SET_MEMORY_MAPS` now carries libretro's experimental
  flag (`36 | 0x10000`), matching `libretro.h`.

## [0.1.0] - 2026-08-24

### Added
- `libretro-sys` — hand-written FFI declarations for the libretro API.

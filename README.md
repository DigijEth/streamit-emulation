# streamit-emulation

Emulation for [StreamIt](https://github.com/DigijEth/streamit): a Rust
**libretro frontend** with Vulkan/OpenGL rendering, automatic per-game
settings, and ROM identification.

Kept in its own repository, separate from the main app, so it versions and
ships independently.

## Design goals

**Plug and play.** The explicit goal is *not* to be another frontend that
asks you to configure a dozen paths and a hundred settings before anything
runs. ROMs are identified automatically, known-good per-game settings are
applied automatically, and the advanced settings exist for the cases that
need them — not as a prerequisite for the cases that don't.

**Cross platform.** Windows, Linux, and macOS are first-class. Cores load
as `.dll`, `.so`, or `.dylib` as appropriate for the host.

## Architecture

Two distinct layers, often both called "plugins", which behave differently:

| Layer | What it is | How it loads |
|---|---|---|
| This crate | The libretro frontend | A Rust dependency of the StreamIt client, linked at build time (Rust has no stable ABI, so runtime-loading Rust plugins isn't practical) |
| Emulator cores | Standard libretro cores | Real runtime-loaded `.dll`/`.so`/`.dylib`, added by the user |

## On licensing

`libretro.h` is MIT-licensed and explicitly permits use in proprietary and
free software alike, so implementing a frontend against it does **not**
make this project GPL. RetroArch (the reference frontend) is GPLv3, but
none of its code is used here.

Individual **cores** carry their own licenses, frequently GPL. This project
therefore:

- **never bundles or distributes cores** — they're fetched by the user at
  runtime from the official libretro buildbot, or pointed at a local file;
- **never bundles or distributes ROMs, BIOS, or firmware** — cores that
  need a BIOS look in a directory the user populates themselves;
- **never implements ROM acquisition** — no downloader, no ROM scraper, no
  links to ROM sites. Metadata (titles, box art, release dates) is a
  different thing and is fetched normally.

Emulators themselves are settled law (*Sony v. Connectix*, *Sony v. Bleem*).
What gets projects taken down is distributing copyrighted material, which
is why the three rules above are architectural rather than advisory.

Use this with games you legally own, or with homebrew.

## Crates

- `libretro-sys` — raw FFI declarations for the libretro API. Hand-written,
  so no `libretro.h` or bindgen toolchain is needed to build.

_(More landing as the frontend is built out.)_

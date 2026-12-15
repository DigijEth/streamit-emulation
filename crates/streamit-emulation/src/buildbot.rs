//! The libretro buildbot: where official core builds are published.
//!
//! # Two channels, two shapes
//!
//! * **Stable** — each RetroArch release publishes *every* core as one 7z,
//!   `stable/<version>/<platform>/RetroArch_cores.7z` (~230 MB on Windows for
//!   1.22.2). There are no per-core stable downloads, so installing one stable
//!   core means having that bundle once and extracting the one member. The
//!   client caches the bundle ([`StableBundle::cache_file_name`]) so every
//!   later stable install is local.
//! * **Nightly** — each core is its own small zip under
//!   `nightly/<platform>/latest/`, holding exactly `<name>_libretro.<ext>`.
//!   Only the latest build is kept.
//!
//! Stable is the default. Nightly is opt-in.
//!
//! # Why tables instead of "build the URL and hope"
//!
//! A URL for a core that isn't published is a download button that 404s, so
//! every core here was checked against the real bundle listings and nightly
//! `.index` files (December 2026). Gaps that are real:
//!
//! * `duckstation` — withdrawn upstream; in no nightly and no current stable
//!   bundle. It is served from the newest *archived* stable bundle that still
//!   contains it ([`ARCHIVED_STABLE`]), on either channel.
//! * `kronos` — no macOS nightly.
//! * macOS has no stable core bundle at all (stable ships only a .dmg), so
//!   macOS is nightly-only; [`stable_available`] says so.

use std::path::Path;

use libretro_sys::{CORE_EXTENSION, CORE_SUFFIX};

/// Root of the buildbot.
const BUILDBOT_ROOT: &str = "https://buildbot.libretro.com";

/// The RetroArch stable release whose core bundle is used.
///
/// Pinned rather than discovered: the member paths inside a bundle and the
/// set of cores it holds change between releases, and both are verified for
/// this version. Moving to a newer release means re-listing its bundle.
pub const LATEST_STABLE: &str = "1.22.2";

/// Which build of a core to install.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CoreChannel {
    /// The latest RetroArch stable release (from its core bundle).
    #[default]
    Stable,
    /// The latest nightly build (a per-core zip).
    Nightly,
}

/// A platform the buildbot publishes cores for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuildbotPlatform {
    WindowsX86_64,
    LinuxX86_64,
    MacOsX86_64,
    MacOsArm64,
}

impl BuildbotPlatform {
    /// The platform this binary was compiled for, if the buildbot has one.
    ///
    /// `None` elsewhere (32-bit, ARM Linux, BSD…): those exist on the
    /// buildbot in some form but haven't been verified here, and a guessed URL
    /// is worse than an honest "not available".
    pub const fn current() -> Option<Self> {
        if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Some(Self::WindowsX86_64)
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Some(Self::LinuxX86_64)
        } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
            Some(Self::MacOsX86_64)
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            Some(Self::MacOsArm64)
        } else {
            None
        }
    }

    /// The buildbot directory for this platform.
    pub const fn path(self) -> &'static str {
        match self {
            Self::WindowsX86_64 => "windows/x86_64",
            Self::LinuxX86_64 => "linux/x86_64",
            Self::MacOsX86_64 => "apple/osx/x86_64",
            Self::MacOsArm64 => "apple/osx/arm64",
        }
    }

    /// Short form used in cache file names.
    const fn slug(self) -> &'static str {
        match self {
            Self::WindowsX86_64 => "windows-x86_64",
            Self::LinuxX86_64 => "linux-x86_64",
            Self::MacOsX86_64 => "macos-x86_64",
            Self::MacOsArm64 => "macos-arm64",
        }
    }

    const fn extension(self) -> &'static str {
        match self {
            Self::WindowsX86_64 => "dll",
            Self::LinuxX86_64 => "so",
            Self::MacOsX86_64 | Self::MacOsArm64 => "dylib",
        }
    }

    /// Where cores sit inside this platform's stable `RetroArch_cores.7z`,
    /// or `None` when the platform has no stable core bundle.
    const fn stable_cores_dir(self) -> Option<&'static str> {
        match self {
            Self::WindowsX86_64 => Some("RetroArch-Win64/cores/"),
            // The Linux bundle is laid out as an AppImage's portable home.
            Self::LinuxX86_64 => Some(
                "RetroArch-Linux-x86_64/RetroArch-Linux-x86_64.AppImage.home/.config/retroarch/cores/",
            ),
            Self::MacOsX86_64 | Self::MacOsArm64 => None,
        }
    }
}

/// Whether stable cores can be installed on this platform at all.
///
/// `false` on macOS, where the client should present nightly as the only
/// channel rather than offering a choice that cannot work.
pub fn stable_available() -> bool {
    BuildbotPlatform::current().is_some_and(|p| p.stable_cores_dir().is_some())
}

const ALL: &[BuildbotPlatform] = &[
    BuildbotPlatform::WindowsX86_64,
    BuildbotPlatform::LinuxX86_64,
    BuildbotPlatform::MacOsX86_64,
    BuildbotPlatform::MacOsArm64,
];
const NOT_MAC: &[BuildbotPlatform] = &[BuildbotPlatform::WindowsX86_64, BuildbotPlatform::LinuxX86_64];
const NONE: &[BuildbotPlatform] = &[];

/// Every core the catalogue knows: `(name, in LATEST_STABLE bundle, nightly platforms)`.
///
/// "In the stable bundle" applies to every platform that has a bundle
/// (Windows and Linux); both were listed and hold the same set.
pub const PUBLISHED_CORES: &[(&str, bool, &[BuildbotPlatform])] = &[
    // NES
    ("mesen", true, ALL),
    ("nestopia", true, ALL),
    ("fceumm", true, ALL),
    ("quicknes", true, ALL),
    // SNES
    ("snes9x", true, ALL),
    ("bsnes", true, ALL),
    ("bsnes_mercury_accuracy", true, ALL),
    ("snes9x2010", true, ALL),
    // N64
    ("mupen64plus_next", true, ALL),
    ("parallel_n64", true, ALL),
    // Game Boy / Color / Advance
    ("sameboy", true, ALL),
    ("gambatte", true, ALL),
    ("mgba", true, ALL),
    ("vbam", true, ALL),
    ("vba_next", true, ALL),
    // GameCube / Wii
    ("dolphin", true, ALL),
    // PlayStation
    ("swanstation", true, ALL),
    ("duckstation", false, NONE), // archived only — see ARCHIVED_STABLE
    ("mednafen_psx_hw", true, ALL),
    ("mednafen_psx", true, ALL),
    ("pcsx_rearmed", true, ALL),
    ("pcsx2", true, ALL),
    ("ppsspp", true, ALL),
    // Sega
    ("genesis_plus_gx", true, ALL),
    ("picodrive", true, ALL),
    ("blastem", true, ALL),
    ("smsplus", true, ALL),
    ("mednafen_saturn", true, ALL),
    ("kronos", true, NOT_MAC),
    ("yabause", true, ALL),
    ("flycast", true, ALL),
    // Atari
    ("stella", true, ALL),
    ("stella2014", true, ALL),
];

/// A core no longer published, served from an older stable bundle:
/// `(name, platform, release, path of the core inside that release's bundle)`.
///
/// Found by listing every stable bundle, newest first. DuckStation's newest
/// is 1.10.1 on Windows; no Linux stable bundle ever shipped it, so on Linux
/// it is a manual install.
pub const ARCHIVED_STABLE: &[(&str, BuildbotPlatform, &str, &str)] = &[(
    "duckstation",
    BuildbotPlatform::WindowsX86_64,
    "1.10.1",
    "RetroArch-Win64/cores/duckstation_libretro.dll",
)];

/// Where a core's bytes come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreSource {
    /// A per-core nightly zip at `url`, holding `archive_member`.
    NightlyZip,
    /// A member of a stable release's core bundle at `url`.
    StableBundle(StableBundle),
}

/// One file inside a stable `RetroArch_cores.7z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StableBundle {
    /// The RetroArch release, e.g. `1.22.2`.
    pub version: String,
    /// The member's full path inside the 7z.
    pub entry_path: String,
    /// The file name the client should cache the bundle under. Unique per
    /// release and platform, so an archived release's bundle never collides
    /// with the current one.
    pub cache_file_name: String,
    /// `true` when this is an older release used because the core is no
    /// longer published — worth telling the user.
    pub archived: bool,
}

/// Everything needed to download one core and know what to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildbotCore {
    /// The core's short name, e.g. `snes9x`.
    pub short_name: String,
    /// The channel this resolved to. Can differ from the one asked for: a
    /// core with no nightly resolves to its stable build.
    pub channel: CoreChannel,
    /// The file to download: a nightly zip or a stable bundle.
    pub url: String,
    /// The core's file name, e.g. `snes9x_libretro.dll` — the name to save it
    /// under. The same on every channel, so installed-detection works no
    /// matter which channel installed it.
    pub archive_member: String,
    /// How to get the core out of what `url` returns.
    pub source: CoreSource,
}

/// Resolves a core on the default channel: stable where this platform has
/// stable bundles, nightly otherwise (macOS).
pub fn buildbot_core(short_name: &str) -> Option<BuildbotCore> {
    let channel = if stable_available() { CoreChannel::Stable } else { CoreChannel::Nightly };
    buildbot_core_on(short_name, channel)
}

/// Resolves a core on a chosen channel for this platform.
///
/// * `Stable`: the latest stable bundle, else an archived stable bundle,
///   else `None`.
/// * `Nightly`: the nightly zip, else whatever `Stable` resolves to — a core
///   with no nightly (DuckStation) should still be installable.
///
/// `None` means there is nothing to download; offer a manual install.
pub fn buildbot_core_on(short_name: &str, channel: CoreChannel) -> Option<BuildbotCore> {
    buildbot_core_for(short_name, channel, BuildbotPlatform::current()?)
}

/// [`buildbot_core_on`] for an explicit platform.
pub fn buildbot_core_for(
    short_name: &str,
    channel: CoreChannel,
    platform: BuildbotPlatform,
) -> Option<BuildbotCore> {
    let &(_, in_stable, nightly) = PUBLISHED_CORES.iter().find(|(name, ..)| *name == short_name)?;
    let extension = if Some(platform) == BuildbotPlatform::current() {
        CORE_EXTENSION // defer to libretro-sys so the two can't disagree
    } else {
        platform.extension()
    };
    let archive_member = format!("{short_name}{CORE_SUFFIX}.{extension}");

    let nightly_core = || {
        nightly.contains(&platform).then(|| BuildbotCore {
            short_name: short_name.to_string(),
            channel: CoreChannel::Nightly,
            url: format!(
                "{BUILDBOT_ROOT}/nightly/{}/latest/{archive_member}.zip",
                platform.path()
            ),
            archive_member: archive_member.clone(),
            source: CoreSource::NightlyZip,
        })
    };

    let stable_core = || {
        let (version, entry_path, archived) = match platform.stable_cores_dir() {
            Some(dir) if in_stable => {
                (LATEST_STABLE.to_string(), format!("{dir}{archive_member}"), false)
            }
            _ => {
                let &(_, _, version, path) = ARCHIVED_STABLE
                    .iter()
                    .find(|(name, p, ..)| *name == short_name && *p == platform)?;
                (version.to_string(), path.to_string(), true)
            }
        };
        Some(BuildbotCore {
            short_name: short_name.to_string(),
            channel: CoreChannel::Stable,
            url: format!(
                "{BUILDBOT_ROOT}/stable/{version}/{}/RetroArch_cores.7z",
                platform.path()
            ),
            archive_member: archive_member.clone(),
            source: CoreSource::StableBundle(StableBundle {
                cache_file_name: format!("RetroArch_cores-{version}-{}.7z", platform.slug()),
                version,
                entry_path,
                archived,
            }),
        })
    };

    match channel {
        CoreChannel::Stable => stable_core(),
        CoreChannel::Nightly => nightly_core().or_else(stable_core),
    }
}

/// Extracts one core from a downloaded stable bundle.
///
/// Stable bundles are solid 7z archives, so this decodes everything ahead of
/// the member — a few seconds of CPU, no network. Run it off the UI thread.
pub fn extract_from_bundle(bundle: &Path, entry_path: &str) -> Result<Vec<u8>, BundleError> {
    let mut reader = sevenz_rust2::ArchiveReader::open(bundle, sevenz_rust2::Password::empty())
        .map_err(|source| BundleError::Unreadable { source })?;
    let bytes = reader.read_file(entry_path).map_err(|source| BundleError::Missing {
        entry: entry_path.to_string(),
        source,
    })?;
    if bytes.is_empty() {
        return Err(BundleError::Empty { entry: entry_path.to_string() });
    }
    Ok(bytes)
}

/// Why a core couldn't be taken out of a stable bundle.
#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    /// The bundle isn't a readable 7z — usually a truncated download. The
    /// caller should delete the cached file so the next attempt re-downloads.
    #[error("the cached core bundle is damaged or incomplete: {source}")]
    Unreadable { source: sevenz_rust2::Error },
    #[error("the core bundle does not contain {entry}: {source}")]
    Missing { entry: String, source: sevenz_rust2::Error },
    #[error("{entry} in the core bundle is empty")]
    Empty { entry: String },
}

/// Performs the download a [`BuildbotCore`] describes.
///
/// Implemented by the client over its own HTTP stack. Returns the bytes of
/// `archive_member` — unzipped from a nightly zip, or extracted from a
/// (cached) stable bundle via [`extract_from_bundle`].
pub trait CoreFetcher {
    fn fetch(
        &self,
        request: &BuildbotCore,
    ) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use BuildbotPlatform::*;

    #[test]
    fn stable_resolves_to_the_pinned_bundle() {
        let core = buildbot_core_for("snes9x", CoreChannel::Stable, WindowsX86_64).unwrap();
        assert_eq!(core.channel, CoreChannel::Stable);
        assert_eq!(core.archive_member, "snes9x_libretro.dll");
        assert_eq!(
            core.url,
            "https://buildbot.libretro.com/stable/1.22.2/windows/x86_64/RetroArch_cores.7z"
        );
        let CoreSource::StableBundle(bundle) = core.source else { panic!("not a bundle") };
        assert_eq!(bundle.entry_path, "RetroArch-Win64/cores/snes9x_libretro.dll");
        assert_eq!(bundle.cache_file_name, "RetroArch_cores-1.22.2-windows-x86_64.7z");
        assert!(!bundle.archived);
    }

    #[test]
    fn nightly_resolves_to_the_per_core_zip() {
        let core = buildbot_core_for("snes9x", CoreChannel::Nightly, WindowsX86_64).unwrap();
        assert_eq!(core.channel, CoreChannel::Nightly);
        assert_eq!(core.source, CoreSource::NightlyZip);
        assert_eq!(
            core.url,
            "https://buildbot.libretro.com/nightly/windows/x86_64/latest/snes9x_libretro.dll.zip"
        );
    }

    #[test]
    fn the_file_name_is_the_same_on_both_channels() {
        for platform in [WindowsX86_64, LinuxX86_64] {
            let stable = buildbot_core_for("mgba", CoreChannel::Stable, platform).unwrap();
            let nightly = buildbot_core_for("mgba", CoreChannel::Nightly, platform).unwrap();
            assert_eq!(stable.archive_member, nightly.archive_member);
        }
    }

    #[test]
    fn macos_has_no_stable_bundle_but_has_nightlies() {
        assert!(buildbot_core_for("mgba", CoreChannel::Stable, MacOsArm64).is_none());
        let core = buildbot_core_for("mgba", CoreChannel::Nightly, MacOsArm64).unwrap();
        assert_eq!(
            core.url,
            "https://buildbot.libretro.com/nightly/apple/osx/arm64/latest/mgba_libretro.dylib.zip"
        );
        assert!(buildbot_core_for("kronos", CoreChannel::Nightly, MacOsArm64).is_none());
    }

    #[test]
    fn duckstation_comes_from_an_archived_stable_on_either_channel() {
        for channel in [CoreChannel::Stable, CoreChannel::Nightly] {
            let core = buildbot_core_for("duckstation", channel, WindowsX86_64)
                .unwrap_or_else(|| panic!("duckstation on {channel:?}"));
            assert_eq!(core.channel, CoreChannel::Stable);
            let CoreSource::StableBundle(bundle) = &core.source else { panic!() };
            assert!(bundle.archived);
            assert_eq!(bundle.version, "1.10.1");
            assert_eq!(
                core.url,
                "https://buildbot.libretro.com/stable/1.10.1/windows/x86_64/RetroArch_cores.7z"
            );
            assert!(bundle.entry_path.ends_with(&core.archive_member));
            assert_eq!(bundle.cache_file_name, "RetroArch_cores-1.10.1-windows-x86_64.7z");
        }
        // Never shipped in a Linux stable bundle, nor anywhere for macOS.
        for platform in [LinuxX86_64, MacOsArm64] {
            assert!(buildbot_core_for("duckstation", CoreChannel::Stable, platform).is_none());
        }
    }

    /// End-to-end against the real buildbot: downloads the ~230 MB Windows
    /// bundle once into `target/` and extracts a core from it. Ignored by
    /// default; run with `cargo test -p streamit-emulation -- --ignored`.
    #[test]
    #[ignore = "downloads ~230 MB from buildbot.libretro.com"]
    fn extracts_a_core_from_the_real_stable_bundle() {
        let core = buildbot_core_for("snes9x", CoreChannel::Stable, WindowsX86_64).unwrap();
        let CoreSource::StableBundle(bundle) = &core.source else { panic!() };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/bundle-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(&bundle.cache_file_name);
        if !path.is_file() {
            let status = std::process::Command::new("curl")
                .args(["-sSfL", "-o"])
                .arg(&path)
                .arg(&core.url)
                .status()
                .expect("curl");
            assert!(status.success());
        }
        let bytes = extract_from_bundle(&path, &bundle.entry_path).expect("extract");
        assert_eq!(&bytes[..2], b"MZ", "a Windows DLL starts with MZ");
        assert!(bytes.len() > 1_000_000, "snes9x is several MB, got {}", bytes.len());
    }

    #[test]
    fn unknown_cores_resolve_to_none() {
        assert!(buildbot_core_for("not_a_core", CoreChannel::Stable, WindowsX86_64).is_none());
        assert!(buildbot_core_for("not_a_core", CoreChannel::Nightly, WindowsX86_64).is_none());
    }

    #[test]
    fn host_default_uses_the_host_extension() {
        if let Some(core) = buildbot_core("snes9x") {
            assert!(core.archive_member.ends_with(CORE_EXTENSION));
        }
    }
}

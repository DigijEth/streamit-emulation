//! Probes one core's options and prints a one-line summary.
//!
//! `cargo run -p libretro-host --example probe_core -- <core> <system dir> <save dir>`
//!
//! Used to check every catalogued core in its own process: a core that
//! crashes while it initialises takes down only this process, and the exit
//! code says so.

use std::path::PathBuf;

use libretro_host::options::{probe_core_options, ProbeDirs};

fn main() {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(core), Some(system), Some(save)) = (args.next(), args.next(), args.next()) else {
        eprintln!("usage: probe_core <core> <system dir> <save dir>");
        std::process::exit(2);
    };
    match probe_core_options(&core, &ProbeDirs { system, save }) {
        Ok(report) => {
            let visible = report.options.options.iter().filter(|o| o.visible).count();
            println!(
                "OK library={:?} api={:?} options={} visible={} categories={}",
                report.system_info.library_name,
                report.options.api,
                report.options.options.len(),
                visible,
                report.options.categories.len(),
            );
        }
        Err(err) => {
            println!("ERR {err}");
            std::process::exit(1);
        }
    }
}

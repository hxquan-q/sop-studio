#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::error::Error;
use std::ffi::OsString;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command, facts] if command.as_os_str() == sop_studio_desktop::LOOKUP_ARG => {
            sop_studio_desktop::lookup(Path::new(facts))
        }
        _ => sop_studio_desktop::run(),
    }
}

// SPDX-License-Identifier: GPL-3.0-only
// Shared by both executables. These two options must work without Qt or a project.
pub const GPL: &str = include_str!("../LICENSE");

pub fn handle_option() -> bool {
    let Some(option) = std::env::args_os().nth(1) else {
        return false;
    };
    if option == "--license" {
        print!("{GPL}");
    } else if option == "--version" {
        println!(
            "GenJey Studio {} ({}) · GPL-3.0-only",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_NAME")
        );
    } else {
        return false;
    }
    true
}

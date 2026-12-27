//! A ViceHook plugin for typing digits on GTA VI's in-game keypads. See README.md.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "the plugin that uses the driver comes next")
)]

mod driver;
mod grid;

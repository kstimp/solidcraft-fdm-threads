//! SolidCraft command plugin for FDM-printable threads.
//!
//! `core` is pure Rust with no host calls: it validates inputs and plans the SolidCraft
//! commands. `manifest` builds plugin.json from the same input table. `guest` is the Wasm
//! component glue and is only built for wasm32; `bin/fdm-threads.rs` is the command line.

pub mod core;
pub mod manifest;

#[cfg(target_arch = "wasm32")]
mod guest;

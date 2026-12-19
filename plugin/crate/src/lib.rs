//! SolidCraft command plugin for FDM-printable threads.
//!
//! `core` is pure Rust with no host calls: it validates inputs and plans the SolidCraft
//! commands, matching the Python reference generator (`skills/printed-threads/scripts/
//! make_thread_batch.py`). `guest` is the Wasm component glue and is only built for wasm32.

pub mod core;
pub mod manifest;

#[cfg(target_arch = "wasm32")]
mod guest;

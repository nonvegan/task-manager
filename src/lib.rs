//! Everything that needs no Windows: what the collected data looks like and how it is worked out.
//! `cargo test` checks these parts on any system.

pub mod connections;
pub mod graph;
pub mod groups;
pub mod model;
pub mod ntproc;
pub mod pages;
pub mod rates;
pub mod settings;
pub mod smbios;
pub mod startup;
pub mod table;
pub mod text;

#[cfg(windows)]
pub mod sys;

#[cfg(all(windows, feature = "demo"))]
pub mod demo;

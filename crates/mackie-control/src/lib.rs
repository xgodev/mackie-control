//! Responsibility: exposes the Mackie Control bridge.
//! A Mackie Control surface (the M-VAVE SMC-Mixer) driving audio gear through a YAML profile.

pub mod bridge;
pub mod defaults;
pub mod describe;
pub mod drivers;
pub mod editor;
pub mod gui;
pub mod profile;
pub mod protocol;
pub mod run;
pub mod service;
pub mod state;
pub mod surfaces;
pub mod view;

//! The single integration-test binary of `mackie-control`.
//!
//! Every file in this directory is a module of this one binary. A new test file
//! is registered here with a `mod` line; `scripts/validate.sh` fails when one
//! is missing. Shared helpers are declared once here and reached with `use crate::…`.

mod common;

mod bridge;
mod defaults;
mod describe;
mod drivers;
mod editor;
mod protocol;
mod run;
mod script_host;
mod service;
mod state;
mod surface_port;
mod view;

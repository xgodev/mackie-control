//! The single integration-test binary of `mackie-quantum-hd8`.
//!
//! Every file in this directory is a module of this one binary. A new test file
//! is registered here with a `mod` line; `scripts/validate.sh` fails when one
//! is missing. Shared helpers are declared once here and reached with `use crate::…`.

mod client;

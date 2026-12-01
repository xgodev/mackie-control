//! Responsibility: the menu bar icon, the panel it opens and the HUD.

mod app;
mod editing;
mod icon;
pub mod screens;
pub mod shown;

pub use app::{run, Link, Reader};
pub use editing::{EditLink, Save};

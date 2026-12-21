//! Mic Time for Windows. `Controller` owns the engine and its settings and knows
//! nothing about windows or the tray; `shell` around it only shows what it
//! says and passes clicks on.

mod commands;
pub mod controller;
mod icons;
mod place;
pub mod prefs;
pub mod shell;
pub mod view;

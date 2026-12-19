//! Mic it for Windows. `Controller` owns the engine and its settings and knows
//! nothing about windows or the tray; the shell around it only shows what it
//! says and passes clicks on.

pub mod controller;
pub mod view;

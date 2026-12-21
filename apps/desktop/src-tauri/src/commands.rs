//! What the panel can ask for. All run off the window's thread.

use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;

use crate::controller::Controller;
use crate::prefs::{Hotkey, WindowMode};
use crate::shell::{self, Shell};
use crate::view::{OutputView, PhoneView, View};

type Answer<T> = Result<T, String>;

fn say(e: impl ToString) -> String {
    e.to_string()
}

/// What to show now, for a panel that just opened.
#[tauri::command(async)]
pub fn view(shell: State<'_, Shell>) -> View {
    shell.latest()
}

#[tauri::command(async)]
pub fn outputs(c: State<'_, Controller>) -> Answer<Vec<OutputView>> {
    c.outputs().map_err(say)
}

#[tauri::command(async)]
pub fn phones(c: State<'_, Controller>) -> Answer<Vec<PhoneView>> {
    c.phones().map_err(say)
}

#[tauri::command(async)]
pub fn set_muted(c: State<'_, Controller>, muted: bool) {
    c.set_muted(muted);
}

#[tauri::command(async)]
pub fn set_preset(c: State<'_, Controller>, name: &str) -> Answer<()> {
    c.set_preset(name).map_err(say)
}

#[tauri::command(async)]
pub fn set_effect(c: State<'_, Controller>, name: &str, value: &str) -> Answer<()> {
    c.set_effect(name, value).map_err(say)
}

#[tauri::command(async)]
pub fn choose_output(c: State<'_, Controller>, id: &str, allow_speakers: bool) -> Answer<()> {
    c.choose_output(id, allow_speakers).map_err(say)
}

#[tauri::command(async)]
pub fn set_quality(c: State<'_, Controller>, name: &str) -> Answer<()> {
    c.set_quality(name).map_err(say)
}

#[tauri::command(async)]
pub fn disconnect(c: State<'_, Controller>) {
    c.disconnect();
}

#[tauri::command(async)]
pub fn connect(c: State<'_, Controller>) {
    c.connect();
}

#[tauri::command(async)]
pub fn set_window(app: AppHandle, window: WindowMode) -> Answer<()> {
    shell::set_window(&app, window)
}

#[tauri::command(async)]
pub fn set_hotkey(app: AppHandle, hotkey: Hotkey) -> Answer<()> {
    shell::set_hotkey(&app, hotkey)
}

#[tauri::command(async)]
pub fn pair(c: State<'_, Controller>) {
    c.pair();
}

#[tauri::command(async)]
pub fn answer_pairing(c: State<'_, Controller>, matches: bool) {
    c.answer_pairing(matches);
}

#[tauri::command(async)]
pub fn retry(c: State<'_, Controller>) {
    c.retry();
}

#[tauri::command(async)]
pub fn forget(c: State<'_, Controller>, id: &str) -> Answer<()> {
    c.forget(id).map_err(say)
}

#[tauri::command(async)]
pub fn pick_phone(c: State<'_, Controller>, id: &str) {
    c.pick_phone(id);
}

#[tauri::command(async)]
pub fn set_start_with_windows(app: AppHandle, c: State<'_, Controller>, on: bool) -> Answer<()> {
    let start = app.autolaunch();
    let done = if on { start.enable() } else { start.disable() };
    // Show what Windows says, whether or not that worked.
    c.set_start_with_windows(start.is_enabled().unwrap_or(false));
    done.map_err(say)
}

/// The panel's content is this tall, in its own pixels.
#[tauri::command(async)]
pub fn fit(app: AppHandle, height: f64) {
    shell::fit(&app, height);
}

#[tauri::command(async)]
pub fn hide(app: AppHandle) {
    shell::hide(&app);
}

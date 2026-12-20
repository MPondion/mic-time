//! The tray icon and the panel window around the `Controller`.
//!
//! One thread looks at the controller and tells the tray and the panel what
//! changed. Nobody looking means no events, and the panel's WebView asleep.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Rect, RunEvent, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

use crate::controller::{Controller, Options};
use crate::place::{self, Area};
use crate::view::{Screen, Tray, View, tray};
use crate::{commands, icons};

const PANEL: &str = "panel";
const TRAY: &str = "tray";
const WIDTH: f64 = 380.0;
const GAP: f64 = 12.0;
/// Given to the program when Windows starts it: stay in the tray.
const QUIET: &str = "--tray";
/// While somebody is looking, and while nobody is.
const LOOK: Duration = Duration::from_millis(50);
const GLANCE: Duration = Duration::from_millis(250);

/// The window's side of things.
pub struct Shell {
    latest: Mutex<View>,
    visible: AtomicBool,
    /// Asked to open, but the page has not said how tall it is yet.
    opening: AtomicBool,
    hidden_at: Mutex<Option<Instant>>,
    /// Content height, in the panel's own pixels.
    height: Mutex<f64>,
    /// The tray click that is under way started with the panel open.
    closing_click: AtomicBool,
}

impl Shell {
    pub fn latest(&self) -> View {
        self.latest.lock().unwrap().clone()
    }
}

/// A code to compare has to stay up while the person looks at their phone or
/// clicks something else.
fn stays_open(screen: &Screen) -> bool {
    matches!(screen, Screen::Pairing { .. })
}

fn tooltip(v: &View) -> String {
    let state = match tray(v) {
        Tray::Off => "not connected".into(),
        Tray::Waiting => "looking for your phone".into(),
        Tray::Live => format!("live from {}", v.phone.as_deref().unwrap_or("your phone")),
        Tray::Muted => "muted".into(),
    };
    format!("Mic it: {state}")
}

pub fn run() {
    let app = tauri::Builder::default()
        // Has to come first, so a second launch ends before it does anything.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| open(app)))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![QUIET]),
        ))
        .invoke_handler(tauri::generate_handler![
            commands::view,
            commands::outputs,
            commands::phones,
            commands::set_muted,
            commands::set_preset,
            commands::set_effect,
            commands::choose_output,
            commands::set_quality,
            commands::pair,
            commands::answer_pairing,
            commands::retry,
            commands::forget,
            commands::set_start_with_windows,
            commands::fit,
            commands::hide,
        ])
        .setup(|app| {
            let controller = Controller::new(Options::real());
            controller.set_start_with_windows(app.autolaunch().is_enabled().unwrap_or(false));
            app.manage(Shell {
                latest: Mutex::new(controller.view()),
                visible: AtomicBool::new(false),
                opening: AtomicBool::new(false),
                hidden_at: Mutex::new(None),
                height: Mutex::new(480.0),
                closing_click: AtomicBool::new(false),
            });
            app.manage(controller);
            let mute = make_tray(app.handle())?;
            let handle = app.handle().clone();
            std::thread::spawn(move || watch(&handle, &mute));
            if !std::env::args().any(|a| a == QUIET) {
                open(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("start the tray app");
    app.run(|_, event| {
        // Closing the last window is not quitting; Quit gives an exit code.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
}

fn make_tray(app: &AppHandle) -> tauri::Result<MenuItem<tauri::Wry>> {
    let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
    let (show, mute, quit) = (
        item("open", "Open")?,
        item("mute", "Mute")?,
        item("quit", "Quit")?,
    );
    TrayIconBuilder::with_id(TRAY)
        .menu(&Menu::with_items(app, &[&show, &mute, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => open(app),
            "mute" => {
                let c = app.state::<Controller>();
                c.set_muted(!app.state::<Shell>().latest().muted);
            }
            "quit" => {
                hide(app);
                let app = app.clone();
                std::thread::spawn(move || {
                    app.state::<Controller>().shut_down();
                    app.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|icon, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state,
                ..
            } = event
            {
                clicked(icon.app_handle(), button_state);
            }
        })
        .build(app)?;
    Ok(mute)
}

/// Pressing the mouse on the icon takes the focus from an open panel, which
/// hides it. Letting go must then not open it again.
fn clicked(app: &AppHandle, state: MouseButtonState) {
    let shell = app.state::<Shell>();
    match state {
        MouseButtonState::Down => {
            let just_hidden = shell
                .hidden_at
                .lock()
                .unwrap()
                .is_some_and(|at| at.elapsed() < Duration::from_millis(200));
            let open = shell.visible.load(Ordering::Relaxed) || just_hidden;
            shell.closing_click.store(open, Ordering::Relaxed);
        }
        MouseButtonState::Up => {
            if shell.closing_click.swap(false, Ordering::Relaxed) {
                hide(app);
            } else {
                open(app);
            }
        }
    }
}

/// Opens the panel by the tray icon, making the window the first time.
pub fn open(app: &AppHandle) {
    let shell = app.state::<Shell>();
    if let Some(w) = app.get_webview_window(PANEL) {
        if shell.visible.load(Ordering::Relaxed) {
            let _ = w.set_focus();
            return;
        }
        doze(&w, false);
        reveal(app, &w);
        return;
    }
    if shell.opening.swap(true, Ordering::Relaxed) {
        return;
    }
    // Making a WebView inside an event handler deadlocks on Windows.
    let app = app.clone();
    std::thread::spawn(move || {
        let made = WebviewWindowBuilder::new(&app, PANEL, WebviewUrl::default())
            .title("Mic it")
            .inner_size(WIDTH, 480.0)
            .decorations(false)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            // The panel's own colour, for the moment before it is drawn.
            .background_color(if is_light("AppsUseLightTheme") {
                Color(0xf6, 0xf5, 0xf2, 0xff)
            } else {
                Color(0x1a, 0x1a, 0x19, 0xff)
            })
            .visible(false)
            .focused(false)
            .build();
        match made {
            Ok(w) => {
                round_corners(&w);
                let handle = app.clone();
                w.on_window_event(move |event| match event {
                    WindowEvent::Focused(false)
                        if !stays_open(&handle.state::<Shell>().latest().screen) =>
                    {
                        hide(&handle);
                    }
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        hide(&handle);
                    }
                    _ => {}
                });
            }
            Err(e) => {
                eprintln!("cannot make the panel: {e}");
                app.state::<Shell>().opening.store(false, Ordering::Relaxed);
            }
        }
    });
}

/// The panel says how tall its content is. The first time, that is the sign
/// that it has something to show.
pub fn fit(app: &AppHandle, height: f64) {
    if !height.is_finite() {
        return;
    }
    let shell = app.state::<Shell>();
    *shell.height.lock().unwrap() = height.clamp(1.0, 4_000.0);
    let Some(w) = app.get_webview_window(PANEL) else {
        return;
    };
    if shell.opening.swap(false, Ordering::Relaxed) {
        reveal(app, &w);
    } else if shell.visible.load(Ordering::Relaxed) {
        move_to_tray(app, &w);
    }
}

fn reveal(app: &AppHandle, w: &WebviewWindow) {
    let shell = app.state::<Shell>();
    shell.visible.store(true, Ordering::SeqCst);
    // It was told nothing while it was hidden or still opening. Only after
    // `visible` is set, so a change right now cannot fall in between.
    let _ = w.emit("view", shell.latest());
    move_to_tray(app, w);
    let _ = w.show();
    let _ = w.set_focus();
}

pub fn hide(app: &AppHandle) {
    let shell = app.state::<Shell>();
    if !shell.visible.swap(false, Ordering::Relaxed) {
        return;
    }
    *shell.hidden_at.lock().unwrap() = Some(Instant::now());
    if let Some(w) = app.get_webview_window(PANEL) {
        let _ = w.hide();
        doze(&w, true);
    }
}

fn area(position: PhysicalPosition<i32>, size: PhysicalSize<u32>) -> Area {
    Area {
        x: position.x,
        y: position.y,
        width: size.width as i32,
        height: size.height as i32,
    }
}

fn move_to_tray(app: &AppHandle, w: &WebviewWindow) {
    let icon = app
        .tray_by_id(TRAY)
        .and_then(|t| t.rect().ok().flatten())
        .map(|Rect { position, size }| area(position.to_physical(1.0), size.to_physical(1.0)));
    let monitors = app.available_monitors().unwrap_or_default();
    let with_icon = icon.and_then(|i| {
        let (x, y) = i.centre();
        monitors
            .iter()
            .find(|m| area(*m.position(), *m.size()).contains(x, y))
            .cloned()
    });
    let Some(monitor) = with_icon.or_else(|| app.primary_monitor().ok().flatten()) else {
        return;
    };
    let work = area(monitor.work_area().position, monitor.work_area().size);
    // Windows may not say where the icon is: use the usual corner.
    let icon = icon.unwrap_or(Area {
        x: work.x + work.width,
        y: work.y + work.height,
        width: 0,
        height: 0,
    });
    let scale = monitor.scale_factor();
    let real = |n: f64| (n * scale).ceil() as i32;
    let height = *app.state::<Shell>().height.lock().unwrap();
    let p = place::panel(icon, work, (real(WIDTH), real(height)), real(GAP));
    // Position first: moving to a screen with other scaling resizes it.
    let _ = w.set_position(PhysicalPosition::new(p.x, p.y));
    let _ = w.set_size(PhysicalSize::new(p.width as u32, p.height as u32));
}

/// Looks at the engine and passes on what changed.
fn watch(app: &AppHandle, mute: &MenuItem<tauri::Wry>) {
    let (controller, shell) = (app.state::<Controller>(), app.state::<Shell>());
    let mut shown_icon = None;
    let mut shown_tip = String::new();
    let mut shown_mute = false;
    let mut level_was = 0.0;
    let (mut light, mut scale, mut look_again) = (false, 1.0, Instant::now());
    loop {
        let (view, level) = controller.look();
        let before = std::mem::replace(&mut *shell.latest.lock().unwrap(), view.clone());
        let visible = shell.visible.load(Ordering::SeqCst);
        if visible {
            if before != view {
                let _ = app.emit_to(PANEL, "view", &view);
            }
            // Silence is said once.
            if level > 0.0 || level_was > 0.0 {
                let _ = app.emit_to(PANEL, "level", level);
            }
            level_was = level;
        }
        if stays_open(&view.screen) && !stays_open(&before.screen) {
            open(app);
        }

        if Instant::now() >= look_again {
            look_again = Instant::now() + Duration::from_secs(2);
            // The taskbar has its own setting, apart from the apps'.
            light = is_light("SystemUsesLightTheme");
            scale = app
                .primary_monitor()
                .ok()
                .flatten()
                .map_or(1.0, |m| m.scale_factor());
        }
        if let Some(icon) = app.tray_by_id(TRAY) {
            let png = icons::png(tray(&view), light, scale);
            if shown_icon != Some(png.as_ptr()) {
                shown_icon = Some(png.as_ptr());
                let _ = icon.set_icon(Image::from_bytes(png).ok());
            }
            let tip = tooltip(&view);
            if shown_tip != tip {
                let _ = icon.set_tooltip(Some(&tip));
                shown_tip = tip;
            }
        }
        if shown_mute != view.muted {
            shown_mute = view.muted;
            let _ = mute.set_text(if view.muted { "Unmute" } else { "Mute" });
        }
        std::thread::sleep(if visible { LOOK } else { GLANCE });
    }
}

/// Puts the hidden panel's WebView to sleep, or wakes it. Asleep it uses no
/// processor time. Failing only costs a little power.
fn doze(w: &WebviewWindow, asleep: bool) {
    let asked = w.with_webview(move |v| {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
        use webview2_com::TrySuspendCompletedHandler;
        use windows::core::Interface;
        let go = || -> windows::core::Result<()> {
            let controller = v.controller();
            // SAFETY: plain COM calls, on the window's own thread.
            unsafe {
                // Becoming visible also ends the sleep.
                controller.SetIsVisible(!asleep)?;
                if asleep {
                    let web: ICoreWebView2_3 = controller.CoreWebView2()?.cast()?;
                    web.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|r, slept| {
                        if r.is_err() || !slept {
                            eprintln!("the hidden panel did not go to sleep");
                        }
                        Ok(())
                    })))?;
                }
            }
            Ok(())
        };
        if let Err(e) = go() {
            eprintln!("cannot change the panel's sleep: {e}");
        }
    });
    if let Err(e) = asked {
        eprintln!("cannot reach the panel: {e}");
    }
}

/// Windows 11 rounds windows with a frame only, unless asked. Windows 10
/// does not know this and keeps them square.
fn round_corners(w: &WebviewWindow) {
    use windows::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    let Ok(hwnd) = w.hwnd() else { return };
    let round = DWMWCP_ROUND;
    // SAFETY: the window is alive, and the pointer and size describe `round`.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const round).cast(),
            size_of_val(&round) as u32,
        )
    };
}

/// One of Windows' two light or dark settings.
fn is_light(setting: &str) -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::{HSTRING, w};
    let (mut value, mut size) = (0u32, 4u32);
    // SAFETY: the pointers are to `value` and its size in bytes.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            &HSTRING::from(setting),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&raw mut size),
        )
    };
    read.is_ok() && value == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pairing_code_keeps_the_panel_open() {
        assert!(stays_open(&Screen::Pairing {
            phone: "A54".into(),
            code: "123 456".into()
        }));
        for s in [
            Screen::Live,
            Screen::NoPhone,
            Screen::ChooseOutput { missing: None },
            Screen::Failed { why: "x".into() },
        ] {
            assert!(!stays_open(&s), "{s:?}");
        }
    }
}

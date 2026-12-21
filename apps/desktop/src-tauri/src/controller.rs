//! Runs the engine for the app: starts it when there is an output and a
//! phone, replaces it when a choice needs that, and says what to show.
//!
//! Stopping an engine can take a while (it may be waiting on a phone), so a
//! worker thread does that. No method here waits for it.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mic_codec::Quality;
use mic_core::packet::FrameLen;
use mic_core::playout::DelayPreset;
use mic_dsp::{Preset, Settings as Effects, Steady};
use mic_pc::discover::Nearby;
use mic_pc::gaps::Cause;
use mic_pc::pc::{Config, Pc, State, Target};
use mic_pc::receiver::{Output, ReceiverConfig, Speakers};
use mic_pc::{Result, effects, store};
use mic_win::DeviceInfo;

use crate::prefs::Prefs;
use crate::view::{ConnectionView, EffectsView, OutputView, PhoneView, Screen, View, listen_to};

/// What the controller needs from the PC. Tests swap these.
#[derive(Clone)]
pub struct Options {
    /// This PC's name, as the phone shows it.
    pub pc_name: String,
    pub search: fn(Duration) -> Result<Vec<Nearby>>,
    pub outputs: fn() -> Result<Vec<DeviceInfo>>,
    /// Throw the sound away instead of playing it. For tests.
    pub null_output: bool,
}

impl Options {
    pub fn real() -> Self {
        Self {
            pc_name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()),
            search: mic_pc::discover::search,
            outputs: mic_win::outputs,
            null_output: false,
        }
    }
}

enum Job {
    /// End this engine if there was one, then start one if it is wanted.
    Restart(Option<Pc>),
    /// The engine says its output stopped: is the device still there?
    CheckOutput,
    SaveEffects,
    Log(String),
    Quit(Sender<()>),
}

struct Model {
    pc: Option<Pc>,
    /// The engine could not start at all.
    error: Option<String>,
    output: Option<DeviceInfo>,
    missing: Option<String>,
    has_phone: bool,
    /// The person hung up. Nobody is called until they connect again or the
    /// program restarts.
    paused: bool,
    /// Breaks in the sound over the last hour: when, why, and how long.
    gaps: Vec<(Instant, Cause, u32)>,
    prefs: Prefs,
    /// The person asked to pair, so the next call may.
    pairing: bool,
    muted: bool,
    effects: Effects,
    quality: String,
    start_with_windows: bool,
    checked_output: bool,
    /// Shown delay, refreshed once a second so the number can be read.
    delay: Option<(Instant, u32)>,
}

#[derive(Clone)]
pub struct Controller {
    options: Options,
    model: Arc<Mutex<Model>>,
    jobs: Sender<Job>,
}

impl Controller {
    /// Loads the saved choices and connects if there is anything to connect.
    pub fn new(options: Options) -> Self {
        let quality = store::quality()
            .ok()
            .flatten()
            .filter(|q| quality(q).is_some())
            .unwrap_or_else(|| "balanced".into());
        let saved = store::effects().ok().flatten();
        let model = Arc::new(Mutex::new(Model {
            pc: None,
            error: None,
            output: None,
            missing: None,
            has_phone: !store::phones().unwrap_or_default().is_empty(),
            paused: false,
            gaps: Vec::new(),
            prefs: Prefs::load(),
            pairing: false,
            muted: false,
            effects: saved.map_or_else(Effects::default, |w| effects::from_words(&w)),
            quality,
            start_with_windows: false,
            checked_output: false,
            delay: None,
        }));
        find_output(&options, &model);
        let (jobs, todo) = channel();
        let (o, m) = (options.clone(), model.clone());
        std::thread::spawn(move || work(&o, &m, &todo));
        let me = Self {
            options,
            model,
            jobs,
        };
        me.restart(&mut me.lock());
        me
    }

    fn lock(&self) -> MutexGuard<'_, Model> {
        self.model.lock().unwrap()
    }

    fn restart(&self, m: &mut Model) {
        m.error = None;
        m.checked_output = false;
        m.delay = None;
        let _ = self.jobs.send(Job::Restart(m.pc.take()));
    }

    /// What to show now, and the loudest sample played since the last look.
    /// Only one place may call this regularly, or each gets part of the level.
    pub fn look(&self) -> (View, f32) {
        let mut guard = self.lock();
        let m = &mut *guard;
        let s = m.pc.as_ref().map(Pc::snapshot);
        let level = s.as_ref().map_or(0.0, |s| s.level);
        // Any of these means it connected, muted or not.
        let connected = s.as_ref().is_some_and(|s| {
            matches!(
                s.state,
                State::Live | State::PhoneMuted | State::MicFailed | State::Lost
            )
        });
        if m.pairing && connected {
            m.pairing = false;
            m.has_phone = true;
        }
        for g in m.pc.as_ref().map(Pc::take_gaps).unwrap_or_default() {
            m.gaps.push((Instant::now(), g.cause, g.ms));
            let from = match g.cause {
                Cause::Network => "nothing came from the phone (Wi-Fi or phone)",
                Cause::Pc => "this PC was too busy to play",
            };
            let _ = self.jobs.send(Job::Log(format!("{} ms: {from}", g.ms)));
        }
        m.gaps
            .retain(|g| g.0.elapsed() < Duration::from_secs(3_600));
        match s.as_ref().and_then(|s| s.delay_estimate_us) {
            None => m.delay = None,
            Some(us) if m.delay.is_none_or(|(at, _)| at.elapsed().as_secs() >= 1) => {
                m.delay = Some((Instant::now(), (us / 1000).max(0) as u32));
            }
            Some(_) => {}
        }
        let screen = if m.output.is_none() {
            Screen::ChooseOutput {
                missing: m.missing.clone(),
            }
        } else if let Some(why) = &m.error {
            Screen::Failed { why: why.clone() }
        } else if !m.has_phone && !m.pairing {
            Screen::NoPhone
        } else if m.paused {
            Screen::Disconnected
        } else {
            s.as_ref()
                .map_or(Screen::Searching, |s| screen(s.state.clone()))
        };
        if matches!(screen, Screen::Failed { .. }) && !m.checked_output {
            m.checked_output = true;
            let _ = self.jobs.send(Job::CheckOutput);
        }
        let view = View {
            screen,
            phone: s.and_then(|s| s.phone),
            muted: m.muted,
            delay_ms: m.delay.map(|d| d.1),
            quality: m.quality.clone(),
            effects: effects_view(&m.effects),
            preset: Preset::ALL
                .into_iter()
                .find(|p| p.settings() == m.effects)
                .map(|p| p.name().into()),
            listen_to: m.output.as_ref().and_then(|o| listen_to(&o.name)),
            output: m.output.as_ref().map(output_view),
            start_with_windows: m.start_with_windows,
            window: m.prefs.window,
            hotkeys: m.prefs.hotkeys.clone(),
            connection: connection_view(&m.gaps),
        };
        (view, level)
    }

    pub fn view(&self) -> View {
        self.look().0
    }

    pub fn set_muted(&self, muted: bool) {
        let mut m = self.lock();
        m.muted = muted;
        if let Some(pc) = &m.pc {
            pc.set_muted(muted);
        }
    }

    pub fn muted(&self) -> bool {
        self.lock().muted
    }

    pub fn paused(&self) -> bool {
        self.lock().paused
    }

    pub fn set_preset(&self, name: &str) -> Result<()> {
        let e = effects::preset(name)?;
        self.apply(&mut self.lock(), e);
        Ok(())
    }

    /// Changes one effect, in the words `mic-cli` takes: `gain`, `3`.
    pub fn set_effect(&self, name: &str, value: &str) -> Result<()> {
        let mut m = self.lock();
        let mut e = m.effects;
        effects::set(&mut e, name, value)?;
        self.apply(&mut m, e);
        Ok(())
    }

    fn apply(&self, m: &mut Model, e: Effects) {
        m.effects = e;
        if let Some(pc) = &m.pc {
            pc.set_effects(e);
        }
        let _ = self.jobs.send(Job::SaveEffects);
    }

    /// Playback devices, those that look like virtual cables first.
    pub fn outputs(&self) -> Result<Vec<OutputView>> {
        let mut all = (self.options.outputs)()?;
        all.sort_by_key(|d| !d.is_virtual);
        Ok(all.iter().map(output_view).collect())
    }

    /// Plays into this device from now on. One that looks like real speakers
    /// needs `allow_speakers`, after the person was warned.
    pub fn choose_output(&self, id: &str, allow_speakers: bool) -> Result<()> {
        let device = (self.options.outputs)()?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or("that device is no longer on this PC")?;
        if !device.is_virtual && !allow_speakers {
            return Err(format!("{} looks like real speakers", device.name).into());
        }
        store::save_output(&device.id)?;
        let mut m = self.lock();
        m.output = Some(device);
        m.missing = None;
        self.restart(&mut m);
        Ok(())
    }

    pub fn set_quality(&self, name: &str) -> Result<()> {
        quality(name).ok_or("quality is low, balanced or high")?;
        store::save_quality(name)?;
        let mut m = self.lock();
        if m.quality != name {
            m.quality = name.into();
            self.restart(&mut m);
        }
        Ok(())
    }

    /// Hangs up and stays that way until `connect` or `pair`.
    pub fn disconnect(&self) {
        let mut m = self.lock();
        m.paused = true;
        m.pairing = false;
        self.restart(&mut m);
    }

    pub fn connect(&self) {
        let mut m = self.lock();
        if m.paused {
            m.paused = false;
            self.restart(&mut m);
        }
    }

    pub fn prefs(&self) -> Prefs {
        self.lock().prefs.clone()
    }

    /// Remembers these choices. The shell carries them out.
    pub fn set_prefs(&self, prefs: Prefs) -> Result<()> {
        prefs.save()?;
        self.lock().prefs = prefs;
        Ok(())
    }

    /// Looks for a phone that has pairing open.
    pub fn pair(&self) {
        let mut m = self.lock();
        m.paused = false;
        m.pairing = true;
        self.restart(&mut m);
    }

    pub fn answer_pairing(&self, matches: bool) {
        if let Some(pc) = &self.lock().pc {
            pc.answer_pairing(matches);
        }
    }

    /// Starts over after a stop, pairing again if that is what stopped.
    pub fn retry(&self) {
        find_output(&self.options, &self.model);
        let mut m = self.lock();
        m.paused = false;
        self.restart(&mut m);
    }

    /// The paired phones.
    pub fn phones(&self) -> Result<Vec<PhoneView>> {
        Ok(store::phones()?
            .into_iter()
            .map(|p| PhoneView {
                id: p.fingerprint(),
                name: p.name,
            })
            .collect())
    }

    /// Calls this one of the phones `Screen::Several` named.
    pub fn pick_phone(&self, id: &str) {
        if let Some(pc) = &self.lock().pc {
            pc.pick_phone(id);
        }
    }

    pub fn forget(&self, id: &str) -> Result<()> {
        store::forget(id)?;
        let has_phone = !store::phones()?.is_empty();
        let mut m = self.lock();
        m.pairing = false;
        m.has_phone = has_phone;
        self.restart(&mut m);
        Ok(())
    }

    /// Only what the panel shows; the shell changes Windows itself.
    pub fn set_start_with_windows(&self, on: bool) {
        self.lock().start_with_windows = on;
    }

    /// Hangs up and saves, waiting at most half a second.
    pub fn shut_down(&self) {
        let (done, finished) = channel();
        if self.jobs.send(Job::Quit(done)).is_ok() {
            let _ = finished.recv_timeout(Duration::from_millis(500));
        }
    }
}

fn work(options: &Options, model: &Mutex<Model>, todo: &Receiver<Job>) {
    while let Ok(job) = todo.recv() {
        match job {
            Job::Restart(old) => {
                drop(old);
                // One that was started meanwhile has old choices.
                let stale = model.lock().unwrap().pc.take();
                drop(stale);
                start(options, &mut model.lock().unwrap());
            }
            Job::CheckOutput => {
                find_output(options, model);
            }
            Job::SaveEffects => {
                let e = model.lock().unwrap().effects;
                let _ = store::save_effects(&effects::to_words(&e));
            }
            Job::Log(line) => {
                let _ = store::log_connection(&format!("{}  {line}", mic_win::local_time()));
            }
            Job::Quit(done) => {
                let pc = model.lock().unwrap().pc.take();
                drop(pc);
                let _ = done.send(());
                return;
            }
        }
    }
}

/// Starts the engine if there is an output and a phone to call.
fn start(options: &Options, m: &mut Model) {
    let Some(device) = m.output.clone() else {
        return;
    };
    if m.paused || (!m.has_phone && !m.pairing) {
        return;
    }
    let (output, speakers) = if options.null_output {
        (Output::Null { period_us: 10_000 }, Speakers::Off)
    } else {
        (Output::Device(device), Speakers::Default)
    };
    let receiver = ReceiverConfig {
        output,
        speakers,
        small_buffers: true,
        // `choose_output` asked before saving one that is not a cable.
        allow_any_output: true,
        delay: DelayPreset::Normal,
        effects: m.effects,
    };
    let settings = mic_net::Settings {
        quality: quality(&m.quality).unwrap_or(Quality::Balanced),
        frame: FrameLen::Ms10,
        repeat: false,
    };
    let cfg = Config {
        may_pair: m.pairing,
        keep_trying: true,
        search: options.search,
        ..Config::new(options.pc_name.clone(), Target::Find, receiver, settings)
    };
    match Pc::start(cfg) {
        Ok(pc) => {
            pc.set_muted(m.muted);
            m.pc = Some(pc);
        }
        Err(e) => m.error = Some(e.to_string()),
    }
}

/// Looks up the saved output. Never picks another one.
fn find_output(options: &Options, model: &Mutex<Model>) {
    let Some(id) = store::output().ok().flatten() else {
        return;
    };
    let Ok(all) = (options.outputs)() else {
        return;
    };
    let found = all.into_iter().find(|d| d.id == id);
    let m = &mut *model.lock().unwrap();
    m.missing = match (&found, &m.output) {
        (Some(_), _) => None,
        (None, Some(had)) => Some(had.name.clone()),
        (None, None) => m
            .missing
            .take()
            .or_else(|| Some("The device you chose".into())),
    };
    m.output = found;
}

fn quality(name: &str) -> Option<Quality> {
    match name {
        "low" => Some(Quality::Low),
        "balanced" => Some(Quality::Balanced),
        "high" => Some(Quality::High),
        _ => None,
    }
}

fn screen(state: State) -> Screen {
    match state {
        State::Searching => Screen::Searching,
        State::Several(all) => Screen::Several {
            phones: all
                .into_iter()
                .map(|p| PhoneView {
                    id: p.fingerprint,
                    name: p.name,
                })
                .collect(),
        },
        State::Calling(_) => Screen::Calling,
        State::Pairing { phone, code } => Screen::Pairing { phone, code },
        State::Live => Screen::Live,
        State::PhoneMuted => Screen::PhoneMuted,
        State::MicFailed => Screen::MicFailed,
        State::Lost => Screen::Lost,
        State::Retrying(why) => Screen::Retrying { why },
        State::Forgotten => Screen::Forgotten,
        State::Failed(why) => Screen::Failed { why },
    }
}

fn connection_view(gaps: &[(Instant, Cause, u32)]) -> ConnectionView {
    let count = |cause| gaps.iter().filter(|g| g.1 == cause).count() as u32;
    ConnectionView {
        network: count(Cause::Network),
        pc: count(Cause::Pc),
        longest_ms: gaps.iter().map(|g| g.2).max().unwrap_or(0),
    }
}

fn output_view(d: &DeviceInfo) -> OutputView {
    OutputView {
        id: d.id.clone(),
        name: d.name.clone(),
        is_virtual: d.is_virtual,
    }
}

fn effects_view(e: &Effects) -> EffectsView {
    EffectsView {
        noise: (e.noise * 100.0).round() as u8,
        gain_db: e.gain_db,
        gate_db: e.gate.map(|g| g.threshold_db),
        echo: e.echo,
        steady: match e.steady {
            Steady::Off => "off",
            Steady::Low => "low",
            Steady::Moderate => "medium",
            Steady::High => "high",
            Steady::VeryHigh => "max",
        }
        .into(),
        auto_level: e.auto_level,
        bypass: e.bypass,
    }
}

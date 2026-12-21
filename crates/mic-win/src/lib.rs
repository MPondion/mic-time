//! Windows audio devices: listing, low-latency output, and capture for tests.

#![cfg(windows)]

pub mod discover;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use mic_core::SAMPLE_RATE;
use wasapi::{
    AudioClient, Device, DeviceEnumerator, Direction, SampleType, StreamMode, TimingMode,
    WaveFormat,
};
use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
use windows::core::w;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    /// Stable identifier. Save this, not the name.
    pub id: String,
    pub name: String,
    /// Looks like a virtual cable, so a good destination for the microphone.
    pub is_virtual: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct StreamInfo {
    /// Samples requested at a time.
    pub period: usize,
    pub channels: usize,
    /// Whether the small-buffer mode was granted.
    pub low_latency: bool,
}

impl StreamInfo {
    pub fn period_us(&self) -> i64 {
        self.period as i64 * 1_000_000 / i64::from(SAMPLE_RATE)
    }
}

pub fn outputs() -> Result<Vec<DeviceInfo>> {
    on_com_thread(|| list(Direction::Render))
}

pub fn inputs() -> Result<Vec<DeviceInfo>> {
    on_com_thread(|| list(Direction::Capture))
}

/// The smallest, default and largest period a device offers, in samples.
pub fn period_range(id: &str) -> Result<(u32, u32, u32)> {
    let id = id.to_owned();
    on_com_thread(move || {
        let client = find(&id)?.get_iaudioclient()?;
        let p = client.get_shared_mode_engine_period(&client.get_mixformat()?)?;
        Ok((p.min, p.default, p.max))
    })
}

/// A running stream. Stops when dropped.
pub struct Stream {
    pub info: StreamInfo,
    stop: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Stream {
    /// Why the stream ended by itself, for example because the device was removed.
    pub fn failure(&self) -> Option<String> {
        self.failure.lock().unwrap().clone()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Plays mono 48 kHz audio on a device. `start` gets the stream's details and
/// returns the function that fills each buffer. That function runs on the
/// audio thread: it must not block or allocate.
pub fn play<F, G>(id: &str, low_latency: bool, start: F) -> Result<Stream>
where
    F: FnOnce(StreamInfo) -> G + Send + 'static,
    G: FnMut(&mut [f32]) + 'static,
{
    spawn(id, move |device, ready, stop| {
        let (client, info) = open(device, Direction::Render, low_latency)?;
        let mut fill = start(info);
        let event = client.set_get_eventhandle()?;
        let render = client.get_audiorenderclient()?;
        let capacity = client.get_buffer_size()? as usize;
        // Two periods, because some drivers (VB-CABLE for one) now and then take
        // two at once. With one queued, every such grab loses a slice of audio.
        let depth = (info.period * 2).min(capacity);
        let mut mono = vec![0f32; capacity];
        let mut bytes = vec![0u8; capacity * info.channels * 4];
        let mut write = |n: usize| -> Result<()> {
            fill(&mut mono[..n]);
            let size = info.channels * 4;
            for (s, frame) in mono[..n].iter().zip(bytes.chunks_exact_mut(size)) {
                for c in frame.as_chunks_mut::<4>().0 {
                    *c = s.to_le_bytes();
                }
            }
            render.write_to_device(&bytes[..n * size], None)?;
            Ok(())
        };
        // Begin with silence so the first real request comes at a normal moment.
        render.write_to_device(&vec![0; depth * info.channels * 4], None)?;
        client.start_stream()?;
        let _ = ready.send(Ok(info));
        while !stop.load(Ordering::Relaxed) {
            // A timeout is normal if the device pauses; padding reports real faults.
            let _ = event.wait_for_event(200);
            let queued = client.get_current_padding()? as usize;
            if queued < depth {
                write(depth - queued)?;
            }
        }
        client.stop_stream()?;
        Ok(())
    })
}

/// Records the first channel of an input device at 48 kHz.
pub fn record<G>(id: &str, mut each: G) -> Result<Stream>
where
    G: FnMut(&[f32]) + Send + 'static,
{
    spawn(id, move |device, ready, stop| {
        let (client, info) = open(device, Direction::Capture, true)?;
        let event = client.set_get_eventhandle()?;
        let capture = client.get_audiocaptureclient()?;
        let frames = client.get_buffer_size()? as usize;
        let size = info.channels * 4;
        let mut bytes = vec![0u8; frames * size];
        let mut mono = vec![0f32; frames];
        client.start_stream()?;
        let _ = ready.send(Ok(info));
        while !stop.load(Ordering::Relaxed) {
            let _ = event.wait_for_event(200);
            while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
                let (n, _) = capture.read_from_device(&mut bytes)?;
                let n = n as usize;
                for (s, f) in mono.iter_mut().zip(bytes[..n * size].chunks_exact(size)) {
                    *s = f32::from_le_bytes([f[0], f[1], f[2], f[3]]);
                }
                each(&mono[..n]);
            }
        }
        client.stop_stream()?;
        Ok(())
    })
}

/// Records what an output device is playing, mixed to mono, at 48 kHz.
/// Nothing arrives while nothing plays.
pub fn record_output<G>(id: &str, mut each: G) -> Result<Stream>
where
    G: FnMut(&[f32]) + Send + 'static,
{
    spawn(id, move |device, ready, stop| {
        let mut client = device.get_iaudioclient()?;
        let channels = client.get_mixformat()?.get_nchannels() as usize;
        let format = WaveFormat::new(
            32,
            32,
            SampleType::Float,
            SAMPLE_RATE as usize,
            channels,
            None,
        );
        let (period, _) = client.get_device_period()?;
        // Render device plus Capture direction means loopback.
        client.initialize_client(
            &format,
            Direction::Capture,
            StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: 1_000_000,
            },
            None,
        )?;
        let capture = client.get_audiocaptureclient()?;
        let frames = client.get_buffer_size()? as usize;
        let size = channels * 4;
        let mut bytes = vec![0u8; frames * size];
        let mut mono = vec![0f32; frames];
        client.start_stream()?;
        let info = StreamInfo {
            period: (period * i64::from(SAMPLE_RATE) / 10_000_000) as usize,
            channels,
            low_latency: false,
        };
        let _ = ready.send(Ok(info));
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(3));
            while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
                let (n, flags) = capture.read_from_device(&mut bytes)?;
                let n = n as usize;
                for (m, f) in mono.iter_mut().zip(bytes[..n * size].chunks_exact(size)) {
                    *m = if flags.flags.silent {
                        0.0
                    } else {
                        f.as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b))
                            .sum::<f32>()
                            / channels as f32
                    };
                }
                each(&mono[..n]);
            }
        }
        client.stop_stream()?;
        Ok(())
    })
}

/// The output Windows uses for ordinary sound, such as calls and games.
pub fn default_output() -> Result<DeviceInfo> {
    on_com_thread(|| {
        let d = DeviceEnumerator::new()?.get_default_device(Direction::Render)?;
        let name = d.get_friendlyname()?;
        Ok(DeviceInfo {
            id: d.get_id()?,
            is_virtual: looks_virtual(&name),
            name,
        })
    })
}

type Ready = mpsc::Sender<Result<StreamInfo>>;

fn spawn<B>(id: &str, body: B) -> Result<Stream>
where
    B: FnOnce(Device, &Ready, &AtomicBool) -> Result<()> + Send + 'static,
{
    let id = id.to_owned();
    let stop = Arc::new(AtomicBool::new(false));
    let failure = Arc::new(Mutex::new(None));
    let (ready, opened) = mpsc::channel();
    let thread = {
        let (stop, failure) = (stop.clone(), failure.clone());
        std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                let result = wasapi::initialize_mta()
                    .ok()
                    .map_err(Error::from)
                    .and_then(|()| {
                        raise_priority();
                        body(find(&id)?, &ready, &stop)
                    });
                if let Err(e) = result {
                    *failure.lock().unwrap() = Some(e.to_string());
                    let _ = ready.send(Err(e));
                }
            })?
    };
    let info = opened.recv()??;
    Ok(Stream {
        info,
        stop,
        failure,
        thread: Some(thread),
    })
}

/// Opens a 32-bit float, 48 kHz shared stream with the smallest usable buffer.
fn open(
    device: Device,
    direction: Direction,
    low_latency: bool,
) -> Result<(AudioClient, StreamInfo)> {
    let mut client = device.get_iaudioclient()?;
    let mix = client.get_mixformat()?;
    let channels = mix.get_nchannels() as usize;
    let native = mix.get_samplespersec() == SAMPLE_RATE
        && mix.get_bitspersample() == 32
        && mix.get_subformat()? == SampleType::Float;
    if low_latency
        && native
        && let Ok(p) = client.get_shared_mode_engine_period(&mix)
        && p.min < p.default
        && client
            .initialize_shared_audio_stream(&mix, TimingMode::Events, p.min)
            .is_ok()
    {
        let info = StreamInfo {
            period: p.min as usize,
            channels,
            low_latency: true,
        };
        return Ok((client, info));
    }
    // A failed attempt can leave the client unusable, so start again.
    let mut client = device.get_iaudioclient()?;
    let format = WaveFormat::new(
        32,
        32,
        SampleType::Float,
        SAMPLE_RATE as usize,
        channels,
        None,
    );
    let (default_period, _) = client.get_device_period()?;
    client.initialize_client(
        &format,
        direction,
        StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: 0,
        },
        None,
    )?;
    let info = StreamInfo {
        period: (default_period * i64::from(SAMPLE_RATE) / 10_000_000) as usize,
        channels,
        low_latency: false,
    };
    Ok((client, info))
}

/// Asks Windows to run this thread ahead of ordinary programs, as it does for
/// audio. For threads that sleep most of the time.
pub fn raise_priority() {
    let mut task = 0;
    // SAFETY: plain call with a static string and a valid out pointer. Windows
    // undoes it when the thread ends. Failure only means normal priority.
    let _ = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) };
}

fn find(id: &str) -> Result<Device> {
    Ok(DeviceEnumerator::new()?.get_device(id)?)
}

fn list(direction: Direction) -> Result<Vec<DeviceInfo>> {
    let devices = DeviceEnumerator::new()?.get_device_collection(direction)?;
    let mut found = Vec::new();
    for i in 0..devices.get_nbr_devices()? {
        let d = devices.get_device_at_index(i)?;
        let name = d.get_friendlyname()?;
        found.push(DeviceInfo {
            id: d.get_id()?,
            is_virtual: looks_virtual(&name),
            name,
        });
    }
    Ok(found)
}

fn looks_virtual(name: &str) -> bool {
    let name = name.to_lowercase();
    ["virtual", "vb-audio", "voicemeeter", "cable"]
        .iter()
        .any(|w| name.contains(w))
}

/// COM setup is per thread, so short queries get a thread of their own.
fn on_com_thread<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    std::thread::spawn(move || {
        wasapi::initialize_mta().ok()?;
        f()
    })
    .join()
    .map_err(|_| "audio query crashed")?
}

/// The local date and time, like "2026-12-21 14:03:09".
pub fn local_time() -> String {
    // SAFETY: only returns a value.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// Encrypts secrets so only this Windows user on this PC can read them (DPAPI).
pub fn protect(secret: &[u8]) -> Result<Vec<u8>> {
    dpapi(secret, true)
}

/// Reverses [`protect`]. Fails for another user, another PC, or damaged data.
pub fn unprotect(sealed: &[u8]) -> Result<Vec<u8>> {
    dpapi(sealed, false)
}

fn dpapi(data: &[u8], seal: bool) -> Result<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| "too much data to protect")?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` points at `data`, which outlives the call and is only
    // read. On success Windows allocates `output`, which is copied and then
    // freed exactly once with LocalFree, as the documentation requires.
    unsafe {
        if seal {
            CryptProtectData(
                &input,
                w!("phone mic identity"),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(bytes)
    }
}

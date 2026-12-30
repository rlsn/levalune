//! Low-latency sound output through WASAPI.
//!
//! Shared mode asks Windows for the shortest engine period the driver allows (often 2-3 ms instead
//! of the usual 10) and skips the PC maker's sound effects, so other apps keep working. Exclusive
//! mode takes the device over completely for drivers that only offer the 10 ms shared period.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_EnumeratorName, PKEY_Device_FriendlyName};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, SPEAKER_FRONT_LEFT, SPEAKER_FRONT_RIGHT, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::*;
use windows::core::{GUID, HSTRING, Result, w};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Shared, Exclusive }

#[derive(Clone, Debug, PartialEq)]
pub struct Device { pub id: String, pub name: String, pub default: bool,
    /// Wireless sound arrives noticeably late, and opening such a microphone turns the headphones down to phone quality.
    pub bluetooth: bool }

#[derive(Clone, Debug)]
pub struct StreamInfo {
    pub device: String, pub id: String, pub bluetooth: bool,
    pub mode: Mode,
    pub sample_rate: u32,
    /// Frames asked for at a time.
    pub period: u32,
}

/// Live measurements, updated by the audio thread.
#[derive(Default)]
pub struct Stats {
    /// Frames between writing a sample and the device playing it.
    pub latency_frames: AtomicU32,
    pub dropouts: AtomicU32,
    pub callbacks: AtomicU64,
    /// Longest render so far as thousandths of the time available.
    pub peak_load: AtomicU32,
    pub lost: AtomicBool,
}

pub struct Stream { pub info: StreamInfo, pub stats: Arc<Stats>, stop: Arc<AtomicBool>, thread: Option<JoinHandle<()>> }
impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

/// Fills interleaved stereo f32 frames.
pub trait Render: Send + 'static {
    fn start(&mut self, sample_rate: u32, stats: &Arc<Stats>);
    fn render(&mut self, out: &mut [f32]);
}

struct Com;
impl Com { fn new() -> Self { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } Com } }
impl Drop for Com { fn drop(&mut self) { unsafe { CoUninitialize() } } }

fn enumerator() -> Result<IMMDeviceEnumerator> { unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } }
fn device_name(d: &IMMDevice) -> String {
    unsafe { d.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&PKEY_Device_FriendlyName)).map(|v| v.to_string()).unwrap_or_else(|_| "Sound output".into()) }
}
fn bluetooth(d: &IMMDevice) -> bool { unsafe { d.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&PKEY_Device_EnumeratorName)).is_ok_and(|v| v.to_string().to_uppercase().starts_with("BTH")) } }
fn device_id(d: &IMMDevice) -> String {
    unsafe { d.GetId().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default() }
}

pub fn devices() -> Vec<Device> { list(eRender) }
pub fn microphones() -> Vec<Device> { list(eCapture) }
fn list(flow: EDataFlow) -> Vec<Device> {
    // Its own thread, so the caller's COM setup never matters.
    std::thread::spawn(move || -> Result<Vec<Device>> {
        let _com = Com::new();
        unsafe {
            let e = enumerator()?;
            let default = e.GetDefaultAudioEndpoint(flow, eConsole).map(|d| device_id(&d)).unwrap_or_default();
            let all = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            (0..all.GetCount()?).map(|i| { let d = all.Item(i)?; let id = device_id(&d); Ok(Device { default: id == default, name: device_name(&d), bluetooth: bluetooth(&d), id }) }).collect()
        }
    }).join().ok().and_then(|r| r.ok()).unwrap_or_default()
}

#[derive(Clone, Copy)]
enum Sample { F32, I32, I24, I16 }

struct Open {
    client: IAudioClient, render: IAudioRenderClient, clock: IAudioClock, clock_hz: u64, event: HANDLE,
    rate: u32, channels: usize, sample: Sample, buffer: u32, period: u32, mode: Mode, name: String, id: String, bluetooth: bool,
}
impl Drop for Open { fn drop(&mut self) { unsafe { let _ = self.client.Stop(); let _ = CloseHandle(self.event); } } }

fn pcm(rate: u32, container: u16, valid: u16, float: bool) -> WAVEFORMATEXTENSIBLE {
    let align = 2 * container / 8;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16, nChannels: 2, nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * align as u32, nBlockAlign: align, wBitsPerSample: container, cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: valid },
        dwChannelMask: SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT,
        SubFormat: if float { KSDATAFORMAT_SUBTYPE_IEEE_FLOAT } else { KSDATAFORMAT_SUBTYPE_PCM },
    }
}

fn find_device(id: Option<&str>) -> Result<IMMDevice> {
    unsafe {
        let e = enumerator()?;
        // A device that was chosen once may be unplugged now; use the default until it comes back.
        if let Some(d) = id.and_then(|id| e.GetDevice(&HSTRING::from(id)).ok()).filter(|d| d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE)) { return Ok(d); }
        e.GetDefaultAudioEndpoint(eRender, eConsole)
    }
}

fn open_shared(device: &IMMDevice) -> Result<Open> {
    unsafe {
        let mut raw = true;
        loop {
            let client: IAudioClient3 = device.Activate(CLSCTX_ALL, None)?;
            let props = AudioClientProperties {
                cbSize: size_of::<AudioClientProperties>() as u32, bIsOffload: false.into(), eCategory: AudioCategory_Media,
                Options: if raw { AUDCLNT_STREAMOPTIONS_RAW } else { AUDCLNT_STREAMOPTIONS_NONE },
            };
            if client.SetClientProperties(&props).is_err() && raw { raw = false; continue; }
            let mix = client.GetMixFormat()?;
            let f = *mix;
            let (rate, channels, bits, tag) = (f.nSamplesPerSec, f.nChannels as usize, f.wBitsPerSample, f.wFormatTag);
            let sub = if tag as u32 == WAVE_FORMAT_EXTENSIBLE { std::ptr::read_unaligned(std::ptr::addr_of!((*(mix as *const WAVEFORMATEXTENSIBLE)).SubFormat)) } else { GUID::zeroed() };
            let float = tag == 3 || sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
            let (mut def, mut unit, mut min, mut max) = (0, 0, 0, 0);
            let opened = client.GetSharedModeEnginePeriod(mix, &mut def, &mut unit, &mut min, &mut max)
                .and_then(|_| client.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, min, mix, None));
            CoTaskMemFree(Some(mix as _));
            if let Err(e) = opened { if raw { raw = false; continue; } return Err(e); }
            let sample = match (float, bits) { (true, _) => Sample::F32, (_, 32) => Sample::I32, (_, 24) => Sample::I24, _ => Sample::I16 };
            return finish(client.into(), device, rate, channels, sample, min, Mode::Shared);
        }
    }
}

fn open_exclusive(device: &IMMDevice, want_ms: f64) -> Result<Open> {
    unsafe {
        let mut last = windows::core::Error::from(AUDCLNT_E_UNSUPPORTED_FORMAT);
        for rate in [48000u32, 44100] {
            for (container, valid, sample) in [(32, 32, Sample::I32), (32, 24, Sample::I32), (24, 24, Sample::I24), (16, 16, Sample::I16)] {
                let format = pcm(rate, container, valid, false);
                let mut client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                if client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &format.Format, None).is_err() { continue; }
                let (mut _def, mut min) = (0i64, 0i64);
                client.GetDevicePeriod(Some(&mut _def), Some(&mut min))?;
                let mut period = min.max((want_ms * 10_000.0) as i64);
                let mut opened = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, &format.Format, None);
                if opened.as_ref().is_err_and(|e| e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED) {
                    period = (client.GetBufferSize()? as f64 * 10_000_000.0 / rate as f64 + 0.5) as i64;
                    client = device.Activate(CLSCTX_ALL, None)?;
                    opened = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, &format.Format, None);
                }
                match opened {
                    Ok(()) => { let n = client.GetBufferSize()?; return finish(client, device, rate, 2, sample, n, Mode::Exclusive); }
                    Err(e) => last = e,
                }
            }
        }
        Err(last)
    }
}

fn finish(client: IAudioClient, device: &IMMDevice, rate: u32, channels: usize, sample: Sample, period: u32, mode: Mode) -> Result<Open> {
    unsafe {
        let event = CreateEventW(None, false, false, None)?;
        client.SetEventHandle(event)?;
        let clock: IAudioClock = client.GetService()?;
        Ok(Open { render: client.GetService()?, clock_hz: clock.GetFrequency()?, clock, buffer: client.GetBufferSize()?, client, event, rate, channels, sample, period, mode, name: device_name(device), id: device_id(device), bluetooth: bluetooth(device) })
    }
}

fn write(out: *mut u8, frames: &[f32], channels: usize, sample: Sample) {
    unsafe {
        for (i, f) in frames.chunks_exact(2).enumerate() {
            for c in 0..channels {
                let x = if channels == 1 { (f[0] + f[1]) * 0.5 } else if c < 2 { f[c] } else { 0.0 };
                let at = i * channels + c;
                let y = x.clamp(-1.0, 1.0);
                match sample {
                    Sample::F32 => (out as *mut f32).add(at).write_unaligned(x),
                    Sample::I32 => (out as *mut i32).add(at).write_unaligned((y as f64 * 2147483392.0) as i32),
                    Sample::I24 => { let b = ((y * 8388607.0) as i32).to_le_bytes(); std::ptr::copy_nonoverlapping(b.as_ptr(), out.add(at * 3), 3) }
                    Sample::I16 => (out as *mut i16).add(at).write_unaligned((y * 32767.0) as i16),
                }
            }
        }
    }
}

/// Whether a device took too little sound in the time that passed. When making the sound took most of that time,
/// the song is too much for this PC, and opening the device again would only add silence.
pub fn crawling(passed: f64, ran: f64, making: f64) -> bool { ran < passed * 0.8 && making < passed * 0.5 }

fn run(open: &Open, render: &mut dyn Render, stats: &Arc<Stats>, stop: &AtomicBool) -> Result<()> {
    unsafe {
        let mut task = 0;
        let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task);
        render.start(open.rate, stats);
        let mut mix = vec![0f32; open.buffer as usize * 2];
        let exclusive = open.mode == Mode::Exclusive;
        // Shared mode keeps two short periods queued: one playing, one ready.
        let target = if exclusive { open.buffer } else { (open.period * 2).min(open.buffer) };
        let mut written = 0u64;
        let mut fill = |frames: u32, written: &mut u64| -> Result<()> {
            if frames == 0 { return Ok(()); }
            let block = &mut mix[..frames as usize * 2];
            block.fill(0.0);
            render.render(block);
            let p = open.render.GetBuffer(frames)?;
            write(p, block, open.channels, open.sample);
            open.render.ReleaseBuffer(frames, 0)?;
            *written += frames as u64;
            Ok(())
        };
        fill(target, &mut written)?;
        open.client.Start()?;
        let mut watch = (std::time::Instant::now(), written, 0.0);
        while !stop.load(Relaxed) {
            if WaitForSingleObject(open.event, 500) != WAIT_OBJECT_0 { return Err(AUDCLNT_E_DEVICE_INVALIDATED.into()); }
            let began = std::time::Instant::now();
            let queued = if exclusive { 0 } else { open.client.GetCurrentPadding()? };
            let warm = stats.callbacks.fetch_add(1, Relaxed) > 20;
            if !exclusive && queued == 0 && warm { stats.dropouts.fetch_add(1, Relaxed); }
            let frames = target.saturating_sub(queued);
            fill(frames, &mut written)?;
            let spent = began.elapsed().as_secs_f64();
            let load = (spent * open.rate as f64 / open.period as f64 * 1000.0) as u32;
            if warm { stats.peak_load.fetch_max(load, Relaxed); }
            if exclusive && warm && load > 1000 { stats.dropouts.fetch_add(1, Relaxed); }
            // Some drivers start to crawl without saying so. Whoever watches `lost` opens the device again.
            let passed = watch.0.elapsed().as_secs_f64();
            if passed > 1.0 {
                if warm && crawling(passed, (written - watch.1) as f64 / open.rate as f64, watch.2 + spent) { return Err(windows::core::Error::new(AUDCLNT_E_DEVICE_INVALIDATED, "the device fell behind")); }
                watch = (std::time::Instant::now(), written, 0.0);
            } else { watch.2 += spent; }
            let mut pos = 0u64;
            if open.clock.GetPosition(&mut pos, None).is_ok() {
                let played = (pos as u128 * open.rate as u128 / open.clock_hz as u128) as u64;
                stats.latency_frames.store(written.saturating_sub(played) as u32, Relaxed);
            }
        }
        Ok(())
    }
}

/// Opens the device and keeps rendering on a dedicated thread until the stream is dropped.
pub fn open(device: Option<String>, mode: Mode, exclusive_ms: f64, mut render: impl Render) -> std::result::Result<Stream, String> {
    let (stats, stop) = (Arc::new(Stats::default()), Arc::new(AtomicBool::new(false)));
    let (tx, rx) = mpsc::channel();
    let (s, q) = (stats.clone(), stop.clone());
    let thread = std::thread::Builder::new().name("audio".into()).spawn(move || {
        let _com = Com::new();
        let opened = find_device(device.as_deref()).and_then(|d| match mode { Mode::Shared => open_shared(&d), Mode::Exclusive => open_exclusive(&d, exclusive_ms) });
        match opened {
            Err(e) => { let _ = tx.send(Err(e.to_string())); }
            Ok(o) => {
                let _ = tx.send(Ok(StreamInfo { device: o.name.clone(), id: o.id.clone(), bluetooth: o.bluetooth, mode, sample_rate: o.rate, period: o.period }));
                if let Err(e) = run(&o, &mut render, &s, &q) { eprintln!("Sound output stopped: {e}"); s.lost.store(true, Relaxed); }
            }
        }
    }).map_err(|e| e.to_string())?;
    let info = rx.recv().map_err(|_| "The sound device did not answer.".to_string())??;
    Ok(Stream { info, stats, stop, thread: Some(thread) })
}

/// Tries the shortest delay first and moves on whenever the device cannot actually keep up.
/// Some drivers accept a short period and then wake up late, which only shows while running.
pub fn open_best<R: Render>(device: Option<String>, share: bool, make: impl Fn() -> R) -> std::result::Result<Stream, String> {
    let mut last = String::from("No sound output found.");
    let tries: &[(Mode, f64)] = if share { &[(Mode::Shared, 0.0)] } else { &[(Mode::Exclusive, 3.0), (Mode::Exclusive, 5.0), (Mode::Exclusive, 10.0), (Mode::Shared, 0.0)] };
    for &(mode, ms) in tries {
        match open(device.clone(), mode, ms, make()) {
            Err(e) => last = e,
            Ok(s) => {
                // A driver that has just failed at a shorter delay needs a moment to recover.
                std::thread::sleep(std::time::Duration::from_millis(200));
                let before = s.stats.callbacks.load(Relaxed);
                let t = std::time::Instant::now();
                std::thread::sleep(std::time::Duration::from_millis(300));
                let ran = (s.stats.callbacks.load(Relaxed) - before) as f64 * s.info.period as f64 / s.info.sample_rate as f64;
                if mode == Mode::Shared || (ran > t.elapsed().as_secs_f64() * 0.9 && !s.stats.lost.load(Relaxed)) { return Ok(s); }
                last = "The sound device could not keep up.".into();
            }
        }
    }
    Err(last)
}

/// The microphone to use when none was chosen: the Windows default, unless that is a wireless one and there is another.
pub fn best_microphone(all: &[Device]) -> Option<&Device> {
    let default = all.iter().find(|d| d.default).or(all.first())?;
    if default.bluetooth { all.iter().find(|d| !d.bluetooth).or(Some(default)) } else { Some(default) }
}
/// An open microphone. Dropping it closes the microphone.
pub struct Mic { pub name: String, pub lost: Arc<AtomicBool>, stop: Arc<AtomicBool>, thread: Option<JoinHandle<()>> }
impl Drop for Mic { fn drop(&mut self) { self.stop.store(true, Relaxed); if let Some(t) = self.thread.take() { let _ = t.join(); } } }

/// Hands on what a microphone hears as mono samples, with the rate and the moment the first of them was recorded.
/// `echo` listens to what an output device plays instead, which lets tests run without anyone's microphone.
pub fn listen(device: Option<String>, echo: bool, mut hear: impl FnMut(&[f32], u32, Instant) + Send + 'static) -> std::result::Result<Mic, String> {
    let (lost, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (l, q) = (lost.clone(), stop.clone());
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::Builder::new().name("microphone".into()).spawn(move || {
        let _com = Com::new();
        let mut run = || -> Result<()> { unsafe {
            let e = enumerator()?;
            let d = match device.as_deref().and_then(|id| e.GetDevice(&HSTRING::from(id)).ok()) { Some(d) => d, None => e.GetDefaultAudioEndpoint(if echo { eRender } else { eCapture }, eConsole)? };
            let client: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
            let mix = client.GetMixFormat()?;
            let f = *mix;
            let (rate, channels, bits, tag) = (f.nSamplesPerSec, f.nChannels.max(1) as usize, f.wBitsPerSample, f.wFormatTag);
            let sub = if tag as u32 == WAVE_FORMAT_EXTENSIBLE { std::ptr::read_unaligned(std::ptr::addr_of!((*(mix as *const WAVEFORMATEXTENSIBLE)).SubFormat)) } else { GUID::zeroed() };
            let float = tag == 3 || sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
            let opened = client.Initialize(AUDCLNT_SHAREMODE_SHARED, if echo { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 }, 2_000_000, 0, mix, None);
            CoTaskMemFree(Some(mix as _));
            opened?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            let _ = tx.send(Ok(device_name(&d)));
            // Windows stamps each packet with its own clock; read both clocks together to translate.
            let mut hz = 0i64;
            QueryPerformanceFrequency(&mut hz)?;
            let when = |stamp: u64| { let mut t = 0i64; let now = Instant::now(); let _ = QueryPerformanceCounter(&mut t); now.checked_sub(std::time::Duration::from_nanos(((t as i128 * 10_000_000 / hz as i128) as i64 - stamp as i64).max(0) as u64 * 100)).unwrap_or(now) };
            let mut mono = vec![];
            while !q.load(Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(10));
                while capture.GetNextPacketSize()? > 0 {
                    let (mut data, mut frames, mut flags, mut stamp) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                    capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut stamp))?;
                    mono.clear();
                    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                    for i in 0..frames as usize {
                        let mut x = 0.0;
                        if !silent { for c in 0..channels { let at = i * channels + c; x += match (float, bits) {
                            (true, _) => (data as *const f32).add(at).read_unaligned(),
                            (_, 32) => (data as *const i32).add(at).read_unaligned() as f32 / 2147483648.0,
                            (_, 24) => { let b = data.add(at * 3); i32::from_le_bytes([0, *b, *b.add(1), *b.add(2)]) as f32 / 2147483648.0 }
                            _ => (data as *const i16).add(at).read_unaligned() as f32 / 32768.0,
                        }; } }
                        mono.push(x / channels as f32);
                    }
                    capture.ReleaseBuffer(frames)?;
                    hear(&mono, rate, if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 { Instant::now() } else { when(stamp) });
                }
            }
            let _ = client.Stop();
            Ok(())
        } };
        if let Err(e) = run() {
            l.store(true, Relaxed);
            let _ = tx.send(Err(match e.code().0 as u32 {
                0x80070005 => "Windows is not letting Levalune use the microphone. In Windows Settings, under Privacy & security, Microphone, turn on access for desktop apps.".to_string(),
                0x80070490 => "No microphone found. Plug one in and try again.".into(),
                0x8889000a => "Another program is using the microphone by itself. Close it and try again.".into(),
                _ => format!("The microphone could not be opened: {}", e.message()),
            }));
        }
    }).map_err(|e| e.to_string())?;
    let name = rx.recv().map_err(|_| "The microphone did not answer.".to_string())??;
    Ok(Mic { name, lost, stop, thread: Some(thread) })
}

/// Runs the engine in real time without a sound device, for testing.
pub fn open_silent(mut render: impl Render) -> Stream {
    let (stats, stop) = (Arc::new(Stats::default()), Arc::new(AtomicBool::new(false)));
    let (s, q) = (stats.clone(), stop.clone());
    let thread = std::thread::spawn(move || {
        render.start(48000, &s);
        let (mut buf, began, mut done) = ([0f32; 480], std::time::Instant::now(), 0u64);
        while !q.load(Relaxed) {
            while (done as f64) < began.elapsed().as_secs_f64() * 48000.0 { buf.fill(0.0); render.render(&mut buf); done += 240; s.callbacks.fetch_add(1, Relaxed); }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    });
    Stream { info: StreamInfo { device: "Silent".into(), id: String::new(), bluetooth: false, mode: Mode::Shared, sample_rate: 48000, period: 240 }, stats, stop, thread: Some(thread) }
}

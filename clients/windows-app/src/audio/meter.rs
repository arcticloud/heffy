//! Is this computer playing sound? (S17)
//!
//! While the wake word stream is open, a thread reads the peak meter
//! (`IAudioMeterInformation::GetPeakValue`) of every active output device
//! every 25 ms and keeps the last 30 s of readings. It records nothing and
//! plays nothing: a peak is one number per device, the loudest sample the
//! device just played. The controller asks for the readings over the time
//! the name and the request were heard (`controller::wakesound`).
//!
//! Endpoint notifications invalidate the list immediately. A failed reading
//! or a device change is recorded as NaN, meaning "cannot tell".

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, eRender,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::{PCWSTR, implement};

use super::com::{self, ComGuard};

const EVERY: Duration = Duration::from_millis(25);
const RELIST: Duration = Duration::from_secs(2);
const KEEP: Duration = Duration::from_secs(30);
/// Above this limit the meter cannot certify silence.
const MAX_DEVICES: usize = 8;

#[derive(Default)]
struct Readings {
    list: VecDeque<(Instant, f32)>,
}

/// The output peak meter thread; stops when dropped.
pub struct OutputMeter {
    readings: Arc<Mutex<Readings>>,
    changed: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl OutputMeter {
    pub fn start() -> Result<OutputMeter, String> {
        let readings: Arc<Mutex<Readings>> = Arc::default();
        let quit = Arc::new(AtomicBool::new(false));
        let changed = Arc::new(AtomicBool::new(false));
        let (r, q, c) = (readings.clone(), quit.clone(), changed.clone());
        let thread = std::thread::Builder::new()
            .name("heffy-output-meter".into())
            .spawn(move || run(&r, &q, c))
            .map_err(|e| format!("the output meter did not start: {e}"))?;
        Ok(OutputMeter {
            readings,
            changed,
            quit,
            thread: Some(thread),
        })
    }

    /// (when, loudest peak of any output device) since `since`.
    pub fn since(&self, since: Instant) -> Vec<(Instant, f32)> {
        let r = lock(&self.readings);
        if self.changed.load(Ordering::SeqCst) {
            return Vec::new();
        }
        r.list.iter().filter(|(t, _)| *t >= since).copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_needs_every_active_output() {
        assert_eq!(collect_all(2, |i| Some(i)), Some(vec![0, 1]));
        assert_eq!(collect_all(2, |i| (i == 0).then_some(i)), None);
        assert_eq!(collect_all(0, Some), None);
        assert_eq!(collect_all(MAX_DEVICES + 1, Some), None);
    }

    #[test]
    fn a_device_change_invalidates_readings_until_the_new_list_is_ready() {
        let now = Instant::now();
        let mut readings = Readings::default();
        readings.list.push_back((now, 0.0));
        let changed = Arc::new(AtomicBool::new(false));
        let meter = OutputMeter {
            readings: Arc::new(Mutex::new(readings)),
            quit: Arc::default(),
            thread: None,
            changed: changed.clone(),
        };
        assert_eq!(meter.since(now), vec![(now, 0.0)]);
        let callback: IMMNotificationClient = EndpointChanges(changed).into();
        unsafe { callback.OnDefaultDeviceChanged(eRender, windows::Win32::Media::Audio::eConsole, PCWSTR::null()) }
            .unwrap();
        assert!(meter.since(now).is_empty());
    }
}

impl Drop for OutputMeter {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[implement(IMMNotificationClient)]
struct EndpointChanges(Arc<AtomicBool>);

impl IMMNotificationClient_Impl for EndpointChanges_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        self.0.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.0.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.0.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> windows::core::Result<()> {
        self.0.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

fn collect_all<T>(n: usize, get: impl FnMut(usize) -> Option<T>) -> Option<Vec<T>> {
    if !(1..=MAX_DEVICES).contains(&n) {
        return None;
    }
    (0..n).map(get).collect()
}

fn meters(en: &IMMDeviceEnumerator) -> Option<Vec<IAudioMeterInformation>> {
    let default = com::device_id(&com::default_device(en, eRender).ok()?);
    let all = unsafe { en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }.ok()?;
    let n = unsafe { all.GetCount() }.ok()? as usize;
    let mut found = false;
    let devices = collect_all(n, |i| {
        let dev = unsafe { all.Item(i as u32) }.ok()?;
        found |= !default.is_empty() && com::device_id(&dev) == default;
        unsafe { dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) }.ok()
    })?;
    found.then_some(devices)
}

fn run(readings: &Mutex<Readings>, quit: &AtomicBool, changed: Arc<AtomicBool>) {
    let Ok(_com) = ComGuard::mta() else { return };
    let Ok(en) = com::enumerator() else { return };
    let callback: IMMNotificationClient = EndpointChanges(changed.clone()).into();
    if unsafe { en.RegisterEndpointNotificationCallback(&callback) }.is_err() {
        return;
    }
    let mut devices = Vec::new();
    let mut listed: Option<Instant> = None;
    while !quit.load(Ordering::SeqCst) {
        let now = Instant::now();
        if changed.load(Ordering::SeqCst) {
            let mut r = lock(readings);
            changed.store(false, Ordering::SeqCst);
            r.list.push_back((now, f32::NAN));
            listed = None;
        }
        if listed.is_none_or(|t| now.duration_since(t) >= RELIST) {
            devices = meters(&en).unwrap_or_default();
            listed = Some(now);
        }
        // One failed device: no reading this round (a hole, "cannot tell").
        let mut peak = Some(0.0f32);
        for m in &devices {
            match unsafe { m.GetPeakValue() } {
                Ok(p) if (0.0..=1.0).contains(&p) => peak = peak.map(|q| q.max(p)),
                _ => peak = None,
            }
        }
        if devices.is_empty() {
            peak = None;
        }
        {
            let mut r = lock(readings);
            r.list.push_back((now, peak.unwrap_or(f32::NAN)));
            while r.list.front().is_some_and(|(t, _)| now.duration_since(*t) > KEEP) {
                r.list.pop_front();
            }
        }
        std::thread::sleep(EVERY);
    }
    let _ = unsafe { en.UnregisterEndpointNotificationCallback(&callback) };
}

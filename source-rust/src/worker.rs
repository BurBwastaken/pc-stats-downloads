//! Reads the sensors in the background and hands the numbers to the window.
use crate::sensors::*;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use windows_sys::Win32::System::Threading::*;

pub static MINIMISED: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static PLUGGED: AtomicBool = AtomicBool::new(false);
static WAKE: AtomicIsize = AtomicIsize::new(0);

pub struct Info { pub key: u32, pub hardware: usize, pub name: String, pub kind: Kind }

/// `layout` only comes along when a reading or a part appeared or went away.
pub struct Update { pub layout: Option<(Vec<(String, HwType)>, Vec<Info>)>, pub values: Vec<f32>, pub status: Option<String> }

fn wake() { unsafe { SetEvent(WAKE.load(Relaxed) as _); } }
pub fn restored() { if MINIMISED.swap(false, Relaxed) { wake() } }
pub fn plugged() { PLUGGED.store(true, Relaxed) }

pub fn start(send: impl Fn(Update) + Send + 'static) -> std::thread::JoinHandle<()> {
    WAKE.store(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) } as isize, Relaxed);
    std::thread::Builder::new().name("sensors".into()).stack_size(512 * 1024).spawn(move || run(send)).unwrap()
}

pub fn stop(thread: std::thread::JoinHandle<()>) {
    STOP.store(true, Relaxed);
    wake();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !thread.is_finished() && std::time::Instant::now() < until { std::thread::sleep(std::time::Duration::from_millis(10)) }
}

struct Part { id: u32, drive: Option<u32>, broken: bool, device: Box<dyn Device> }

fn run(send: impl Fn(Update)) {
    let mut parts: Vec<Part> = Vec::new();
    let mut next = 0;
    let mut problems: Vec<String> = Vec::new();
    let mut waiting: VecDeque<&str> = ["Cpu", "Memory", "Gpu", "Motherboard", "Storage"].into();
    let (mut ticks, mut known, mut said) = (0u32, Vec::new(), String::new());
    while !STOP.load(Relaxed) {
        // One kind of hardware is added per pass, so the fast ones show first and a failure only loses its own part.
        if let Some(kind) = waiting.pop_front() {
            let found = catch_unwind(AssertUnwindSafe(|| {
                let mut list: Vec<Box<dyn Device>> = Vec::new();
                #[cfg(feature = "demo")]
                { crate::demo::find(kind, &mut list); return list.into_iter().map(|d| (None, d)).collect::<Vec<(Option<u32>, Box<dyn Device>)>>(); }
                #[cfg(not(feature = "demo"))]
                {
                match kind {
                    "Cpu" => cpu::find(&mut list),
                    "Memory" => memory::find(&mut list),
                    "Gpu" => { nvidia::find(&mut list); amdgpu::find(&mut list); intelgpu::find(&mut list, cpu::INTEL_UNIT.get().copied()) }
                    "Motherboard" => board::find(&mut list),
                    _ => return storage::present().into_iter().filter_map(|n| storage::open(n).map(|d| (Some(n), d))).collect(),
                }
                list.into_iter().map(|d| (None, d)).collect::<Vec<(Option<u32>, Box<dyn Device>)>>()
                }
            }));
            match found {
                Ok(list) => for (drive, device) in list { parts.push(Part { id: next, drive, broken: false, device }); next += 1 },
                Err(_) => problems.push(format!("{kind}: could not be read")),
            }
        }
        if waiting.is_empty() && PLUGGED.swap(false, Relaxed) {
            let now = storage::present();
            parts.retain(|p| p.drive.map_or(true, |d| now.contains(&d)));
            for n in now {
                if !parts.iter().any(|p| p.drive == Some(n)) { if let Some(device) = storage::open(n) { parts.push(Part { id: next, drive: Some(n), broken: false, device }); next += 1 } }
            }
        }
        // Drives are slow to query, so they refresh less often.
        let slow = ticks % 10 == 0;
        ticks = ticks.wrapping_add(1);
        for p in &mut parts {
            if p.broken || p.drive.is_some() && !slow { continue }
            if catch_unwind(AssertUnwindSafe(|| p.device.update())).is_err() {
                p.broken = true;
                problems.push(format!("{}: could not be read", p.device.hw().name));
            }
        }

        let (mut keys, mut values) = (Vec::with_capacity(known.len()), Vec::with_capacity(known.len()));
        for p in &parts {
            let hw = p.device.hw();
            for i in &hw.shown {
                if let Some(v) = hw.sensors[*i].value.filter(|v| v.is_finite()) { keys.push(p.id << 16 | *i as u32); values.push(v) }
            }
        }
        let layout = if keys == known { None } else {
            let infos = keys.iter().map(|k| {
                let n = parts.iter().position(|p| p.id == k >> 16).unwrap();
                let s = &parts[n].device.hw().sensors[(k & 0xFFFF) as usize];
                Info { key: *k, hardware: n, name: s.name.clone(), kind: s.kind }
            }).collect();
            known = keys;
            Some((parts.iter().map(|p| (p.device.hw().name.clone(), p.device.hw().ty)).collect(), infos))
        };
        let status = if !problems.is_empty() { format!("Problem (details in PCStats-log.txt): {}", problems.join("; ")) }
            else if !waiting.is_empty() { "Still loading more sensors...".into() }
            else { "Sensor reading based on LibreHardwareMonitor (MPL 2.0)".into() };
        let status = if status == said { None } else { said = status.clone(); Some(status) };
        send(Update { layout, values, status });
        let pause = if !waiting.is_empty() { 100 } else if MINIMISED.load(Relaxed) { 5000 } else { 1000 };
        unsafe { WaitForSingleObject(WAKE.load(Relaxed) as _, pause); }
    }
}

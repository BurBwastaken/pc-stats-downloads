//! Intel graphics, built in and on a card. MPL 2.0, see mod.rs.
use super::*;
use super::d3d::{actual, devices, Adapter, Nodes};
use super::pawnio::PawnIo;
use std::rc::Rc;
use std::time::Instant;

type H = isize;
struct Gcl {
    properties: Option<unsafe extern "C" fn(H, *mut u64) -> i32>,
    telemetry: Option<unsafe extern "C" fn(H, *mut u64) -> i32>,
    fans: Option<unsafe extern "C" fn(H, *mut u32, *mut H) -> i32>,
    fan: Option<unsafe extern "C" fn(H, i32, *mut i32) -> i32>,
    clocks: Option<unsafe extern "C" fn(H, *mut u32, *mut H) -> i32>,
    clock_kind: Option<unsafe extern "C" fn(H, *mut u32) -> i32>,
    clock_state: Option<unsafe extern "C" fn(H, *mut u64) -> i32>,
}

/// The driver's answer about power, clocks and temperatures.
struct Telemetry([u64; 132]);
impl Telemetry {
    fn get(&self, at: usize) -> Option<f64> {
        let i = at / 8;
        if self.0[i] as u32 & 0xFF == 0 { return None }
        let raw = self.0[i + 2];
        Some(match self.0[i + 1] as u32 {
            0 => raw as i8 as f64, 1 => raw as u8 as f64, 2 => raw as i16 as f64, 3 => raw as u16 as f64, 4 => raw as i32 as f64, 5 => raw as u32 as f64,
            6 => raw as i64 as f64, 7 => raw as f64, 8 => f32::from_bits(raw as u32) as f64, 9 => f64::from_bits(raw), _ => return None })
    }
}

impl Gcl {
    fn open() -> Option<(Gcl, Vec<H>)> {
        let dll = library("ControlLib.dll");
        if dll == 0 { return None }
        let init = import!(dll, "ctlInit", fn(*mut u32, *mut H) -> i32)?;
        let list = import!(dll, "ctlEnumerateDevices", fn(H, *mut u32, *mut H) -> i32)?;
        let mut args = [0u32; 9];
        args[0] = 36;
        args[2] = 65537;
        args[3] = 1;
        let mut api = 0;
        if unsafe { init(args.as_mut_ptr(), &mut api) } != 0 { return None }
        let handles = every(list, api);
        Some((Gcl {
            properties: import!(dll, "ctlGetDeviceProperties", fn(H, *mut u64) -> i32),
            telemetry: import!(dll, "ctlPowerTelemetryGet", fn(H, *mut u64) -> i32),
            fans: import!(dll, "ctlEnumFans", fn(H, *mut u32, *mut H) -> i32),
            fan: import!(dll, "ctlFanGetState", fn(H, i32, *mut i32) -> i32),
            clocks: import!(dll, "ctlEnumFrequencyDomains", fn(H, *mut u32, *mut H) -> i32),
            clock_kind: import!(dll, "ctlFrequencyGetProperties", fn(H, *mut u32) -> i32),
            clock_state: import!(dll, "ctlFrequencyGetState", fn(H, *mut u64) -> i32),
        }, handles))
    }

    fn describe(&self, h: H) -> Option<[u32; 80]> {
        let mut b = [0u64; 40];
        b[0] = 320 | 2 << 32;
        if unsafe { self.properties?(h, b.as_mut_ptr()) } != 0 { return None }
        let w: [u32; 80] = std::array::from_fn(|i| (b[i / 2] >> (i % 2 * 32)) as u32);
        if w[5] == 1 { Some(w) } else { None }
    }

    fn read(&self, h: H) -> Option<Telemetry> {
        let mut t = Telemetry([0; 132]);
        t.0[0] = 1056 | 1 << 32;
        if unsafe { self.telemetry?(h, t.0.as_mut_ptr()) } == 0 { Some(t) } else { None }
    }
}

fn every(f: unsafe extern "C" fn(H, *mut u32, *mut H) -> i32, h: H) -> Vec<H> {
    let mut n = 0;
    if unsafe { f(h, &mut n, std::ptr::null_mut()) } != 0 || n == 0 || n > 64 { return Vec::new() }
    let mut list = vec![0; n as usize];
    if unsafe { f(h, &mut n, list.as_mut_ptr()) } != 0 { return Vec::new() }
    list.truncate(n as usize);
    list
}

/// `energy` is how much energy one step of the processor's counter is, or None without an Intel processor.
pub fn find(out: &mut Vec<Box<dyn Device>>, energy: Option<f32>) {
    let (gcl, handles) = match Gcl::open() { Some((g, h)) => (Some(Rc::new(g)), h), None => (None, Vec::new()) };
    let mut built_in = None;
    if let Some(g) = &gcl {
        for h in handles {
            let Some(p) = g.describe(h) else { continue };
            if p[47] & 1 != 0 { built_in = built_in.or(Some(h)); continue }
            out.push(Box::new(Card::new(g.clone(), h, &p)));
        }
    }
    let Some(energy) = energy else { return };
    for path in devices() {
        if !path.contains("VEN_8086") { continue }
        let Some(adapter) = Adapter::open(&path) else { continue };
        if !adapter.integrated { continue }
        out.push(Box::new(BuiltIn::new(gcl.clone().zip(built_in), &path, adapter, energy)));
    }
}

struct BuiltIn { hw: Hw, gcl: Option<(Rc<Gcl>, H)>, temperature: Option<usize>, clock: Option<usize>, io: PawnIo, energy: f32, power: Option<usize>, last: (u32, Instant), nodes: Nodes }

impl BuiltIn {
    fn new(gcl: Option<(Rc<Gcl>, H)>, path: &str, adapter: Adapter, energy: f32) -> BuiltIn {
        let name = registry(&format!("SYSTEM\\CurrentControlSet\\Enum\\{}", actual(path)), "DeviceDesc")
            .and_then(|x| x.rsplit(';').next().map(str::to_string)).unwrap_or("Intel Integrated Graphics".into());
        let mut hw = Hw::new(&name, HwType::GpuIntel);
        let t = gcl.as_ref().and_then(|(g, h)| g.read(*h));
        let temperature = t.as_ref().and_then(|t| t.get(104)).map(|_| hw.add("GPU Core", Kind::Temperature));
        let clock = t.as_ref().and_then(|t| t.get(80)).map(|_| hw.add("GPU Core", Kind::Clock));
        let io = PawnIo::load(include_bytes!("../data/IntelMSR.bin"));
        let mut raw = [0i64];
        let power = if energy != 0.0 && io.run("ioctl_read_msr", &[1601], &mut raw) { Some(hw.add("GPU Power", Kind::Power)) } else { None };
        let nodes = Nodes::new(adapter, &mut hw);
        BuiltIn { hw, gcl, temperature, clock, io, energy, power, last: (raw[0] as u32, Instant::now()), nodes }
    }
}

impl Device for BuiltIn {
    fn hw(&self) -> &Hw { &self.hw }
    fn update(&mut self) {
        if self.temperature.is_some() || self.clock.is_some() {
            let t = self.gcl.as_ref().and_then(|(g, h)| g.read(*h));
            for (s, at) in [(self.temperature, 104), (self.clock, 80)] {
                if let Some(s) = s { self.hw.set(s, t.as_ref().and_then(|t| t.get(at)).map(|x| x as f32)) }
            }
        }
        if let Some(s) = self.power {
            let mut raw = [0i64];
            let gone = self.last.1.elapsed().as_secs_f32();
            if gone >= 0.01 && self.io.run("ioctl_read_msr", &[1601], &mut raw) {
                let now = raw[0] as u32;
                self.hw.put(s, self.energy * now.wrapping_sub(self.last.0) as f32 / gone);
                self.last = (now, Instant::now());
            }
        }
        self.nodes.update(&mut self.hw);
    }
}

struct Card { hw: Hw, gcl: Rc<Gcl>, h: H, fans: Vec<usize>, time: f64, last: [Option<f64>; 5], memory: Option<Adapter> }

const RATES: [(usize, usize); 5] = [(32, 4), (416, 5), (128, 6), (152, 7), (176, 8)];

impl Card {
    fn new(gcl: Rc<Gcl>, h: H, p: &[u32; 80]) -> Card {
        let bytes: Vec<u8> = p[22..47].iter().flat_map(|x| x.to_le_bytes()).collect();
        let mut hw = Hw::new(&from_ascii(&bytes), HwType::GpuIntel);
        for (n, k) in [("GPU Core", Kind::Temperature), ("GPU Memory", Kind::Temperature), ("GPU Core", Kind::Clock), ("GPU Memory", Kind::Clock),
            ("GPU Package", Kind::Power), ("GPU Total", Kind::Power), ("GPU Core", Kind::Load), ("GPU Render/Compute", Kind::Load), ("GPU Media", Kind::Load), ("GPU Memory", Kind::Load)] { hw.make(n, k); }
        let n = gcl.fans.map(|f| every(f, h).len()).unwrap_or(0);
        let fans = (1..=n).map(|i| hw.make(if n == 1 { "GPU Fan".to_string() } else { format!("GPU Fan {i}") }, Kind::Fan)).collect();
        let memory = devices().iter().filter(|d| has(d, &format!("VEN_{:X}", p[16])) && has(d, &format!("DEV_{:X}", p[17]))).find_map(|d| Adapter::open(d));
        let mut c = Card { hw, gcl, h, fans, time: f64::NAN, last: [None; 5], memory };
        c.update();
        c
    }

    fn memory_clock(&self) -> Option<f64> {
        let g = &self.gcl;
        for c in every(g.clocks?, self.h) {
            let mut p = [0u32; 8];
            p[0] = 32;
            if unsafe { g.clock_kind?(c, p.as_mut_ptr()) } != 0 || p[2] != 1 { continue }
            let mut s = [0u64; 7];
            s[0] = 56;
            if unsafe { g.clock_state?(c, s.as_mut_ptr()) } == 0 && f64::from_bits(s[5]) >= 0.0 { return Some(f64::from_bits(s[5]) / 8.0) }
        }
        None
    }
}

impl Device for Card {
    fn hw(&self) -> &Hw { &self.hw }
    fn update(&mut self) {
        let Some(t) = self.gcl.read(self.h) else { return };
        let now = t.get(8).unwrap_or(f64::NAN);
        let gone = now - self.time;
        self.time = now;
        for (i, (at, s)) in RATES.into_iter().enumerate() {
            let v = t.get(at);
            match (v, self.last[i]) {
                (Some(v), Some(old)) if gone > 0.0 => {
                    let rate = ((v - old) / gone).max(0.0);
                    self.hw.put(s, if i < 2 { rate } else { (rate * 100.0).min(100.0) } as f32);
                }
                _ => self.hw.set(s, None),
            }
            self.last[i] = v;
        }
        for (s, v) in [(0, t.get(104)), (1, t.get(368)), (2, t.get(80)), (3, self.memory_clock().or(t.get(272)))] {
            match v { Some(v) => self.hw.put(s, v as f32), None => self.hw.set(s, None) }
        }
        if let Some((total, used)) = self.memory.as_ref().and_then(|a| a.memory()) {
            if total > 0 { self.hw.put(9, (used as f64 / total as f64 * 100.0) as f32) }
        }
        if let (Some(list), Some(read)) = (self.gcl.fans, self.gcl.fan) {
            for (h, s) in every(list, self.h).into_iter().zip(&self.fans) {
                let mut v = -1;
                if unsafe { read(h, 0, &mut v) } == 0 && v >= 0 { self.hw.put(*s, v as f32) } else { self.hw.set(*s, None) }
            }
        }
    }
}

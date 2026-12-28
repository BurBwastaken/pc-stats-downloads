//! Processors: load, temperature, clocks and power. MPL 2.0, see mod.rs.
use super::pawnio::{self, PawnIo};
use super::*;
use core::arch::x86_64::{__cpuid_count, _rdtsc};
use std::collections::BTreeMap;
use std::time::Instant;
use windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY;
use windows_sys::Win32::System::Threading::*;

#[derive(Clone, Copy, PartialEq)]
enum Vendor { Intel, Amd, Other }

#[derive(Clone)]
struct Thread {
    group: u16, thread: usize, vendor: Vendor, name: String, family: u32, model: u32, stepping: u32, core_type: u32,
    leaf1_edx: u32, leaf6_eax: u32, ext7_edx: u32, ext1e: [u32; 2], processor: u32, core: u32,
}

fn pin(group: u16, thread: usize) -> Option<GROUP_AFFINITY> {
    unsafe {
        let want = GROUP_AFFINITY { Mask: 1 << thread, Group: group, Reserved: [0; 3] };
        let mut before: GROUP_AFFINITY = std::mem::zeroed();
        if SetThreadGroupAffinity(GetCurrentThread(), &want, &mut before) == 0 { None } else { Some(before) }
    }
}
fn unpin(before: Option<GROUP_AFFINITY>) {
    if let Some(b) = before { unsafe { SetThreadGroupAffinity(GetCurrentThread(), &b, std::ptr::null_mut()); } }
}

fn log2(mut x: i64) -> u32 {
    if x <= 0 { return 0 }
    x -= 1;
    let mut n = 0;
    while x > 0 { x >>= 1; n += 1 }
    n
}

fn identify(group: u16, thread: usize) -> Option<Thread> {
    #[allow(unused_unsafe)]
    let id = |leaf: u32| { let r = unsafe { __cpuid_count(leaf, 0) }; [r.eax, r.ebx, r.ecx, r.edx] };
    let zero = id(0);
    if zero[0] == 0 { return None }
    let text = |r: &[u32]| -> String { r.iter().flat_map(|v| v.to_le_bytes()).map(|b| if b == 0 { ' ' } else { b as char }).collect() };
    let vendor = match text(&[zero[1], zero[3], zero[2]]).as_str() { "GenuineIntel" => Vendor::Intel, "AuthenticAMD" => Vendor::Amd, _ => Vendor::Other };
    let (top, ext) = (zero[0], id(0x8000_0000)[0]);
    if ext <= 0x8000_0000 { return None }
    let ext_top = ext - 0x8000_0000;
    let at = |leaf: u32| if leaf <= top { id(leaf) } else { [0; 4] };
    let ext_at = |leaf: u32| if leaf <= ext_top { id(0x8000_0000 + leaf) } else { [0; 4] };
    let mut name = [2, 3, 4].map(|l| text(&id(0x8000_0000 + l))).concat();
    for part in ["(R)", "(TM)", "(tm)", "CPU", "Dual-Core Processor", "Triple-Core Processor", "Quad-Core Processor", "Six-Core Processor", "Eight-Core Processor",
        "64-Core Processor", "32-Core Processor", "24-Core Processor", "16-Core Processor", "12-Core Processor", "8-Core Processor", "6-Core Processor"] {
        name = name.replace(part, "");
    }
    while name.contains("  ") { name = name.replace("  ", " ") }
    if let Some(i) = name.rfind('@') { name.truncate(i) }
    let one = at(1);
    let family = ((one[0] & 0xFF0_0000) >> 20) + ((one[0] & 0xF00) >> 8);
    let apic = one[1] >> 24;
    let (thread_bits, core_bits) = match vendor {
        Vendor::Intel => {
            let per_package = (one[1] >> 16) & 0xFF;
            let cores = if top < 4 { 1 } else { ((id(4)[0] >> 26) & 0x3F) + 1 };
            (log2((per_package / cores) as i64), log2(cores as i64))
        }
        Vendor::Amd => {
            let ecx = ext_at(8)[2];
            let bits = log2(if ext_top < 8 { 1 } else { (ecx & 0xFF) as i64 + 1 });
            (0, if family == 23 || family == 25 { match (ecx >> 12) & 0xF { 4 => 4, 5 => 5, 6 => 6, _ => bits } } else { bits })
        }
        _ => (0, 0),
    };
    let processor = apic >> (core_bits + thread_bits);
    let e = ext_at(30);
    Some(Thread {
        group, thread, vendor, name: name.trim().to_string(), family,
        model: ((one[0] & 0xF_0000) >> 12) + ((one[0] & 0xF0) >> 4), stepping: one[0] & 0xF,
        core_type: if vendor == Vendor::Intel && top >= 26 { id(26)[0] >> 24 } else { 0 },
        leaf1_edx: one[3], leaf6_eax: at(6)[0], ext7_edx: ext_at(7)[3], ext1e: [e[1], e[2]],
        processor, core: (apic >> thread_bits) - (processor << core_bits),
    })
}

pub fn find(out: &mut Vec<Box<dyn Device>>) {
    let mut processors: BTreeMap<u32, BTreeMap<u32, Vec<Thread>>> = BTreeMap::new();
    for group in 0..unsafe { GetActiveProcessorGroupCount() } {
        for thread in 0..64 {
            let Some(before) = pin(group, thread) else { continue };
            let found = identify(group, thread);
            unpin(Some(before));
            if let Some(t) = found { processors.entry(t.processor).or_default().entry(t.core).or_default().push(t) }
        }
    }
    for cores in processors.into_values() {
        let cores: Vec<Vec<Thread>> = cores.into_values().collect();
        let (vendor, family) = (cores[0][0].vendor, cores[0][0].family);
        match (vendor, family) {
            (Vendor::Intel, _) => out.push(Box::new(Intel::new(cores))),
            (Vendor::Amd, 15) => out.push(Box::new(K8::new(cores))),
            (Vendor::Amd, 23 | 25 | 26) => out.push(Box::new(Zen::new(cores))),
            _ => out.push(Box::new(Generic::new(cores))),
        }
    }
}

// ---- What every processor has: load, and how fast its clock counter ticks ----

struct Load { ids: Vec<Option<usize>>, total: Option<usize>, top: Option<usize>, idle: Vec<i64>, all: Vec<i64>, buffer: Vec<[i64; 6]> }

#[link(name = "ntdll")]
extern "system" { pub fn NtQuerySystemInformation(class: u32, buffer: *mut core::ffi::c_void, size: u32, got: *mut u32) -> i32; }

struct Generic { hw: Hw, cores: Vec<Vec<Thread>>, load: Load, has_counter: bool, steady: bool, mhz: f64, last: Option<(Instant, u64)> }

impl Generic {
    fn new(cores: Vec<Vec<Thread>>) -> Generic {
        let first = cores[0][0].clone();
        let mut hw = Hw::new(&first.name, HwType::Cpu);
        let count: usize = cores.iter().map(|c| c.len()).sum();
        let mut load = Load { ids: vec![None; count], total: None, top: None, idle: vec![], all: vec![], buffer: vec![[0; 6]; 64] };
        if load.read() {
            for (i, core) in cores.iter().enumerate() {
                for (j, t) in core.iter().enumerate() {
                    if t.thread >= count { continue }
                    let mut name = Generic::core_name(cores.len(), i);
                    if core.len() > 1 { name += &format!(" Thread #{}", j + 1) }
                    load.ids[t.thread] = Some(hw.add(name, Kind::Load));
                }
            }
            if cores.len() > 1 {
                load.total = Some(hw.add("CPU Total", Kind::Load));
                load.top = Some(hw.add("CPU Core Max", Kind::Load));
            }
        }
        let has_counter = first.leaf1_edx & 0x10 != 0;
        let mut mhz = 0.0;
        if has_counter {
            let before = pin(first.group, first.thread);
            let (t, c) = (Instant::now(), unsafe { _rdtsc() });
            pawnio::sleep(50);
            let ticks = unsafe { _rdtsc() } - c;
            mhz = ticks as f64 / t.elapsed().as_secs_f64() / 1e6;
            unpin(before);
        }
        Generic { hw, cores, load, has_counter, steady: first.ext7_edx & 0x100 != 0, mhz, last: None }
    }

    fn core_name(count: usize, i: usize) -> String { if count == 1 { "CPU Core".into() } else { format!("CPU Core #{}", i + 1) } }

    fn refresh(&mut self) {
        if self.has_counter && self.steady {
            let before = pin(self.cores[0][0].group, self.cores[0][0].thread);
            let start = Instant::now();
            let ticks = unsafe { _rdtsc() };
            let now = Instant::now();
            unpin(before);
            if (now - start).as_secs_f64() < 0.0001 {
                if let Some((then, count)) = self.last {
                    let s = (now - then).as_secs_f64();
                    if s > 0.5 && s < 2.0 { self.mhz = ticks.wrapping_sub(count) as f64 / (1e6 * s) }
                }
                self.last = Some((now, ticks));
            }
        }
        self.load.update(&mut self.hw);
    }
}

impl Load {
    /// Reads how long each thread has been idle. Returns false if Windows won't say.
    fn read(&mut self) -> bool {
        let mut got = 0;
        loop {
            let size = (self.buffer.len() * 48) as u32;
            let r = unsafe { NtQuerySystemInformation(8, self.buffer.as_mut_ptr() as _, size, &mut got) };
            if r == 0 { break }
            if r as u32 != 0xC000_0004 || got <= size { return false }
            self.buffer.resize(got as usize / 48 + 1, [0; 6]);
        }
        let n = got as usize / 48;
        self.idle = self.buffer[..n].iter().map(|b| b[0]).collect();
        self.all = self.buffer[..n].iter().map(|b| b[1] + b[2]).collect();
        true
    }

    fn update(&mut self, hw: &mut Hw) {
        if self.all.is_empty() { return }
        let (idle, all) = (std::mem::take(&mut self.idle), std::mem::take(&mut self.all));
        if !self.read() || self.all.iter().zip(&all).any(|(now, then)| now - then < 100_000) {
            // Too soon to measure anything, so keep the older numbers to compare with.
            (self.idle, self.all) = (idle, all);
            return;
        }
        let (mut sum, mut n, mut top) = (0.0, 0, 0f32);
        for i in 0..self.ids.len().min(idle.len()).min(self.idle.len()) {
            let free = ((self.idle[i] - idle[i]) as f64 / (self.all[i] - all[i]) as f64).clamp(0.0, 1.0);
            let value = ((100.0 * (1.0 - free)) * 100.0).round() as f32 / 100.0;
            if let Some(id) = self.ids[i] {
                hw.set(id, Some(value));
                top = top.max(value);
            }
            sum += free;
            n += 1;
        }
        let total = if n > 0 { (1.0 - sum / n as f64).clamp(0.0, 1.0) } else { 0.0 };
        if let Some(id) = self.total { hw.set(id, Some((total * 10000.0).round() as f32 / 100.0)) }
        if let Some(id) = self.top { hw.set(id, Some(top)) }
    }
}

impl Device for Generic {
    fn hw(&self) -> &Hw { &self.hw }
    fn update(&mut self) { self.refresh() }
}

// ---- Intel ----

#[derive(Clone, Copy, PartialEq)]
enum Arch { Old, Nehalem, Modern, SmallAtom, Unknown }

struct Intel {
    base: Generic, io: PawnIo, arch: Arch, tj: Vec<f32>, multiplier: f64, energy_unit: f32,
    max: Option<(usize, usize)>, temps: Vec<usize>, package: Option<usize>, distance: Vec<usize>,
    bus: usize, clocks: Vec<usize>, powers: Vec<(u32, usize, u32, Instant)>,
}

fn msr_at(io: &PawnIo, t: &Thread, index: u32) -> u64 {
    let before = pin(t.group, t.thread);
    let v = io.msr(index);
    unpin(before);
    v
}

/// How much energy one step of an Intel processor's counters is. Set once that processor is found.
pub static INTEL_UNIT: std::sync::OnceLock<f32> = std::sync::OnceLock::new();

impl Intel {
    fn new(cores: Vec<Vec<Thread>>) -> Intel {
        let mut base = Generic::new(cores);
        let io = PawnIo::load(include_bytes!("../data/IntelMSR.bin"));
        let t = base.cores[0][0].clone();
        let n = base.cores.len();
        // Older chips have a fixed limit, newer ones say what it is.
        let (arch, fixed) = match (t.family, t.model) {
            (6, 15) => (Arch::Old, Some(match (t.stepping, n) { (6, 2) => 90.0, (6, 4) | (11, _) => 100.0, _ => 95.0 })),
            (6, 23) => (Arch::Old, Some(100.0)),
            (6, 28) => (Arch::Old, Some(if t.stepping == 10 { 100.0 } else { 90.0 })),
            (6, 54) => (Arch::Old, None),
            (6, 26 | 30 | 31 | 37 | 44 | 46 | 47) => (Arch::Nehalem, None),
            (6, 55 | 74 | 77 | 90 | 93 | 76) => (Arch::SmallAtom, None),
            (6, 42 | 45 | 58 | 62 | 60 | 63 | 69 | 70 | 61 | 71 | 79 | 86 | 78 | 85 | 94 | 142 | 158 | 92 | 95 | 122 | 102 | 106 | 108 | 125 | 126 | 165 | 166 | 134
                | 140 | 141 | 151 | 154 | 190 | 183 | 186 | 191 | 170 | 172 | 156 | 167 | 197 | 198 | 189 | 143 | 150) => (Arch::Modern, None),
            (15, m) if m <= 4 || m == 6 => (Arch::Old, Some(100.0)),
            _ => (Arch::Unknown, Some(100.0)),
        };
        let tj: Vec<f32> = base.cores.iter().map(|c| fixed.unwrap_or_else(|| {
            let v = (msr_at(&io, &c[0], 418) >> 16) & 0xFF;
            v as f32
        })).collect();
        let multiplier = match arch {
            Arch::Old => { let edx = (io.msr(408) >> 32) as u32; ((edx >> 8) & 0x1F) as f64 + 0.5 * ((edx >> 14) & 1) as f64 }
            Arch::Unknown => 0.0,
            _ => ((io.msr(206) >> 8) & 0xFF) as f64,
        };
        let (mut p, mut e) = (0, 0);
        let names: Vec<String> = (0..n).map(|i| match base.cores[i][0].core_type {
            0x40 => { p += 1; format!("P-Core #{p}") }
            0x20 => { e += 1; format!("E-Core #{e}") }
            _ => Generic::core_name(n, i),
        }).collect();
        // Without the driver there is nothing to show for these.
        let known = arch != Arch::Unknown && io.loaded();
        let (per_core, whole) = (known && t.leaf6_eax & 1 != 0, known && t.leaf6_eax & 0x40 != 0);
        let hw = &mut base.hw;
        let max = if whole && n > 1 { Some((hw.add("Core Max", Kind::Temperature), hw.add("Core Average", Kind::Temperature))) } else { None };
        let temps = if per_core { names.iter().map(|s| hw.add(s.as_str(), Kind::Temperature)).collect() } else { vec![] };
        let package = if whole { Some(hw.add("CPU Package", Kind::Temperature)) } else { None };
        let distance = if per_core { names.iter().map(|s| hw.add(format!("{s} Distance to TjMax"), Kind::Temperature)).collect() } else { vec![] };
        let bus = hw.make("Bus Speed", Kind::Clock);
        let clocks = names.iter().map(|s| if base.has_counter && known { hw.add(s.as_str(), Kind::Clock) } else { hw.make(s.as_str(), Kind::Clock) }).collect();
        let mut energy_unit = 0.0;
        let mut powers = vec![];
        if known && matches!(arch, Arch::Modern | Arch::SmallAtom) {
            let shift = (io.msr(1542) >> 8) as u32 & 31;
            energy_unit = if arch == Arch::SmallAtom { 1e-6 * (1u32 << shift) as f32 } else { 1.0 / (1u32 << shift) as f32 };
            for (msr, name) in [(1553, "CPU Package"), (1593, "CPU Cores"), (1561, "CPU Memory"), (1613, "CPU Platform")] {
                powers.push((msr, hw.add(name, Kind::Power), io.msr(msr) as u32, Instant::now()));
            }
        }
        let _ = INTEL_UNIT.set(energy_unit);
        Intel { base, io, arch, tj, multiplier, energy_unit, max, temps, package, distance, bus, clocks, powers }
    }
}

impl Device for Intel {
    fn hw(&self) -> &Hw { &self.base.hw }
    fn update(&mut self) {
        self.base.refresh();
        if !self.io.loaded() { return }
        let (mut top, mut sum) = (f32::MIN, 0.0);
        for i in 0..self.temps.len() {
            let v = msr_at(&self.io, &self.base.cores[i][0], 412) as u32;
            let hw = &mut self.base.hw;
            if v & 0x8000_0000 != 0 {
                let below = ((v & 0x7F_0000) >> 16) as f32;
                let value = self.tj[i] - below;
                hw.set(self.temps[i], Some(value));
                hw.set(self.distance[i], Some(below));
                sum += value;
                top = top.max(value);
            } else {
                hw.set(self.temps[i], None);
                hw.set(self.distance[i], None);
            }
        }
        if let (Some((max, average)), true) = (self.max, top != f32::MIN) {
            self.base.hw.set(max, Some(top));
            self.base.hw.set(average, Some(sum / self.temps.len() as f32));
        }
        if let Some(id) = self.package {
            let v = msr_at(&self.io, &self.base.cores[0][0], 433) as u32;
            self.base.hw.set(id, if v & 0x8000_0000 != 0 { Some(self.tj[0] - ((v & 0x7F_0000) >> 16) as f32) } else { None });
        }
        if self.base.has_counter && self.multiplier > 0.0 {
            let bus = self.base.mhz / self.multiplier;
            for i in 0..self.clocks.len() {
                pawnio::sleep(1);
                let v = msr_at(&self.io, &self.base.cores[i][0], 408) as u32;
                let times = match self.arch {
                    Arch::Nehalem => (v & 0xFF) as f64,
                    Arch::Old | Arch::Unknown => ((v >> 8) & 0x1F) as f64 + 0.5 * ((v >> 14) & 1) as f64,
                    _ => ((v >> 8) & 0xFF) as f64,
                };
                self.base.hw.set(self.clocks[i], Some((times * bus) as f32));
            }
            if bus > 0.0 { self.base.hw.put(self.bus, bus as f32) }
        }
        for (msr, id, last, at) in &mut self.powers {
            let now = Instant::now();
            let v = self.io.msr(*msr) as u32;
            let s = (now - *at).as_secs_f32();
            if s < 0.01 { continue }
            self.base.hw.set(*id, Some(self.energy_unit * v.wrapping_sub(*last) as f32 / s));
            (*last, *at) = (v, now);
        }
    }
}

// ---- AMD Ryzen, Threadripper and Epyc ----

struct ZenCore { thread: Thread, node: u32, clock: usize, effective: usize, power: usize, last_power: Option<(u32, Instant)>, last: Option<(u64, u64, Instant)>, mhz: f64, effective_mhz: f64 }

struct Zen {
    base: Generic, io: PawnIo, smu: Option<Smu>, cores: Vec<ZenCore>, package: usize, last_power: Option<(u32, Instant)>,
    tctl: usize, tdie: usize, both: usize, bus: usize, average: usize, average_effective: usize,
    ccds: [Option<usize>; 8], ccd_max: Option<usize>, ccd_average: Option<usize>,
}

struct Smu { io: PawnIo, sensors: Vec<(usize, f32, usize)>, table: Vec<i64> }

impl Smu {
    /// Finds the extra readings some Ryzen chips keep in a table.
    fn find(hw: &mut Hw) -> Option<Smu> {
        let io = PawnIo::load(include_bytes!("../data/RyzenSMU.bin"));
        if !io.loaded() { return None }
        let code = io.one("ioctl_get_code_name", &[]);
        let mut out = [0i64; 2];
        { let _held = pawnio::pci().wait(5000)?; io.run("ioctl_resolve_pm_table", &[], &mut out); }
        let version = out[0] as u32;
        let size = super::board::pm_table_size(code, version)?;
        let sensors = super::board::pm_table(version)?.into_iter().map(|(index, kind, scale, name)| (index, scale, hw.make(name, kind))).collect();
        Some(Smu { io, sensors, table: vec![0; (size as usize + 7) / 8] })
    }

    fn update(&mut self, hw: &mut Hw) {
        let Some(_held) = pawnio::pci().wait(5000) else { return };
        self.io.run("ioctl_update_pm_table", &[], &mut []);
        if !self.io.run("ioctl_read_pm_table", &[], &mut self.table) { return }
        for &(index, scale, id) in &self.sensors {
            let Some(pair) = self.table.get(index / 2) else { continue };
            let value = f32::from_bits(if index % 2 == 0 { *pair as u32 } else { (*pair >> 32) as u32 }) * scale;
            hw.set(id, Some(value));
            if value != 0.0 { hw.show(id) }
        }
    }
}

fn watts(unit: f64, now: u32, at: Instant, last: &mut Option<(u32, Instant)>) -> Option<f32> {
    let before = last.replace((now, at))?;
    let s = (at - before.1).as_secs_f64();
    if s > 0.0 { Some((unit * now.wrapping_sub(before.0) as f64 / s) as f32) } else { None }
}

impl Zen {
    fn new(cores: Vec<Vec<Thread>>) -> Zen {
        let mut base = Generic::new(cores);
        let io = PawnIo::load(include_bytes!("../data/AMDFamily17.bin"));
        let ready = io.loaded();
        let hw = &mut base.hw;
        let mut new = |name: String, kind, show| if show && ready { hw.add(name, kind) } else { hw.make(name, kind) };
        let package = new("Package".into(), Kind::Power, true);
        let tctl = new("Core (Tctl)".into(), Kind::Temperature, false);
        let tdie = new("Core (Tdie)".into(), Kind::Temperature, false);
        let both = new("Core (Tctl/Tdie)".into(), Kind::Temperature, false);
        let bus = new("Bus Speed".into(), Kind::Clock, false);
        let average = new("Cores (Average)".into(), Kind::Clock, true);
        let average_effective = new("Cores (Average Effective)".into(), Kind::Clock, true);
        let smu = Smu::find(hw);
        let mut firsts: Vec<&Vec<Thread>> = base.cores.iter().collect();
        firsts.sort_by_key(|c| c[0].ext1e[0] & 0xFF);
        let mut found: Vec<ZenCore> = vec![];
        let mut last = None;
        for c in firsts {
            let t = &c[0];
            let id = t.ext1e[0] & 0xFF;
            // The second thread of a core shares its numbers.
            if last.replace(id) == Some(id) { continue }
            let n = found.len() + 1;
            let mut new = |name: String, kind| if ready { hw.add(name, kind) } else { hw.make(name, kind) };
            found.push(ZenCore { thread: t.clone(), node: t.ext1e[1] & 0xFF, clock: new(format!("Core #{n}"), Kind::Clock), effective: new(format!("Core #{n} (Effective)"), Kind::Clock),
                power: new(format!("Core #{n} (SMU)"), Kind::Power), last_power: None, last: None, mhz: 0.0, effective_mhz: 0.0 });
        }
        Zen { base, io, smu, cores: found, package, last_power: None, tctl, tdie, both, bus, average, average_effective, ccds: [None; 8], ccd_max: None, ccd_average: None }
    }

    fn temperatures(&mut self, model: u32) {
        let Some(_held) = pawnio::pci().wait(10) else { return };
        let smn = |at: u32| self.io.one("ioctl_read_smn", &[at as i64]) as u32;
        let hw = &mut self.base.hw;
        let raw = smn(366592);
        let mut t = ((raw >> 21) * 125) as f32 * 0.001;
        if raw & 0x80000 != 0 { t -= 49.0 }
        let name = &self.cores[0].thread.name;
        let any = |list: &[&str]| list.iter().any(|p| name.contains(p));
        let offset = if any(&["1600X", "1700X", "1800X"]) { -20.0 } else if any(&["Threadripper 19", "Threadripper 29"]) { -27.0 } else if any(&["2700X"]) { -10.0 } else { 0.0 };
        if offset < 0.0 {
            hw.put(self.tctl, t);
            hw.put(self.tdie, t + offset);
        } else { hw.put(self.both, t) }
        let start = match model { 49 | 33 | 113 => 366932, 68 | 97 => 367368, _ => return };
        for i in 0..8 {
            let raw = smn(start + i as u32 * 4) & 0xFFF;
            let t = (raw as i32 * 125 - 305000) as f32 * 0.001;
            if raw == 0 || t >= 125.0 { continue }
            let id = *self.ccds[i].get_or_insert_with(|| hw.add(format!("CCD{} (Tdie)", i + 1), Kind::Temperature));
            hw.set(id, Some(t));
        }
        let values: Vec<f32> = self.ccds.iter().flatten().filter_map(|i| hw.get(*i)).collect();
        if values.len() > 1 {
            let max = *self.ccd_max.get_or_insert_with(|| hw.add("CCDs Max (Tdie)", Kind::Temperature));
            let average = *self.ccd_average.get_or_insert_with(|| hw.add("CCDs Average (Tdie)", Kind::Temperature));
            hw.set(max, Some(values.iter().copied().fold(f32::MIN, f32::max)));
            hw.set(average, Some(values.iter().sum::<f32>() / values.len() as f32));
        }
    }
}

impl Device for Zen {
    fn hw(&self) -> &Hw { &self.base.hw }
    fn update(&mut self) {
        self.base.refresh();
        if !self.io.loaded() || self.cores.is_empty() { return }
        let first = self.cores[0].thread.clone();
        let before = pin(first.group, first.thread);
        let unit = 0.5f64.powi(((self.io.msr(0xC001_0299) >> 8) & 0x1F) as i32);
        let energy = self.io.msr(0xC001_029B) as u32;
        let at = Instant::now();
        let p0 = self.io.msr(0xC001_0064) as u32;
        unpin(before);
        if let Some(w) = watts(unit, energy, at, &mut self.last_power) { self.base.hw.set(self.package, Some(w)) }
        self.temperatures(first.model);
        let times = if first.family == 26 { ((p0 & 0xFFF) * 5) as f64 / 100.0 } else { 2.0 * (p0 & 0xFF) as f64 / ((p0 >> 8) & 0x3F) as f64 };
        if times > 0.0 && times.is_finite() { self.base.hw.put(self.bus, (self.base.mhz / times) as f32) }
        if let Some(smu) = &mut self.smu { smu.update(&mut self.base.hw) }

        let bus = self.base.hw.get(self.bus).filter(|b| *b > 0.0).unwrap_or(100.0) as f64;
        for core in &mut self.cores {
            let before = pin(core.thread.group, core.thread.thread);
            let unit = 0.5f64.powi(((self.io.msr(0xC001_0299) >> 8) & 0x1F) as i32);
            let energy = self.io.msr(0xC001_029A) as u32;
            let at = Instant::now();
            let state = self.io.msr(0xC001_0293) as u32;
            let sampled = Instant::now();
            let (mperf, aperf) = (self.io.msr(0xC000_00E7), self.io.msr(0xC000_00E8));
            unpin(before);
            // How fast the core really ran since last time, counting the moments it slept.
            let mut valid = None;
            if let Some((m, a, then)) = core.last.replace((mperf, aperf, sampled)) {
                if mperf >= m && aperf >= a {
                    let (dm, da) = (mperf - m, aperf - a);
                    if dm == 0 || da == 0 || dm > 20_000_000_000 || da > 20_000_000_000 { core.last = None }
                    else {
                        core.effective_mhz = (da as f64 / ((sampled - then).as_secs_f64() * 1e6)).round();
                        valid = Some((dm, da));
                    }
                }
            }
            self.base.hw.set(core.effective, Some(core.effective_mhz as f32));
            if let Some((dm, da)) = valid {
                let mut mhz = if core.thread.family == 26 { ((state & 0xFFF) * 5) as f64 } else { (state & 0xFF) as f64 / ((state >> 8) & 0x3F) as f64 * bus * 2.0 };
                if da < dm { mhz *= da as f64 / dm as f64 }
                if mhz.is_finite() {
                    core.mhz = mhz.round();
                    self.base.hw.set(core.clock, Some(core.mhz as f32));
                }
            }
            if let Some(w) = watts(unit, energy, at, &mut core.last_power) { self.base.hw.set(core.power, Some(w)) }
        }
        // Each part of the chip counts the same, however many cores it has.
        let mut nodes: BTreeMap<u32, (f64, f64, f64)> = BTreeMap::new();
        for c in &self.cores {
            let n = nodes.entry(c.node).or_default();
            *n = (n.0 + c.mhz, n.1 + c.effective_mhz, n.2 + 1.0);
        }
        let n = nodes.len() as f64;
        self.base.hw.set(self.average, Some((nodes.values().map(|v| v.0 / v.2).sum::<f64>() / n).round() as f32));
        self.base.hw.set(self.average_effective, Some((nodes.values().map(|v| v.1 / v.2).sum::<f64>() / n).round() as f32));
    }
}

// ---- AMD Athlon 64 and its relatives ----

struct K8 { base: Generic, io: PawnIo, offset: f32, temps: Vec<usize>, clocks: Vec<usize>, bus: usize }

impl K8 {
    fn new(cores: Vec<Vec<Thread>>) -> K8 {
        let mut base = Generic::new(cores);
        let io = PawnIo::load(include_bytes!("../data/AMDFamily0F.bin"));
        let t = base.cores[0][0].clone();
        let offset = if t.model >= 105 && ![193, 108, 124].contains(&t.model) { -28.0 } else { -49.0 };
        let n = base.cores.len();
        let hw = &mut base.hw;
        let temps = if t.ext7_edx & 1 != 0 { (1..=n).map(|i| hw.make(format!("Core #{i}"), Kind::Temperature)).collect() } else { vec![] };
        let bus = hw.make("Bus Speed", Kind::Clock);
        let clocks = (0..n).map(|i| hw.make(Generic::core_name(n, i), Kind::Clock)).collect();
        K8 { base, io, offset, temps, clocks, bus }
    }
}

impl Device for K8 {
    fn hw(&self) -> &Hw { &self.base.hw }
    fn update(&mut self) {
        self.base.refresh();
        if !self.io.loaded() { return }
        if let Some(_held) = pawnio::pci().wait(10) {
            for (i, id) in self.temps.iter().enumerate() {
                let mut out = [0i64];
                if self.io.run("ioctl_get_thermtrip", &[0, i as i64], &mut out) { self.base.hw.put(*id, ((out[0] as u32 >> 16) & 0xFF) as f32 + self.offset) }
            }
        }
        if !self.base.has_counter { return }
        for i in 0..self.clocks.len() {
            pawnio::sleep(1);
            let v = msr_at(&self.io, &self.base.cores[i][0], 0xC001_0042) as u32;
            let (now, top) = (0.5 * ((v & 0x3F) + 8) as f64, 0.5 * (((v >> 16) & 0x3F) + 8) as f64);
            self.base.hw.put(self.clocks[i], (now * self.base.mhz / top) as f32);
            self.base.hw.put(self.bus, (self.base.mhz / top) as f32);
        }
    }
}

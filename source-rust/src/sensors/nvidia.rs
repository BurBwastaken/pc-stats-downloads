//! NVIDIA cards, through the driver's own libraries. MPL 2.0, see mod.rs.
use super::*;
use super::d3d::{actual, devices, Adapter, Nodes};

type Handle = isize;
type ByRef = Option<unsafe extern "C" fn(Handle, *mut u32) -> i32>;

struct Api {
    thermal: Option<unsafe extern "C" fn(Handle, i32, *mut u32) -> i32>,
    sensors: ByRef, clocks: ByRef, fans: ByRef, tach: ByRef, pstates: ByRef, usages: ByRef, topology: ByRef, memory: ByRef,
    power: Option<unsafe extern "C" fn(isize, *mut u32) -> i32>,
}

pub struct Nvidia {
    hw: Hw, api: Api, handle: Handle, display: Handle, nvml: isize,
    temperatures: Vec<usize>, hot: usize, junction: usize, mask: u32,
    clocks: Vec<(usize, usize)>, clock_version: u32,
    fans: Vec<usize>, loads: Vec<(usize, usize)>, powers: Vec<Option<usize>>,
    memory: usize, package: usize, nodes: Option<Nodes>,
}

/// Asks the driver to fill a block of `N` numbers that starts with its own size and version.
fn ask<const N: usize>(f: ByRef, h: Handle, version: u32) -> Option<[u32; N]> {
    let mut b = [0u32; N];
    b[0] = (N as u32 * 4) | version << 16;
    if unsafe { f?(h, b.as_mut_ptr()) } == 0 { Some(b) } else { None }
}

pub fn find(out: &mut Vec<Box<dyn Device>>) {
    let dll = library("nvapi64.dll");
    let Some(query) = import!(dll, "nvapi_QueryInterface", fn(u32) -> isize) else { return };
    macro_rules! get {
        ($id:expr, fn($($a:ty),*)) => { unsafe { let p = query($id); if p == 0 { None } else { Some(std::mem::transmute::<isize, unsafe extern "C" fn($($a),*) -> i32>(p)) } } };
    }
    let (Some(init), Some(list)) = (get!(22079528, fn()), get!(3853292063, fn(*mut Handle, *mut i32))) else { return };
    let mut cards = [0isize; 64];
    let mut n = 0;
    if unsafe { init() } != 0 || unsafe { list(cards.as_mut_ptr(), &mut n) } != 0 { return }
    let mut displays: Vec<(Handle, Handle)> = Vec::new();
    if let (Some(display), Some(owners)) = (get!(2596131853, fn(i32, *mut Handle)), get!(888116486, fn(Handle, *mut Handle, *mut u32))) {
        for i in 0..64 {
            let (mut d, mut c, mut count) = (0isize, [0isize; 64], 0u32);
            if unsafe { display(i, &mut d) } != 0 { break }
            if unsafe { owners(d, c.as_mut_ptr(), &mut count) } != 0 { continue }
            for card in &c[..count.min(64) as usize] { if !displays.iter().any(|x| x.0 == *card) { displays.push((*card, d)) } }
        }
    }
    let mut ml = library("nvml.dll");
    if ml == 0 { if let Ok(p) = std::env::var("ProgramW6432") { ml = library(&format!("{p}\\NVIDIA Corporation\\NVSMI\\nvml.dll")) } }
    if import!(ml, "nvmlInit_v2", fn() -> i32).or(import!(ml, "nvmlInit", fn() -> i32)).map(|f| unsafe { f() }) != Some(0) { ml = 0 }

    for i in 0..(n.clamp(0, 64) as usize) {
        let handle = cards[i];
        let mut name = [0u8; 64];
        let mut title = String::from("NVIDIA");
        if let Some(f) = get!(3471740575, fn(Handle, *mut u8)) {
            if unsafe { f(handle, name.as_mut_ptr()) } == 0 {
                title = from_ascii(&name).trim().to_string();
                if !title.to_ascii_uppercase().starts_with("NVIDIA") { title = format!("NVIDIA {title}") }
            }
        }
        let api = Api {
            thermal: get!(3814984278, fn(Handle, i32, *mut u32)),
            sensors: get!(1711159981, fn(Handle, *mut u32)),
            clocks: get!(3702920899, fn(Handle, *mut u32)),
            fans: get!(900650472, fn(Handle, *mut u32)),
            tach: get!(1600160533, fn(Handle, *mut u32)),
            pstates: get!(1625215725, fn(Handle, *mut u32)),
            usages: get!(412753887, fn(Handle, *mut u32)),
            topology: get!(3989791310, fn(Handle, *mut u32)),
            memory: get!(2001381762, fn(Handle, *mut u32)),
            power: import!(ml, "nvmlDeviceGetPowerUsage", fn(isize, *mut u32) -> i32),
        };
        let mut bus = 0;
        let bus = get!(467712229, fn(Handle, *mut u32)).filter(|f| unsafe { f(handle, &mut bus) } == 0).map(|_| bus);
        let display = displays.iter().find(|x| x.0 == handle).map(|x| x.1).unwrap_or(0);
        out.push(Box::new(Nvidia::new(api, &title, i, handle, display, bus, ml)));
    }
}

impl Nvidia {
    fn new(api: Api, name: &str, index: usize, handle: Handle, display: Handle, bus: Option<u32>, ml: isize) -> Nvidia {
        let mut hw = Hw::new(name, HwType::GpuNvidia);
        let mut g = Nvidia { api, handle, display, nvml: 0, temperatures: Vec::new(), hot: 0, junction: 0, mask: 0, clocks: Vec::new(), clock_version: 1,
            fans: Vec::new(), loads: Vec::new(), powers: Vec::new(), memory: 0, package: 0, nodes: None, hw: Hw::new("", HwType::GpuNvidia) };
        if let Some(t) = g.thermal() {
            for i in 0..t[1].min(3) as usize {
                g.temperatures.push(hw.add(match t[2 + i * 5 + 4] {
                    1 => "GPU Core", 2 => "GPU Memory", 4 => "GPU Power Supply", 8 => "GPU Board", 9 => "GPU Visual Computing Board",
                    10 => "GPU Visual Computing Inlet", 11 => "GPU Visual Computing Outlet", _ => "GPU" }, Kind::Temperature));
            }
        }
        g.hot = hw.make("GPU Hot Spot", Kind::Temperature);
        g.junction = hw.make("GPU Memory Junction", Kind::Temperature);
        if g.api.sensors.is_some() {
            for bit in 0..32 {
                g.mask = 1 << bit;
                if g.more().is_none() { g.mask = if bit == 0 { 0 } else { g.mask - 1 }; break }
            }
        }
        for version in 1..=3 {
            let Some(c) = ask::<66>(g.api.clocks, handle, version) else { continue };
            g.clock_version = version;
            for (i, name) in [(0usize, "GPU Core"), (4, "GPU Memory"), (7, "GPU Shader"), (8, "GPU Video")] {
                if c[2 + i * 2] & 1 != 0 { g.clocks.push((i, hw.add(name, Kind::Clock))) }
            }
            if !g.clocks.is_empty() { break }
        }
        match ask::<426>(g.api.fans, handle, 1) {
            Some(f) if f[1] != 0 => for i in 1..=f[1].min(32) {
                g.fans.push(hw.add(if f[1] > 1 { format!("GPU Fan {i}") } else { "GPU Fan".into() }, Kind::Fan));
            },
            _ => if g.tach().is_some() { g.fans.push(hw.add("GPU", Kind::Fan)) },
        }
        let now = g.use_now();
        for (i, name) in ["GPU Core", "GPU Memory Controller", "GPU Video Engine", "GPU Bus"].into_iter().enumerate() {
            if now[i].is_some() { g.loads.push((i, hw.add(name, Kind::Load))) }
        }
        if let Some(p) = ask::<18>(g.api.topology, handle, 1) {
            for i in 0..p[1].min(4) as usize {
                g.powers.push(match p[2 + i * 4] { 0 => Some(hw.add("GPU Power", Kind::Load)), 1 => Some(hw.add("GPU Board Power", Kind::Load)), _ => None });
            }
        }
        g.package = hw.make("GPU Package", Kind::Power);
        g.memory = hw.make("GPU Memory", Kind::Load);
        if ml != 0 {
            let mut d = 0isize;
            let mut found = false;
            if let (Some(bus), Some(f)) = (bus, import!(ml, "nvmlDeviceGetHandleByPciBusId_v2", fn(*const u8, *mut isize) -> i32)) {
                found = unsafe { f(format!(" 0000:{bus:02X}:00.0\0").as_ptr(), &mut d) } == 0;
            }
            if !found {
                if let Some(f) = import!(ml, "nvmlDeviceGetHandleByIndex_v2", fn(u32, *mut isize) -> i32) { found = unsafe { f(index as u32, &mut d) } == 0 }
            }
            if found {
                g.nvml = d;
                let mut pci = [0u32; 17];
                if import!(ml, "nvmlDeviceGetPciInfo_v2", fn(isize, *mut u32) -> i32).map(|f| unsafe { f(d, pci.as_mut_ptr()) }) == Some(0) {
                    g.nodes = nodes(&mut hw, index, pci[5], pci[7], pci[8]);
                }
            }
        }
        g.hw = hw;
        g.update();
        g
    }

    fn thermal(&self) -> Option<[u32; 17]> {
        let mut b = [0u32; 17];
        b[0] = 68 | 2 << 16;
        b[1] = 3;
        if unsafe { self.api.thermal?(self.handle, 15, b.as_mut_ptr()) } == 0 { Some(b) } else { None }
    }

    fn more(&self) -> Option<[u32; 42]> {
        let mut b = [0u32; 42];
        b[0] = 168 | 2 << 16;
        b[1] = self.mask;
        if unsafe { self.api.sensors?(self.handle, b.as_mut_ptr()) } == 0 { Some(b) } else { None }
    }

    fn tach(&self) -> Option<u32> { let mut v = 0; if unsafe { self.api.tach?(self.handle, &mut v) } == 0 { Some(v) } else { None } }

    fn use_now(&self) -> [Option<u32>; 4] {
        if let Some(p) = ask::<18>(self.api.pstates, self.handle, 1) {
            return std::array::from_fn(|i| if p[2 + i * 2] & 1 != 0 { Some(p[3 + i * 2]) } else { None });
        }
        let Some(u) = ask::<34>(self.api.usages, self.handle, 1) else { return [None; 4] };
        std::array::from_fn(|i| if u[2 + i * 4] != 0 { Some(u[3 + i * 4]) } else { None })
    }
}

/// Finds the same card in Windows' own list, by its numbers and then by its slot.
fn nodes(hw: &mut Hw, index: usize, bus: u32, device: u32, subsystem: u32) -> Option<Nodes> {
    let mut found = None;
    for path in devices() {
        if !has(&path, &format!("VEN_{:X}", device & 0xFFFF)) || !has(&path, &format!("DEV_{:X}", device >> 16)) || !has(&path, &format!("SUBSYS_{subsystem:X}")) { continue }
        let name = actual(&path);
        let same = registry("SYSTEM\\CurrentControlSet\\Services\\nvlddmkm\\Enum", &index.to_string()).is_some_and(|x| !x.is_empty() && (has(&name, &x) || has(&x, &name)))
            || registry(&format!("SYSTEM\\CurrentControlSet\\Enum\\{name}"), "LocationInformation")
                .and_then(|x| Some(x[x.find('(')? + 1..].split_once(',')?.0 == bus.to_string())).unwrap_or(false);
        if same { if let Some(a) = Adapter::open(&path) { found = Some(a) } }
    }
    Some(Nodes::new(found?, hw))
}

impl Device for Nvidia {
    fn hw(&self) -> &Hw { &self.hw }

    fn update(&mut self) {
        if let Some(n) = &mut self.nodes { n.update(&mut self.hw) }
        if !self.temperatures.is_empty() {
            if let Some(t) = self.thermal() {
                for (i, s) in self.temperatures.iter().enumerate() { self.hw.put(*s, t[2 + i * 5 + 3] as i32 as f32) }
            }
        }
        if self.mask != 0 {
            if let Some(t) = self.more() {
                let at = |i: usize| t[10 + i] as i32 as f32 / 256.0;
                let series = |s: &str| self.hw.name.to_ascii_uppercase().starts_with(&format!("NVIDIA GEFORCE RTX {s}"));
                let (hot, junction) = if series("50") { (0.0, at(2)) } else if series("40") { (at(1), at(7)) } else { (at(1), at(9)) };
                if series("50") { if let Some(core) = self.temperatures.first() { self.hw.put(*core, at(1)) } }
                if hot != 0.0 { self.hw.put(self.hot, hot) }
                if junction != 0.0 { self.hw.put(self.junction, junction) }
            }
        }
        if !self.clocks.is_empty() {
            if let Some(c) = ask::<66>(self.api.clocks, self.handle, self.clock_version) {
                for (i, s) in &self.clocks { if c[2 + i * 2] & 1 != 0 { self.hw.put(*s, c[3 + i * 2] as f32 / 1000.0) } }
            }
        }
        if !self.fans.is_empty() {
            match ask::<426>(self.api.fans, self.handle, 1) {
                Some(f) if f[1] != 0 => for (i, s) in self.fans.iter().enumerate().take(f[1] as usize) { self.hw.put(*s, f[10 + i * 13 + 1] as f32) },
                _ => if let Some(v) = self.tach() { self.hw.put(self.fans[0], v as f32) },
            }
        }
        if !self.loads.is_empty() {
            let now = self.use_now();
            for (i, s) in &self.loads { if let Some(v) = now[*i] { self.hw.put(*s, v as f32) } }
        }
        if !self.powers.is_empty() {
            if let Some(p) = ask::<18>(self.api.topology, self.handle, 1) {
                for (i, s) in self.powers.iter().enumerate() { if let Some(s) = s { self.hw.put(*s, p[2 + i * 4 + 2] as f32 / 1000.0) } }
            }
        }
        if let Some(m) = ask::<6>(self.api.memory, self.display, 2) {
            if m[1] > 0 { self.hw.put(self.memory, m[1].saturating_sub(m[5]) as f32 / m[1] as f32 * 100.0) }
        }
        if let (true, Some(f)) = (self.nvml != 0, self.api.power) {
            let mut mw = 0;
            if unsafe { f(self.nvml, &mut mw) } == 0 { self.hw.put(self.package, mw as f32 / 1000.0) }
        }
    }
}

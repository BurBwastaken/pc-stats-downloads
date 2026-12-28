//! AMD Radeon cards, through the driver's own library. MPL 2.0, see mod.rs.
use super::*;
use super::d3d::{actual, devices, Adapter, Nodes};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

type C = isize;
type Get<T> = Option<unsafe extern "C" fn(C, i32, *mut T) -> i32>;

struct Api {
    context: C,
    od5_activity: Get<i32>,
    od5_temperature: Option<unsafe extern "C" fn(C, i32, i32, *mut i32) -> i32>,
    od5_fan: Option<unsafe extern "C" fn(C, i32, i32, *mut i32) -> i32>,
    odn_temperature: Option<unsafe extern "C" fn(C, i32, i32, *mut i32) -> i32>,
    od6_power: Option<unsafe extern "C" fn(C, i32, i32, *mut i32) -> i32>,
    log_query: Get<u32>,
    log_support: Get<u16>,
    log_start: Option<unsafe extern "C" fn(C, i32, *mut u8, *mut *const u32, u32) -> i32>,
    log_stop: Option<unsafe extern "C" fn(C, i32, u32) -> i32>,
    device_create: Get<u32>,
    device_destroy: Option<unsafe extern "C" fn(C, u32) -> i32>,
    caps: Option<unsafe extern "C" fn(C, i32, *mut i32, *mut i32, *mut i32) -> i32>,
    od6_caps: Get<i32>,
    od5_parameters: Get<i32>,
}

// Where each reading sits in the sensor list.
const CORE_T: usize = 0; const MEM_T: usize = 1; const VDDC_T: usize = 2; const MVDD_T: usize = 3; const SOC_T: usize = 4;
const LIQUID_T: usize = 5; const PLX_T: usize = 6; const HOT_T: usize = 7;
const CORE_C: usize = 8; const SOC_C: usize = 9; const MEM_C: usize = 10; const FAN: usize = 11; const CORE_L: usize = 12; const MEM_L: usize = 13;
const CORE_P: usize = 14; const PPT_P: usize = 15; const SOC_P: usize = 16; const TOTAL_P: usize = 17;

pub struct Amd {
    hw: Hw, api: Rc<Api>, index: i32, family: i32, bus: i32, slot: i32,
    supported: bool, level: i32, device: u32, log: *const u32, wanted: Vec<u16>, nodes: Option<Nodes>,
}

unsafe extern "C" fn alloc(size: i32) -> *mut u8 {
    windows_sys::Win32::System::Memory::LocalAlloc(windows_sys::Win32::System::Memory::LPTR, size.max(0) as usize) as _
}

pub fn find(out: &mut Vec<Box<dyn Device>>) {
    let dll = library("atiadlxx.dll");
    if dll == 0 { return }
    let (Some(create), Some(count), Some(info)) = (
        import!(dll, "ADL2_Main_Control_Create", fn(unsafe extern "C" fn(i32) -> *mut u8, i32, *mut C) -> i32),
        import!(dll, "ADL2_Adapter_NumberOfAdapters_Get", fn(C, *mut i32) -> i32),
        import!(dll, "ADL2_Adapter_AdapterInfo_Get", fn(C, *mut u8, i32) -> i32)) else { return };
    let mut context = 0;
    if unsafe { create(alloc, 1, &mut context) } != 0 { return }
    let mut n = 0;
    unsafe { count(context, &mut n) };
    if n <= 0 || n > 512 { return }
    const SIZE: usize = 1572;
    let mut list = vec![0u8; SIZE * n as usize];
    if unsafe { info(context, list.as_mut_ptr(), list.len() as i32) } != 0 { return }
    let api = Rc::new(Api {
        context,
        od5_activity: import!(dll, "ADL2_Overdrive5_CurrentActivity_Get", fn(C, i32, *mut i32) -> i32),
        od5_temperature: import!(dll, "ADL2_Overdrive5_Temperature_Get", fn(C, i32, i32, *mut i32) -> i32),
        od5_fan: import!(dll, "ADL2_Overdrive5_FanSpeed_Get", fn(C, i32, i32, *mut i32) -> i32),
        odn_temperature: import!(dll, "ADL2_OverdriveN_Temperature_Get", fn(C, i32, i32, *mut i32) -> i32),
        od6_power: import!(dll, "ADL2_Overdrive6_CurrentPower_Get", fn(C, i32, i32, *mut i32) -> i32),
        log_query: import!(dll, "ADL2_New_QueryPMLogData_Get", fn(C, i32, *mut u32) -> i32),
        log_support: import!(dll, "ADL2_Adapter_PMLog_Support_Get", fn(C, i32, *mut u16) -> i32),
        log_start: import!(dll, "ADL2_Adapter_PMLog_Start", fn(C, i32, *mut u8, *mut *const u32, u32) -> i32),
        log_stop: import!(dll, "ADL2_Adapter_PMLog_Stop", fn(C, i32, u32) -> i32),
        device_create: import!(dll, "ADL2_Device_PMLog_Device_Create", fn(C, i32, *mut u32) -> i32),
        device_destroy: import!(dll, "ADL2_Device_PMLog_Device_Destroy", fn(C, u32) -> i32),
        caps: import!(dll, "ADL2_Overdrive_Caps", fn(C, i32, *mut i32, *mut i32, *mut i32) -> i32),
        od6_caps: import!(dll, "ADL2_Overdrive6_Capabilities_Get", fn(C, i32, *mut i32) -> i32),
        od5_parameters: import!(dll, "ADL2_Overdrive5_ODParameters_Get", fn(C, i32, *mut i32) -> i32),
    });
    let asic = import!(dll, "ADL2_GcnAsicInfo_Get", fn(C, i32, *mut i32) -> i32);

    // Windows lists one card several times, so keep the entry with the most readings.
    let mut cards: Vec<Amd> = Vec::new();
    for a in list.chunks(SIZE) {
        let number = |at: usize| i32::from_le_bytes(a[at..at + 4].try_into().unwrap());
        let udid = from_ascii(&a[8..264]);
        let vendor = match udid.find("PCI_VEN_") {
            Some(i) => i32::from_str_radix(udid[i + 8..].split('&').next().unwrap_or(""), 16).unwrap_or(0),
            None => udid.split(':').nth(2).and_then(|x| x.parse().ok()).unwrap_or(number(276)),
        };
        if udid.is_empty() || vendor != 4098 { continue }
        let (index, bus, slot) = (number(4), number(264), number(268));
        let known = cards.iter().position(|c| c.bus == bus && c.slot == slot);
        if known.is_some_and(|k| !cards[k].wanted.is_empty()) { continue }
        let mut gcn = [0i32; 5];
        if let Some(f) = asic { unsafe { f(context, index, gcn.as_mut_ptr()); } }
        let card = Amd::new(api.clone(), from_ascii(&a[280..536]).trim(), index, bus, slot, gcn[3], &from_ascii(&a[1312..1568]));
        match known {
            None => cards.push(card),
            Some(k) => if !card.wanted.is_empty() || card.hw.shown.len() > cards[k].hw.shown.len() { cards[k] = card },
        }
    }
    for c in cards { out.push(Box::new(c)) }
}

impl Amd {
    fn new(api: Rc<Api>, name: &str, index: i32, bus: i32, slot: i32, family: i32, pnp: &str) -> Amd {
        let mut hw = Hw::new(name, HwType::GpuAmd);
        for n in ["GPU Core", "GPU Memory", "GPU VR VDDC", "GPU VR MVDD", "GPU VR SoC", "GPU Liquid", "GPU PLX", "GPU Hot Spot"] { hw.make(n, Kind::Temperature); }
        for n in ["GPU Core", "GPU SoC", "GPU Memory"] { hw.make(n, Kind::Clock); }
        hw.make("GPU Fan", Kind::Fan);
        for n in ["GPU Core", "GPU Memory"] { hw.make(n, Kind::Load); }
        for n in ["GPU Core", "GPU PPT", "GPU SoC", "GPU Package"] { hw.make(n, Kind::Power); }
        let nodes = if pnp.is_empty() { None } else {
            devices().iter().find_map(|d| { let a = actual(d); if has(&a, pnp) || has(pnp, &a) { Adapter::open(d) } else { None } })
        }.map(|a| Nodes::new(a, &mut hw));
        let mut g = Amd { hw, api, index, family, bus, slot, supported: false, level: -1, device: 0, log: std::ptr::null(), wanted: Vec::new(), nodes };
        g.start();
        g.update();
        g
    }

    fn start(&mut self) {
        let (a, c) = (self.api.clone(), self.api.context);
        unsafe {
            if self.family >= 141 {
                if let (Some(create), Some(support), Some(start)) = (a.device_create, a.log_support, a.log_start) {
                    let mut list = [0u16; 288];
                    if create(c, self.index, &mut self.device) == 0 && support(c, self.index, list.as_mut_ptr()) == 0 {
                        self.wanted = list[..256].iter().copied().take_while(|x| *x != 0).collect();
                        let mut input = [0u8; 576];
                        for (i, s) in self.wanted.iter().enumerate() { input[i * 2..i * 2 + 2].copy_from_slice(&s.to_le_bytes()) }
                        input[512..516].copy_from_slice(&1000u32.to_le_bytes());
                        let mut log: *const u32 = std::ptr::null();
                        if start(c, self.index, input.as_mut_ptr(), &mut log, self.device) == 0 { self.log = log }
                    }
                }
            }
            let (mut supported, mut enabled, mut version) = (0, 0, 0);
            if a.caps.is_some_and(|f| f(c, self.index, &mut supported, &mut enabled, &mut version) == 0) {
                self.supported = supported == 1;
                self.level = version;
                return;
            }
            let mut caps = [0i32; 11];
            if a.od6_caps.is_some_and(|f| f(c, self.index, caps.as_mut_ptr()) == 0) && caps[0] > 0 { self.supported = true; self.level = 6; return }
            let mut p = [0i32; 14];
            p[0] = 56;
            if a.od5_parameters.is_some_and(|f| f(c, self.index, p.as_mut_ptr()) == 0) && p[2] > 0 { self.supported = true; self.level = 5 }
        }
    }

    /// Takes a reading from the driver's log, or from its one-off answer when the log can't be used.
    fn from_log(&mut self, log: Option<&[u32; 512]>, once: Option<&[u32; 513]>, id: usize, sensor: usize, reset: bool) -> bool {
        let logged = !self.log.is_null() && self.wanted.contains(&(id as u16));
        let answered = once.is_some_and(|o| o[1 + id * 2] != 0);
        if !logged && !answered { if reset { self.hw.set(sensor, None) } return false }
        if let (true, Some(l)) = (logged, log) {
            let value = l.chunks(2).take_while(|x| x[0] != 0).find(|x| x[0] as usize == id).map(|x| x[1] as f32);
            match value { Some(v) => self.hw.put(sensor, v), None => if reset { self.hw.set(sensor, None) } }
        } else if let Some(o) = once {
            if answered { self.hw.put(sensor, o[2 + id * 2] as i32 as f32) } else if reset { self.hw.set(sensor, None) }
        }
        true
    }
}

impl Drop for Amd {
    fn drop(&mut self) {
        let c = self.api.context;
        unsafe {
            if !self.log.is_null() { if let Some(f) = self.api.log_stop { f(c, self.index, self.device); } }
            if self.device != 0 { if let Some(f) = self.api.device_destroy { f(c, self.device); } }
        }
    }
}

impl Device for Amd {
    fn hw(&self) -> &Hw { &self.hw }

    fn update(&mut self) {
        if let Some(n) = &mut self.nodes { n.update(&mut self.hw) }
        let (a, c, i) = (self.api.clone(), self.api.context, self.index);
        let hw = &mut self.hw;
        if self.supported {
            unsafe {
                let mut t = [8, 0];
                match a.od5_temperature { Some(f) if f(c, i, 0, t.as_mut_ptr()) == 0 => hw.put(CORE_T, t[1] as f32 * 0.001), _ => hw.set(CORE_T, None) }
                let mut s = [16, 2, 0, 0];
                match a.od5_fan { Some(f) if f(c, i, 0, s.as_mut_ptr()) == 0 => hw.put(FAN, s[2] as f32), _ => hw.set(FAN, None) }
                let mut p = [0i32; 10];
                p[0] = 40;
                if a.od5_activity.is_some_and(|f| f(c, i, p.as_mut_ptr()) == 0) {
                    if p[1] > 0 { hw.put(CORE_C, p[1] as f32 * 0.01) } else { hw.set(CORE_C, None) }
                    if p[2] > 0 { hw.put(MEM_C, p[2] as f32 * 0.01) } else { hw.set(MEM_C, None) }
                    hw.put(CORE_L, p[4].min(100) as f32);
                } else { for s in [CORE_C, MEM_C, CORE_L] { hw.set(s, None) } }
                if self.level >= 6 {
                    for (kind, s) in [(0, TOTAL_P), (1, PPT_P), (2, SOC_P), (3, CORE_P)] {
                        let mut v = 0;
                        match a.od6_power { Some(f) if f(c, i, kind, &mut v) == 0 => hw.put(s, (v >> 8) as f32), _ => hw.set(s, None) }
                    }
                }
                if self.level >= 7 {
                    for (kind, s) in [(1, CORE_T), (2, MEM_T), (3, VDDC_T), (4, MVDD_T), (5, LIQUID_T), (6, PLX_T), (7, HOT_T)] {
                        let (mut v, scale) = (0, if kind == 1 { 0.001f32 } else { 1.0 });
                        let limit = if kind == 1 { 256000 } else { 256 };
                        if a.odn_temperature.is_some_and(|f| f(c, i, kind, &mut v) == 0) && (-limit..=limit).contains(&v) { hw.put(s, v as f32 * scale) }
                        else if kind != 1 { hw.set(s, None) }
                    }
                }
            }
        }
        if self.level >= 8 || !self.supported {
            let mut once = [0u32; 513];
            once[0] = 2052;
            let once = if a.log_query.is_some_and(|f| unsafe { f(c, i, once.as_mut_ptr()) } == 0) { Some(once) } else { None };
            let log = if self.log.is_null() { None } else {
                let mut b = [0u32; 516];
                for (k, x) in b.iter_mut().enumerate() { *x = unsafe { self.log.add(k).read_volatile() } }
                // The time of the last entry, in the way Windows counts it. An old log is not used.
                let at = (b[2] as u64 | (b[3] as u64) << 32) as i128;
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as i128 / 100).unwrap_or(0) + 116_444_736_000_000_000;
                if at == 0 || b[1] > 86_400_000 || (now - at).abs() > 48 * 36_000_000_000 { None } else { Some(<[u32; 512]>::try_from(&b[4..]).unwrap()) }
            };
            let (l, o) = (log.as_ref(), once.as_ref());
            for (id, s, reset) in [(1, CORE_C, false), (3, SOC_C, true), (2, MEM_C, false), (8, CORE_T, false), (9, MEM_T, false), (10, VDDC_T, false),
                (11, MVDD_T, false), (12, LIQUID_T, false), (13, PLX_T, false), (27, HOT_T, false), (29, SOC_T, true), (14, FAN, false),
                (19, CORE_L, false), (20, MEM_L, true), (30, CORE_P, false), (17, SOC_P, false)] { self.from_log(l, o, id, s, reset); }
            if self.family >= 145 || !self.from_log(l, o, 23, TOTAL_P, false) { self.from_log(l, o, 73, TOTAL_P, false); }
        }
    }
}

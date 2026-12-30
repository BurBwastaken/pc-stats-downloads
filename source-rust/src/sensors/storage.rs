//! Drives: temperature, space, activity and how much was written. MPL 2.0, see mod.rs.
use super::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::DeviceIoControl;

struct File(HANDLE);
impl File {
    fn open(path: &str, access: u32) -> Option<File> {
        let h = unsafe { CreateFileW(wide(path).as_ptr(), access, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut()) };
        if h == INVALID_HANDLE_VALUE { None } else { Some(File(h)) }
    }
    fn ask(&self, code: u32, input: &[u8], out: &mut [u8]) -> bool {
        let mut got = 0;
        unsafe { DeviceIoControl(self.0, code, if input.is_empty() { null() } else { input.as_ptr() as _ }, input.len() as u32, out.as_mut_ptr() as _, out.len() as u32, &mut got, null_mut()) != 0 }
    }
    /// Sends a block and gets the answer in the same block.
    fn swap(&self, code: u32, block: &mut [u8]) -> bool {
        let mut got = 0;
        unsafe { DeviceIoControl(self.0, code, block.as_ptr() as _, block.len() as u32, block.as_mut_ptr() as _, block.len() as u32, &mut got, null_mut()) != 0 }
    }
}
impl Drop for File { fn drop(&mut self) { unsafe { CloseHandle(self.0); } } }

fn n4(b: &[u8], at: usize) -> u32 { u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) }
fn n8(b: &[u8], at: usize) -> u64 { u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) }
fn drive(number: u32) -> String { format!("\\\\.\\PhysicalDrive{number}") }

/// The drives plugged in now.
pub fn present() -> Vec<u32> { (0..64).filter(|n| File::open(&drive(*n), 0).is_some()).collect() }

pub fn open(number: u32) -> Option<Box<dyn Device>> { Drive::new(number).map(|d| Box::new(d) as Box<dyn Device>) }

/// What a drive is: its name, its size in bytes and its type.
pub fn describe(number: u32) -> Option<(String, u64, &'static str)> {
    let f = File::open(&drive(number), 0)?;
    let mut geometry = [0u8; 256];
    if !f.ask(458912, &[], &mut geometry) { return None }
    let mut d = vec![0u8; 1024];
    if !f.ask(2954240, &[0; 12], &mut d) { return None }
    let text = |at: usize| { let i = n4(&d, at) as usize; if i == 0 || i >= 1023 { String::new() } else { from_ascii(&d[i..]).trim().to_string() } };
    let (maker, model, bus) = (text(12), text(16), n4(&d, 28));
    let mut penalty = [0u8; 12];
    let spins = if f.ask(2954240, &[7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut penalty) { Some(penalty[8] != 0) } else { None };
    let kind = match (bus, spins) {
        (17, _) => "NVMe SSD",
        (7, _) => "USB drive",
        (12 | 13, _) => "memory card",
        (3 | 11, Some(false)) => "SATA SSD",
        (_, Some(false)) => "SSD",
        (_, Some(true)) => "hard drive",
        _ => "drive",
    };
    let name = if bus == 7 && !maker.is_empty() && !has(&model, &maker) { format!("{maker} {model}") } else { model };
    Some((if name.is_empty() { format!("Drive {number}") } else { name }, n8(&geometry, 24), kind))
}

/// Every formatted volume: its disk, where it starts there, and its path.
fn volumes() -> Vec<(u32, u64, String)> {
    let mut found = Vec::new();
    let mut name = [0u16; 128];
    unsafe {
        let h = FindFirstVolumeW(name.as_mut_ptr(), 128);
        if h == INVALID_HANDLE_VALUE { return found }
        loop {
            let path = from_wide(&name);
            if let Some(f) = File::open(path.trim_end_matches('\\'), 0) {
                let mut b = [0u8; 8 + 24 * 64];
                if f.ask(5636096, &[], &mut b) {
                    for i in 0..n4(&b, 0).min(64) as usize { found.push((n4(&b, 8 + i * 24), n8(&b, 16 + i * 24), path.clone())) }
                }
            }
            if FindNextVolumeW(h, name.as_mut_ptr(), 128) == 0 { break }
        }
        FindVolumeClose(h);
    }
    found
}

#[derive(Clone, Copy, PartialEq)]
enum Way { Nvme, Ata, Pass, Sat, None }

#[derive(Clone, Copy, PartialEq, Default)]
struct Busy { read: i64, write: i64, idle: i64, at: i64 }

pub struct Drive {
    hw: Hw, number: u32, way: Way, model: String, firmware: String, ssd: bool, size: u64, volumes: Vec<(u64, String)>, busy: Busy,
    temperature: usize, more: [usize; 8], read: usize, written: usize, used: usize, free: usize, activity: [usize; 3], limits: Option<(usize, usize, f32, f32)>,
}

impl Drive {
    fn new(number: u32) -> Option<Drive> {
        let f = File::open(&drive(number), GENERIC_READ | GENERIC_WRITE).or_else(|| File::open(&drive(number), 0))?;
        let mut geometry = [0u8; 256];
        if !f.ask(458912, &[], &mut geometry) { return None }
        let size = n8(&geometry, 24);
        let mut d = vec![0u8; 1024];
        if !f.ask(2954240, &[0; 12], &mut d) { return None }
        let text = |at: usize| { let i = n4(&d, at) as usize; if i == 0 || i >= 1023 { String::new() } else { from_ascii(&d[i..]).trim().to_string() } };
        let (mut model, mut firmware, bus) = (text(16), text(20), n4(&d, 28));
        let mut penalty = [0u8; 12];
        let ssd = f.ask(2954240, &[7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut penalty) && penalty[8] == 0;

        let identity = nvme(&f, 49, 1, 1, 4096);
        let way = if identity.is_some() && nvme(&f, 50, 2, 2, 512).or_else(|| nvme(&f, 49, 2, 2, 512)).is_some() { Way::Nvme }
            else { [Way::Ata, Way::Pass, Way::Sat].into_iter().find(|w| (*w != Way::Sat || bus != 17) && smart(&f, *w, number).is_some()).unwrap_or(Way::None) };
        if let (Way::Nvme, Some(i)) = (way, &identity) {
            let name = from_ascii(&i[24..64]).trim().to_string();
            if !name.is_empty() { model = name }
            firmware = from_ascii(&i[64..72]).trim().to_string();
        }
        if model.is_empty() { model = format!("Drive {number}") }

        let mut hw = Hw::new(&model, HwType::Storage);
        let temperature = hw.make(if way == Way::Nvme { "Composite Temperature" } else { "Temperature" }, Kind::Temperature);
        let more = std::array::from_fn(|i| hw.make(format!("Temperature #{}", i + 1), Kind::Temperature));
        let limits = if let (Way::Nvme, Some(i)) = (way, &identity) {
            let at = |k: usize, usual: i32| { let v = u16::from_le_bytes([i[k], i[k + 1]]) as i32; (if v == 0 { usual } else { v } - 273) as f32 };
            Some((hw.make("Warning Temperature", Kind::Temperature), hw.make("Critical Temperature", Kind::Temperature), at(266, 343), at(268, 348)))
        } else { None };
        let read = hw.make("Data Read", Kind::Data);
        let written = hw.make("Data Written", Kind::Data);
        let used = hw.make("Used Space", Kind::Load);
        let free = hw.make("Free Space", Kind::Data);
        let total = hw.make("Total Space", Kind::Data);
        let activity = ["Read Activity", "Write Activity", "Total Activity"].map(|n| hw.make(n, Kind::Load));
        let mut x = Drive { hw, number, way, model, firmware, ssd, size, volumes: volumes().into_iter().filter(|v| v.0 == number).map(|v| (v.1, v.2)).collect(),
            busy: Busy::default(), temperature, more, read, written, used, free, activity, limits };
        x.health(&f);
        if let Some((w, c, warm, hot)) = x.limits { x.hw.put(w, warm); x.hw.put(c, hot) }
        x.space(&f);
        x.hw.put(total, (size as f64 / 1e9) as f32);
        for a in x.activity { x.hw.show(a) }
        x.work(&f);
        Some(x)
    }

    fn work(&mut self, f: &File) {
        let mut b = [0u8; 88];
        if !f.ask(458784, &[], &mut b) { return }
        let at = |i: usize| n8(&b, i) as i64;
        let now = Busy { read: at(16), write: at(24), idle: at(32), at: at(56) };
        let gone = now.at - self.busy.at;
        if gone <= 0 { return }
        let part = |a: i64, b: i64| (100.0 * (a - b) as f64 / gone as f64).clamp(0.0, 100.0) as f32;
        self.hw.put(self.activity[0], part(now.read, self.busy.read));
        self.hw.put(self.activity[1], part(now.write, self.busy.write));
        self.hw.put(self.activity[2], 100.0 - part(now.idle, self.busy.idle));
        self.busy = now;
    }

    fn space(&mut self, f: &File) {
        let mut b = vec![0u8; 48 + 144 * 128];
        if self.size == 0 || !f.ask(458832, &[], &mut b) { return }
        let (style, count) = (n4(&b, 0), n4(&b, 4).min(128) as usize);
        let mut free = self.size;
        for p in b[48..].chunks(144).take(count) {
            // Space on Linux partitions and on disks joined into one can't be known.
            let hidden = match style {
                0 => [66, 130, 131, 142, 165, 166, 168, 171, 175].contains(&p[32]),
                1 => [0x0FC63DAF, 0x0657FD6D, 0xE6D6D379, 0x5808C8AA, 0xAF9B60A0].contains(&n4(p, 32)),
                _ => false,
            };
            if hidden { self.hw.set(self.used, None); self.hw.set(self.free, None); return }
            free = free.saturating_sub(n8(p, 16));
            if let Some((_, path)) = self.volumes.iter().find(|v| v.0 == n8(p, 8)) {
                let mut available = 0;
                if unsafe { GetDiskFreeSpaceExW(wide(path).as_ptr(), &mut available, null_mut(), null_mut()) } != 0 { free += available }
            }
        }
        self.hw.put(self.used, 100.0 - 100.0 * free as f32 / self.size as f32);
        self.hw.put(self.free, (free as f64 / 1e9) as f32);
    }

    fn health(&mut self, f: &File) {
        if self.way == Way::Nvme {
            let Some(b) = nvme(f, 50, 2, 2, 512).or_else(|| nvme(f, 49, 2, 2, 512)) else { return };
            let celsius = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as i32 - 273;
            if celsius(1) > -273 { self.hw.put(self.temperature, celsius(1) as f32) }
            for (i, s) in self.more.iter().enumerate() { if celsius(200 + i * 2) > -273 { self.hw.put(*s, celsius(200 + i * 2) as f32) } }
            // One unit is a thousand blocks of 512 bytes.
            for (at, s) in [(32, self.read), (48, self.written)] { self.hw.put(s, (n8(&b, at) as f64 * 512_000.0 / (1u64 << 30) as f64) as f32) }
        } else if self.way != Way::None {
            let Some(b) = smart(f, self.way, self.number) else { return };
            let mut temperature = None;
            let (unit, vendor) = unit(&self.model, &self.firmware);
            for a in b[2..362].chunks(12).filter(|a| a[0] != 0) {
                let raw = u64::from_le_bytes([a[5], a[6], a[7], a[8], a[9], a[10], 0, 0]);
                match a[0] {
                    190 if temperature.is_none() && (1..100).contains(&a[5]) => temperature = Some(a[5] as f32),
                    194 if a[5] > 0 => {
                        let t = if has(&self.model, "SAMSUNG SV") && (a[6] != 0 || a[5] > 70) { (raw as u32 / 10) as f32 } else { a[5] as f32 };
                        temperature = if t < 100.0 { Some(t) } else { None };
                    }
                    243 if vendor == Vendor::Ymtc && (1..100).contains(&a[5]) => temperature = Some(a[5] as f32),
                    225 if vendor == Vendor::Intel => self.hw.put(self.written, (raw / 32) as f32),
                    246 if vendor == Vendor::Micron => self.hw.put(self.written, (raw / 2097152) as f32),
                    241 | 242 if self.ssd => if let Some(u) = unit { self.hw.put(if a[0] == 241 { self.written } else { self.read }, (raw / u) as f32) },
                    _ => {}
                }
            }
            match temperature { Some(t) => self.hw.put(self.temperature, t), None => self.hw.set(self.temperature, None) }
        }
    }
}

impl Device for Drive {
    fn hw(&self) -> &Hw { &self.hw }
    fn update(&mut self) {
        let Some(f) = File::open(&drive(self.number), GENERIC_READ | GENERIC_WRITE).or_else(|| File::open(&drive(self.number), 0)) else { return };
        self.work(&f);
        self.health(&f);
        self.space(&f);
    }
}

/// Asks an NVMe drive for a page about itself.
fn nvme(f: &File, property: u32, kind: u32, value: u32, size: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; 48 + size];
    for (i, v) in [property, 0, 3, kind, value, 0, 40, size as u32].into_iter().enumerate() { b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes()) }
    if !f.swap(2954240, &mut b) { return None }
    let from = 8 + n4(&b, 24) as usize;
    if from < 48 || n4(&b, 28) as usize > size { return None }
    let mut data = b.get(from..)?.to_vec();
    data.resize(size, 0);
    if data.iter().all(|x| *x == 0) { None } else { Some(data) }
}

/// Asks a SATA drive for its health list, in one of three ways.
fn smart(f: &File, way: Way, number: u32) -> Option<Vec<u8>> {
    const READ: [u8; 8] = [0xD0, 1, 1, 0x4F, 0xC2, 0xA0, 0xB0, 0];
    let data = match way {
        Way::Ata => {
            let mut b = [0u8; 33];
            b[0..4].copy_from_slice(&512u32.to_le_bytes());
            b[4..12].copy_from_slice(&READ);
            b[12] = number as u8;
            let mut out = vec![0u8; 16 + 512];
            if !f.ask(508040, &b, &mut out) { return None }
            out[16..].to_vec()
        }
        Way::Pass => {
            let mut b = vec![0u8; 56 + 512];
            b[0] = 48;
            b[2] = 2;
            b[8..12].copy_from_slice(&512u32.to_le_bytes());
            b[12] = 2;
            b[24] = 56;
            b[40..48].copy_from_slice(&READ);
            if !f.swap(315436, &mut b) { return None }
            b[56..].to_vec()
        }
        Way::Sat => {
            let mut b = vec![0u8; 88 + 512];
            b[0] = 56;
            b[6] = 12;
            b[7] = 24;
            b[8] = 1;
            b[12..16].copy_from_slice(&512u32.to_le_bytes());
            b[16] = 2;
            b[24] = 88;
            b[32] = 56;
            b[36..48].copy_from_slice(&[0xA1, 8, 0x0E, 0xD0, 1, 0, 0x4F, 0xC2, 0xA0, 0xB0, 0, 0]);
            if !f.swap(315396, &mut b) || b[2] != 0 { return None }
            b[88..].to_vec()
        }
        _ => return None,
    };
    if data[2..362].iter().all(|x| *x == 0) { None } else { Some(data) }
}

#[derive(PartialEq, Clone, Copy)]
enum Vendor { Intel, Micron, Ymtc, Other }

/// What one step of the "written" counter means differs per maker: how many steps make a gigabyte.
fn unit(model: &str, firmware: &str) -> (Option<u64>, Vendor) {
    let m = model.to_ascii_uppercase();
    let any = |list: &[&str]| list.iter().any(|x| m.contains(&x.to_ascii_uppercase()));
    let starts = |list: &[&str]| list.iter().any(|x| m.starts_with(&x.to_ascii_uppercase()));
    const BLOCK: Option<u64> = Some(2097152);
    const MB32: Option<u64> = Some(32);
    const GB: Option<u64> = Some(1);
    if any(&["INTEL"]) { return (MB32, Vendor::Intel) }
    if any(&["ZHITAI"]) { return (BLOCK, Vendor::Ymtc) }
    if any(&["M500SSD", "MX500SSD", "MX300SSD", "MX200SSD", "MX100SSD", "BX500SSD", "BX300SSD", "BX200SSD", "BX100SSD"]) || starts(&["MICRON", "MTFD", "CRUCIAL", "CT"]) { return (None, Vendor::Micron) }
    let u = if any(&["SAMSUNG", "MZ-"]) || starts(&["ADATA_IM", "ADATA_IS", "IM2S", "IMSS", "ISSS", "APACER", "ZADAK", "ADATA SP580"]) { BLOCK }
        else if any(&["SANDISK", "SD ULTRA", "SDLF1"]) {
            if any(&["X600", "X400", "X300", "X110", "SD5", "SSD P4", "SDSSDP", "SDSSDRC", "SSD U100", "SSD U110", "SSD I100", "SSD I110", "PSSD"]) { BLOCK }
            else if any(&["1006"]) { Some(64) } else { GB }
        }
        else if starts(&["WDC ", "WD "]) { if any(&["SA530"]) { Some(64) } else { GB } }
        else if any(&["TOSHIBA"]) { if any(&["THNSNC", "THNSNJ", "THNSNK", "KSG60", "TL100", "TR150", "TR200"]) { MB32 } else { GB } }
        else if any(&["KIOXIA", "PLEXTOR", "KC600"]) || starts(&["SCY", "LITEON IT LMT"]) { MB32 }
        else if any(&["SC311", "SC401"]) { BLOCK }
        else if starts(&["LEXAR"]) && (firmware.starts_with("SN0") || firmware.starts_with("V6")) { MB32 }
        else if any(&["KINGSTON", "SK HYNIX", "SEAGATE", "CVC-"]) || starts(&["HFS", "SHG", "ST", "CORSAIR", "MAXIO", "RECADATA", "LITEON S960", "LEXAR"]) { GB }
        else { None };
    (u, Vendor::Other)
}

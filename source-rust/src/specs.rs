//! Finds out what is in this PC: the parts and what they can do, not what they are doing right now.
//! Nothing here needs the sensor driver. Serial numbers are left out on purpose, so a picture of the page is safe to share.
use crate::sensors::{d3d, from_ascii, from_wide, registry, storage, wide};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part { Cpu, Gpu, Memory, Board, Drives, Screens, Windows, Network, Sound }

/// One card on the specs page.
#[derive(Debug, PartialEq)]
pub struct Spec { pub part: Part, pub title: String, pub rows: Vec<(String, String)> }

/// Reads everything. A part that can't be read is left out without losing the others.
pub fn read() -> Vec<Spec> {
    #[cfg(feature = "demo")]
    if std::env::var("REAL").is_err() { return crate::demo::specs() }
    let bios = catch_unwind(tables).unwrap_or_default();
    let mut all = Vec::new();
    let mut add = |f: &dyn Fn() -> Vec<Spec>| if let Ok(l) = catch_unwind(AssertUnwindSafe(f)) { all.extend(l) };
    add(&|| processor(&bios));
    add(&graphics);
    add(&|| memory(&bios));
    add(&|| board(&bios));
    add(&drives);
    add(&screens);
    add(&windows);
    add(&|| gadgets(Part::Network));
    add(&|| gadgets(Part::Sound));
    all
}

/// Everything on the page as plain text, for pasting somewhere else.
pub fn as_text(list: &[Spec]) -> String {
    let mut t = String::from("PC specs\r\n");
    for s in list {
        let part = match s.part { Part::Cpu => "Processor", Part::Gpu => "Graphics", Part::Memory => "Memory", Part::Board => "Motherboard", Part::Drives => "Storage", Part::Screens => "Displays", Part::Windows => "System", Part::Network => "Network", Part::Sound => "Sound" };
        t += &if s.title == part { format!("\r\n{part}\r\n") } else { format!("\r\n{part}: {}\r\n", s.title) };
        for (name, value) in &s.rows { t += &if value.is_empty() { format!("  {name}\r\n") } else { format!("  {name}: {value}\r\n") } }
    }
    t
}

// ---- Small helpers ----

fn row(rows: &mut Vec<(String, String)>, name: &str, value: impl Into<String>) { let v = value.into(); if !v.is_empty() { rows.push((name.into(), v)) } }
fn many(n: usize, one: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") } }
fn tidy(s: &str) -> String { s.split_whitespace().collect::<Vec<_>>().join(" ") }

/// The name without trademark signs.
fn plain(s: &str) -> String { tidy(&["(R)", "(r)", "(TM)", "(tm)", "\u{ae}", "\u{2122}"].iter().fold(s.to_string(), |s, sign| s.replace(sign, ""))) }

/// A registry value of any type, as it is stored.
fn raw(path: &str, value: &str) -> Option<Vec<u8>> {
    let mut b = vec![0u8; 4096];
    let mut size = 4096u32;
    let ok = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(path).as_ptr(), wide(value).as_ptr(), RRF_RT_ANY | RRF_NOEXPAND | RRF_SUBKEY_WOW6464KEY, null_mut(), b.as_mut_ptr() as _, &mut size) };
    if ok != 0 { return None }
    b.truncate(size as usize);
    Some(b)
}
fn number(path: &str, value: &str) -> Option<u32> { Some(u32::from_le_bytes(raw(path, value)?.get(..4)?.try_into().ok()?)) }

/// "05/14/2024" and "5-14-2024" (month first) become "14 May 2024", which reads the same everywhere.
fn date(s: &str) -> String {
    let p: Vec<usize> = s.trim().split(['/', '-']).filter_map(|x| x.parse().ok()).collect();
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    match p[..] { [m @ 1..=12, d @ 1..=31, y] => format!("{d} {} {}", MONTHS[m - 1], if y < 100 { y + 2000 } else { y }), _ => s.trim().into() }
}
/// Drive sizes the way the box has them, where 1 TB is a thousand GB.
fn drive_size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb < 999.5 { return format!("{gb:.0} GB") }
    let tb = format!("{:.1}", gb / 1000.0);
    format!("{} TB", tb.strip_suffix(".0").unwrap_or(&tb))
}
/// Memory sizes, where 1 GB is 1024 MB.
fn memory_size(mb: u64) -> String { if mb < 1000 { format!("{mb} MB") } else { let gb = format!("{:.1}", (mb as f64 / 1024.0 * 2.0).round() / 2.0); format!("{} GB", gb.strip_suffix(".0").unwrap_or(&gb)) } }
fn cache_size(bytes: u64) -> String { if bytes < 1 << 20 { format!("{} KB", bytes >> 10) } else { let m = format!("{:.1}", bytes as f64 / 1048576.0); format!("{} MB", m.strip_suffix(".0").unwrap_or(&m)) } }

/// Many PCs have a filler text where the maker forgot to put a name.
fn real(s: String) -> String {
    let low = s.to_lowercase();
    let filler = ["to be filled", "o.e.m", "default string", "system product name", "system manufacturer", "system version", "not specified", "not available", "undefined", "unknown", "empty", "none", "n/a", "x.x"];
    if filler.iter().any(|f| low == *f || f.len() > 5 && low.contains(f)) || s.chars().all(|c| c == '0' || c == ' ' || c == '.') { String::new() } else { s }
}
/// Company names without the legal ending.
fn maker(s: &str) -> String {
    let low = s.to_lowercase();
    for (start, name) in [("asustek", "ASUS"), ("micro-star", "MSI"), ("gigabyte", "Gigabyte"), ("asrock", "ASRock"), ("hewlett", "HP"), ("dell", "Dell"), ("lenovo", "Lenovo"), ("acer", "Acer"), ("microsoft", "Microsoft")] {
        if low.starts_with(start) { return name.into() }
    }
    let mut s = s;
    for end in [" co., ltd.", " co.,ltd.", " corporation", " corp.", " inc.", ", inc", ","] {
        if s.len() > end.len() && s.is_char_boundary(s.len() - end.len()) && s[s.len() - end.len()..].eq_ignore_ascii_case(end) { s = &s[..s.len() - end.len()] }
    }
    s.trim_end_matches(',').into()
}
fn full_name(maker: &str, model: &str) -> String { if maker.is_empty() || model.to_lowercase().starts_with(&maker.to_lowercase()) { model.into() } else { tidy(&format!("{maker} {model}")) } }

// ---- What the BIOS says ----

/// One record from the BIOS: its bytes and its texts.
struct Record { kind: u8, data: Vec<u8>, texts: Vec<String> }
impl Record {
    fn text(&self, at: usize) -> String { match self.data.get(at) { Some(i) if *i > 0 => real(self.texts.get(*i as usize - 1).cloned().unwrap_or_default()), _ => String::new() } }
    fn two(&self, at: usize) -> u32 { self.data.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as u32) }
    fn four(&self, at: usize) -> u32 { self.data.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap())) }
}

fn tables() -> Vec<Record> {
    let rsmb = 0x5253_4D42;
    let mut data = vec![0u8; unsafe { GetSystemFirmwareTable(rsmb, 0, null_mut(), 0) } as usize];
    if data.len() > 8 { unsafe { GetSystemFirmwareTable(rsmb, 0, data.as_mut_ptr() as _, data.len() as u32); } }
    records(data.get(8..).unwrap_or(&[]))
}

fn records(mut d: &[u8]) -> Vec<Record> {
    let mut all = Vec::new();
    while d.len() >= 4 {
        let (kind, length) = (d[0], d[1] as usize);
        if length < 4 || length > d.len() || kind == 127 { break }
        let mut end = length;
        while end + 1 < d.len() && (d[end] != 0 || d[end + 1] != 0) { end += 1 }
        all.push(Record { kind, data: d[..length].to_vec(), texts: d[length..end].split(|c| *c == 0).map(|t| tidy(&from_ascii(t))).collect() });
        d = d.get(end + 2..).unwrap_or(&[]);
    }
    all
}

// ---- The parts ----

#[derive(Default, Debug, PartialEq)]
struct Cores { strong: usize, small: usize, threads: usize, l2: u64, l3: u64 }

fn cores() -> Cores {
    unsafe {
        let mut size = 0;
        GetLogicalProcessorInformationEx(0xFFFF, null_mut(), &mut size);
        let mut b = vec![0u64; size as usize / 8 + 1];
        if size == 0 || GetLogicalProcessorInformationEx(0xFFFF, b.as_mut_ptr() as _, &mut size) == 0 { return Cores::default() }
        count(std::slice::from_raw_parts(b.as_ptr() as *const u8, size as usize))
    }
}
fn count(mut b: &[u8]) -> Cores {
    let four = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let (mut c, mut classes) = (Cores::default(), Vec::new());
    while b.len() >= 8 {
        let size = four(b, 4) as usize;
        if size < 8 || size > b.len() { break }
        match four(b, 0) {
            0 if size >= 48 => {
                classes.push(b[9]);
                for g in 0..u16::from_le_bytes([b[30], b[31]]) as usize { if let Some(m) = b[..size].get(32 + g * 16..40 + g * 16) { c.threads += u64::from_le_bytes(m.try_into().unwrap()).count_ones() as usize } }
            }
            2 if size >= 20 => match b[8] { 2 => c.l2 += four(b, 12) as u64, 3 => c.l3 += four(b, 12) as u64, _ => {} },
            _ => {}
        }
        b = &b[size..];
    }
    // Processors with two kinds of cores put the faster ones in the highest class.
    let top = classes.iter().copied().max().unwrap_or(0);
    c.strong = classes.iter().filter(|x| **x == top).count();
    c.small = classes.len() - c.strong;
    c
}

/// Leaves out what the page already says: "8-Core Processor", "CPU" and the speed.
fn processor_name(name: &str) -> String {
    let name = name.split(" @ ").next().unwrap().trim_end_matches(" CPU");
    match name.strip_suffix("-Core Processor").and_then(|n| n.rsplit_once(' ')) { Some((n, count)) if !count.is_empty() => n.into(), _ => name.into() }
}

fn processor(bios: &[Record]) -> Vec<Spec> {
    let path = "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0";
    let name = plain(&registry(path, "ProcessorNameString").unwrap_or_default());
    let name = processor_name(&name);
    let c = cores();
    let mut rows = vec![];
    if c.strong > 0 { row(&mut rows, "Cores", if c.small > 0 { format!("{} ({} fast + {} efficient)", c.strong + c.small, c.strong, c.small) } else { c.strong.to_string() }) }
    if c.threads > 0 { row(&mut rows, "Threads", c.threads.to_string()) }
    if let Some(mhz) = number(path, "~MHz").filter(|m| *m > 0) { row(&mut rows, "Base speed", format!("{:.1} GHz", mhz as f32 / 1000.0)) }
    if c.l2 > 0 { row(&mut rows, "L2 cache", cache_size(c.l2)) }
    if c.l3 > 0 { row(&mut rows, "L3 cache", cache_size(c.l3)) }
    if let Some(r) = bios.iter().find(|r| r.kind == 4) { row(&mut rows, "Socket", r.text(4)) }
    vec![Spec { part: Part::Cpu, title: if name.is_empty() { "Processor".into() } else { name }, rows }]
}

/// NVIDIA's own version number is hidden in the end of the one Windows uses.
fn driver_version(maker: &str, version: &str) -> String {
    let digits: String = version.chars().filter(char::is_ascii_digit).collect();
    if maker.to_lowercase().contains("nvidia") && digits.len() >= 5 { let d = &digits[digits.len() - 5..]; format!("{}.{}", &d[..3], &d[3..]) } else { version.into() }
}

fn device(id: &str) -> (String, String) {
    let path = format!("SYSTEM\\CurrentControlSet\\Enum\\{id}");
    let name = registry(&path, "FriendlyName").or_else(|| registry(&path, "DeviceDesc")).unwrap_or_default();
    // Names often look like "@oem12.inf,%key%;The real name".
    let name = plain(name.rsplit(';').next().unwrap());
    (if name.starts_with('@') { String::new() } else { name }, format!("SYSTEM\\CurrentControlSet\\Control\\Class\\{}", registry(&path, "Driver").unwrap_or_default()))
}

/// Windows only marks built-in graphics when there is a second graphics card, so the name and the memory have to tell.
fn part_of_processor(name: &str, mb: u64) -> bool { name.contains("Intel") && mb <= 512 || name.contains("Radeon") && name.ends_with("Graphics") }

fn graphics() -> Vec<Spec> {
    let mut found: Vec<(bool, Spec)> = Vec::new();
    for path in d3d::devices() {
        let (name, class) = device(&d3d::actual(&path));
        if name.is_empty() || name.starts_with("Microsoft Basic") { continue }
        let adapter = d3d::Adapter::open(&path);
        let marked = adapter.as_ref().is_some_and(|a| a.integrated);
        let mb = adapter.and_then(|a| a.memory()).map_or(0, |m| m.0 >> 20);
        let built_in = marked || part_of_processor(&name, mb);
        let mut rows = vec![];
        if built_in { row(&mut rows, "Type", "Built into the processor") }
        row(&mut rows, "Memory", if built_in { "Shared with the PC's memory".into() } else if mb >= 1000 { memory_size((mb + 512) / 1024 * 1024) } else if mb > 0 { memory_size(mb) } else { String::new() });
        let maker = registry(&class, "ProviderName").unwrap_or_default();
        let version = registry(&class, "RadeonSoftwareVersion").unwrap_or_else(|| driver_version(&maker, &registry(&class, "DriverVersion").unwrap_or_default()));
        row(&mut rows, "Driver", version);
        row(&mut rows, "Driver date", date(&registry(&class, "DriverDate").unwrap_or_default()));
        found.push((built_in, Spec { part: Part::Gpu, title: name, rows }));
    }
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}

fn memory(bios: &[Record]) -> Vec<Spec> {
    let (mut total, mut slots, mut kind, mut speed, mut sticks) = (0u64, 0, "", 0, Vec::new());
    for r in bios.iter().filter(|r| r.kind == 17 && r.data.len() > 0x12 && r.data[0x12] != 9) {
        slots += 1;
        let mb = match r.two(0x0C) { 0 | 0xFFFF => 0, 0x7FFF => (r.four(0x1C) & 0x7FFF_FFFF) as u64, n if n & 0x8000 != 0 => (n & 0x7FFF) as u64 / 1024, n => n as u64 };
        if mb == 0 { continue }
        total += mb;
        kind = match r.data[0x12] { 0x12 => "DDR", 0x13 => "DDR2", 0x18 => "DDR3", 0x1A => "DDR4", 0x1B => "LPDDR", 0x1C => "LPDDR2", 0x1D => "LPDDR3", 0x1E => "LPDDR4", 0x22 => "DDR5", 0x23 => "LPDDR5", _ => kind };
        // The speed it runs at, or else the speed it is made for.
        let s = [r.two(0x20), r.two(0x15)].into_iter().find(|s| *s > 0 && *s < 0xFFFF).unwrap_or(0);
        speed = if speed == 0 { s } else if s == 0 { speed } else { speed.min(s) };
        let name = full_name(&maker(&r.text(0x17)), &r.text(0x1A));
        let place = r.text(0x10);
        sticks.push((if name.is_empty() { if place.is_empty() { format!("Stick {}", sticks.len() + 1) } else { place } } else { name }, memory_size(mb)));
    }
    if total == 0 {
        let mut kb = 0;
        if unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) } == 0 {
            let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
            m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            unsafe { GlobalMemoryStatusEx(&mut m); }
            kb = m.ullTotalPhys / 1024;
        }
        total = kb / 1024;
    }
    if total == 0 { return vec![] }
    let mut rows = vec![];
    if speed > 0 { row(&mut rows, "Speed", format!("{speed} MT/s")) }
    if !sticks.is_empty() { row(&mut rows, "Slots used", format!("{} of {slots}", sticks.len())) }
    rows.extend(sticks);
    vec![Spec { part: Part::Memory, title: format!("{} {kind} memory", memory_size(total)).replace("  ", " "), rows }]
}

fn board(bios: &[Record]) -> Vec<Spec> {
    let pick = |kind: u8| bios.iter().find(|r| r.kind == kind).map_or((String::new(), String::new()), |r| (maker(&r.text(4)), r.text(5)));
    let ((m, model), (pm, pc)) = (pick(2), pick(1));
    let mut rows = vec![];
    // Shops that build PCs often leave this empty, and some boards just repeat their own name.
    if pc != model { row(&mut rows, "PC model", if pc.is_empty() { pc } else { full_name(&pm, &pc) }) }
    if let Some(r) = bios.iter().find(|r| r.kind == 0) {
        row(&mut rows, "BIOS version", r.text(5));
        row(&mut rows, "BIOS date", date(&r.text(8)));
    }
    if let Some(on) = number("SYSTEM\\CurrentControlSet\\Control\\SecureBoot\\State", "UEFISecureBootEnabled") { row(&mut rows, "Secure Boot", if on != 0 { "On" } else { "Off" }) }
    let title = full_name(&m, &model);
    if title.is_empty() && rows.is_empty() { return vec![] }
    vec![Spec { part: Part::Board, title: if title.is_empty() { "Motherboard".into() } else { title }, rows }]
}

fn drives() -> Vec<Spec> {
    let list: Vec<_> = storage::present().into_iter().filter_map(storage::describe).filter(|d| d.1 > 0).collect();
    if list.is_empty() { return vec![] }
    let total = list.iter().map(|d| d.1).sum();
    let title = if list.len() == 1 { format!("{} of storage", drive_size(total)) } else { format!("{}, {} in total", many(list.len(), "drive"), drive_size(total)) };
    vec![Spec { part: Part::Drives, title, rows: list.into_iter().map(|(name, size, kind)| (name, format!("{} {kind}", drive_size(size)))).collect() }]
}

/// The name and the size across, in inches, that a screen gives about itself.
fn screen_facts(e: &[u8]) -> (String, f32) {
    if e.len() < 128 || e[..8] != [0, 255, 255, 255, 255, 255, 255, 0] { return (String::new(), 0.0) }
    let blocks = || (0..4).map(|i| &e[54 + i * 18..72 + i * 18]);
    let name = blocks().find(|b| b[..4] == [0, 0, 0, 0xFC]).map_or(String::new(), |b| tidy(from_ascii(&b[5..]).split('\n').next().unwrap()));
    // Millimetres from the main picture mode when it has them, or else whole centimetres.
    let b = blocks().next().unwrap();
    let mm = if b[0] | b[1] != 0 { ((b[12] as u32 | (b[14] as u32 >> 4) << 8) as f32, (b[13] as u32 | (b[14] as u32 & 15) << 8) as f32) } else { (0.0, 0.0) };
    let cm = (e[21] as f32 * 10.0, e[22] as f32 * 10.0);
    // Some screens put a shape such as 16 x 9 there instead of a size.
    let (w, h) = if mm.0 > 100.0 && mm.1 > 50.0 && (cm.0 == 0.0 || (mm.0 - cm.0).abs() < 20.0) { mm } else { cm };
    (name, if w > 100.0 && h > 50.0 { (w * w + h * h).sqrt() / 25.4 } else { 0.0 })
}
fn inches(size: f32) -> String { if size <= 0.0 { String::new() } else if size < 20.0 { let t = format!("{size:.1}"); format!("{}\"", t.strip_suffix(".0").unwrap_or(&t)) } else { format!("{size:.0}\"") } }

fn screens() -> Vec<Spec> {
    let mut rows = vec![];
    unsafe {
        let blank = || { let mut d: DISPLAY_DEVICEW = std::mem::zeroed(); d.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32; d };
        for i in 0..64 {
            let mut card = blank();
            if EnumDisplayDevicesW(null(), i, &mut card, 0) == 0 { break }
            if card.StateFlags & 1 == 0 { continue } // not part of the desktop
            let mut mode: DEVMODEW = std::mem::zeroed();
            mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(card.DeviceName.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) == 0 { continue }
            // Windows rounds 59.94 down to 59 and so on.
            let hz = match mode.dmDisplayFrequency { h @ (59 | 119 | 143 | 239) => h + 1, h => h };
            let text = format!("{} x {}{}", mode.dmPelsWidth, mode.dmPelsHeight, if hz > 1 { format!(", {hz} Hz") } else { String::new() });
            let before = rows.len();
            for j in 0..16 {
                let mut screen = blank();
                if EnumDisplayDevicesW(card.DeviceName.as_ptr(), j, &mut screen, 1) == 0 { break } // 1: gives the device path
                if screen.StateFlags & 1 == 0 { continue }
                let id = d3d::actual(&from_wide(&screen.DeviceID));
                let (name, size) = screen_facts(&raw(&format!("SYSTEM\\CurrentControlSet\\Enum\\{id}\\Device Parameters"), "EDID").unwrap_or_default());
                let name = tidy(&format!("{} {}", if name.is_empty() { "Display" } else { &name }, inches(size)));
                rows.push((name, text.clone()));
            }
            if rows.len() == before { rows.push(("Display".into(), text)) }
        }
    }
    if rows.is_empty() { return vec![] }
    vec![Spec { part: Part::Screens, title: many(rows.len(), "display"), rows }]
}

fn windows() -> Vec<Spec> {
    let path = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let build = registry(path, "CurrentBuild").unwrap_or_default();
    let mut name = registry(path, "ProductName").unwrap_or_else(|| "Windows".into());
    // Windows 11 still calls itself 10 here.
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) { name = name.replace("Windows 10", "Windows 11") }
    let mut rows = vec![];
    row(&mut rows, "Version", registry(path, "DisplayVersion").or_else(|| registry(path, "ReleaseId")).unwrap_or_default());
    row(&mut rows, "Build", match number(path, "UBR") { Some(u) if !build.is_empty() => format!("{build}.{u}"), _ => build });
    let mut s: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    unsafe { GetNativeSystemInfo(&mut s) };
    row(&mut rows, "Type", match unsafe { s.Anonymous.Anonymous.wProcessorArchitecture } { 9 => "64-bit", 12 => "64-bit (ARM)", 0 => "32-bit", _ => "" });
    vec![Spec { part: Part::Windows, title: name, rows }]
}

/// Network and sound hardware. Made-up devices, such as those of VPN apps, are left out.
fn gadgets(part: Part) -> Vec<Spec> {
    let (class, buses): (_, &[&str]) = if part == Part::Network { ("{4d36e972-e325-11ce-bfc1-08002be10318}", &["PCI\\", "USB\\"]) } else { ("{4d36e96c-e325-11ce-bfc1-08002be10318}", &["PCI\\", "USB\\", "HDAUDIO\\", "INTELAUDIO\\"]) };
    let (class, flags) = (wide(class), CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT);
    let mut n = 0;
    let mut b;
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut n, class.as_ptr(), flags) != 0 || n < 2 { return vec![] }
        b = vec![0u16; n as usize];
        if CM_Get_Device_ID_ListW(class.as_ptr(), b.as_mut_ptr(), n, flags) != 0 { return vec![] }
    }
    let mut names: Vec<String> = Vec::new();
    for id in b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy) {
        if !buses.iter().any(|p| id.to_ascii_uppercase().starts_with(p)) { continue }
        let name = device(&id).0;
        if !name.is_empty() && !names.contains(&name) { names.push(name) }
    }
    if names.is_empty() { return vec![] }
    vec![Spec { part, title: if part == Part::Network { "Network" } else { "Sound" }.into(), rows: names.into_iter().map(|n| (n, String::new())).collect() }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: u8, length: usize, set: &[(usize, &[u8])], texts: &[&str]) -> Vec<u8> {
        let mut d = vec![0u8; length];
        d[0] = kind;
        d[1] = length as u8;
        for (at, b) in set { d[*at..at + b.len()].copy_from_slice(b) }
        for t in texts { d.extend(t.bytes()); d.push(0) }
        if texts.is_empty() { d.push(0) }
        d.push(0);
        d
    }
    fn pairs(s: &Spec) -> Vec<(&str, &str)> { s.rows.iter().map(|r| (&*r.0, &*r.1)).collect() }

    #[test]
    fn memory_sticks() {
        let stick = |size: u16, more: u32, texts: &[&str]| record(17, 0x28, &[(0x0C, &size.to_le_bytes()), (0x10, &[1]), (0x12, &[0x22]), (0x15, &4800u16.to_le_bytes()), (0x17, &[2]), (0x1A, &[3]), (0x1C, &more.to_le_bytes()), (0x20, &6000u16.to_le_bytes())], texts);
        let mut d = stick(16384, 0, &["DIMM_A2", "G Skill Intl", "F5-6000J3038F16G   "]);
        d.extend(stick(0x7FFF, 32768, &["DIMM_B2", "Unknown", "Not Specified"]));
        d.extend(stick(0, 0, &["DIMM_A1", "", ""]));
        d.extend(record(127, 4, &[], &[]));
        let s = &memory(&records(&d))[0];
        assert_eq!(s.title, "48 GB DDR5 memory");
        assert_eq!(pairs(s), [("Speed", "6000 MT/s"), ("Slots used", "2 of 3"), ("G Skill Intl F5-6000J3038F16G", "16 GB"), ("DIMM_B2", "32 GB")]);
    }

    #[test]
    fn motherboard() {
        let mut d = record(0, 0x18, &[(4, &[1, 2]), (8, &[3])], &["American Megatrends Inc.", "2413", "05/14/2024"]);
        d.extend(record(1, 0x1B, &[(4, &[1, 2])], &["System manufacturer", "System Product Name"]));
        d.extend(record(2, 0x0F, &[(4, &[1, 2])], &["ASUSTeK COMPUTER INC.", "ROG STRIX B650E-F GAMING WIFI"]));
        let s = &board(&records(&d))[0];
        assert_eq!(s.title, "ASUS ROG STRIX B650E-F GAMING WIFI");
        assert_eq!(pairs(s)[..2], [("BIOS version", "2413"), ("BIOS date", "14 May 2024")]);
    }

    #[test]
    fn broken_tables_dont_crash() {
        let good = record(17, 0x28, &[(0x0C, &[0, 64])], &["A", "B"]);
        for n in 0..good.len() { let r = records(&good[..n]); memory(&r); board(&r); }
        records(&[17, 3, 0, 0, 0, 0]);
        for n in 0..128 { screen_facts(&vec![0u8; n]); }
        count(&[0, 0, 0, 0, 200, 0, 0, 0, 1]);
    }

    #[test]
    fn two_kinds_of_cores() {
        let core = |class: u8, mask: u64| { let mut b = vec![0u8; 48]; b[4] = 48; b[9] = class; b[30] = 1; b[32..40].copy_from_slice(&mask.to_le_bytes()); b };
        let mut cache = vec![0u8; 56]; cache[0] = 2; cache[4] = 56; cache[8] = 3; cache[12..16].copy_from_slice(&(30u32 << 20).to_le_bytes());
        let all = [core(1, 3), core(1, 12), core(0, 16), cache].concat();
        assert_eq!(count(&all), Cores { strong: 2, small: 1, threads: 5, l2: 0, l3: 30 << 20 });
    }

    #[test]
    fn screen() {
        let mut e = vec![0u8; 128];
        e[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        (e[21], e[22]) = (60, 34);
        e[54] = 1; e[66] = (597 & 255) as u8; e[67] = (336 & 255) as u8; e[68] = 0x21;
        e[72..90].copy_from_slice(b"\0\0\0\xFC\0DELL S2721DGF");
        let (name, size) = screen_facts(&e);
        assert_eq!((name.as_str(), inches(size).as_str()), ("DELL S2721DGF", "27\""));
        assert_eq!(inches(15.6), "15.6\"");
    }

    #[test]
    fn copied_text() {
        let s = |part, title: &str, rows: &[(&str, &str)]| Spec { part, title: title.into(), rows: rows.iter().map(|r| (r.0.into(), r.1.into())).collect() };
        assert_eq!(as_text(&[s(Part::Cpu, "AMD Ryzen 5", &[("Cores", "6")]), s(Part::Sound, "Sound", &[("Realtek Audio", "")])]),
            "PC specs\r\n\r\nProcessor: AMD Ryzen 5\r\n  Cores: 6\r\n\r\nSound\r\n  Realtek Audio\r\n");
    }

    #[test]
    fn small_things() {
        assert_eq!(driver_version("NVIDIA", "32.0.15.6094"), "560.94");
        assert_eq!(driver_version("Intel Corporation", "31.0.101.5333"), "31.0.101.5333");
        assert_eq!([drive_size(2_000_398_934_016), drive_size(500_107_862_016), drive_size(1_920_383_410_176), drive_size(1_000_204_886_016)], ["2 TB", "500 GB", "1.9 TB", "1 TB"]);
        assert_eq!([date("5-14-2024"), date("01/02/23"), date("soon")], ["14 May 2024", "2 Jan 2023", "soon"]);
        assert_eq!([maker("Micron Technology, Inc."), maker("Gigabyte Technology Co., Ltd."), maker("Kingston")], ["Micron Technology", "Gigabyte", "Kingston"]);
        assert_eq!([memory_size(16384), memory_size(12288), memory_size(512)], ["16 GB", "12 GB", "512 MB"]);
        assert_eq!([processor_name("AMD Ryzen 7 7800X3D 8-Core Processor"), processor_name(&plain("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz")), processor_name("13th Gen Intel Core i5-13600K")], ["AMD Ryzen 7 7800X3D", "Intel Core i7-9700K", "13th Gen Intel Core i5-13600K"]);
        assert_eq!([part_of_processor("Intel UHD Graphics 770", 128), part_of_processor("AMD Radeon 780M Graphics", 4096), part_of_processor("AMD Radeon RX 7800 XT", 16368), part_of_processor("Intel Arc A770 Graphics", 16288)], [true, true, false, false]);
        assert_eq!(real("Corsair".into()), "Corsair");
    }
}

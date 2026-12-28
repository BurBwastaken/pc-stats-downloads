//! Finds which apps use the most processor, memory or graphics. Nothing here runs unless its list is on screen.
use crate::sensors::{from_wide, library, wide};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Use { Cpu, Memory, Gpu }
pub struct App { pub name: String, pub text: String, pub value: f32 }


struct Process { id: u32, name: String, time: i64, memory: u64 }

#[derive(Default)]
struct State { titles: HashMap<String, String>, times: Option<(Instant, HashMap<u32, i64>)>, graphics: Option<(Counters, Instant)> }
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn processes() -> Vec<Process> {
    let mut buffer: Vec<u64> = vec![0; 32 * 1024];
    loop {
        let mut needed = 0;
        let r = unsafe { crate::sensors::cpu::NtQuerySystemInformation(5, buffer.as_mut_ptr() as _, (buffer.len() * 8) as u32, &mut needed) };
        if r == 0 { break }
        if r != 0xC000_0004u32 as i32 || buffer.len() > 8 << 20 { return Vec::new() }
        buffer = vec![0; needed as usize / 8 + 8192];
    }
    let mut list = Vec::new();
    let mut at = 0;
    let base = buffer.as_ptr() as *const u8;
    unsafe {
        loop {
            let p = base.add(at);
            let n8 = |i: usize| (p.add(i) as *const u64).read_unaligned();
            let (length, text) = ((p.add(56) as *const u16).read_unaligned() as usize / 2, n8(64) as *const u16);
            let name = if text.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(text, length)) };
            let name = if name.to_ascii_lowercase().ends_with(".exe") { name[..name.len() - 4].to_string() } else { name };
            // The smaller of the two leaves out most memory that is shared between apps.
            if n8(80) != 0 { list.push(Process { id: n8(80) as u32, name, time: (n8(40) + n8(48)) as i64, memory: n8(144).min(n8(200)) }) }
            let next = (p as *const u32).read_unaligned() as usize;
            if next == 0 { break }
            at += next;
        }
    }
    list
}

/// Gives None when it needs a second look a moment later, because processor and graphics use are measured over time.
pub fn read(kind: Use) -> Result<Option<Vec<App>>, String> {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = guard.get_or_insert_with(State::default);
    let all = processes();
    if all.is_empty() { return Err("no list of processes".into()) }
    let use_now: HashMap<u32, f32> = match kind {
        Use::Memory => all.iter().map(|p| (p.id, p.memory as f32 / 1048576.0)).collect(),
        Use::Cpu => {
            let now = Instant::now();
            let before = state.times.replace((now, all.iter().map(|p| (p.id, p.time)).collect()));
            let Some((since, before)) = before.filter(|b| (now - b.0).as_secs() < 10) else { return Ok(None) };
            let available = (now - since).as_secs_f64() * 1e7 * unsafe { GetActiveProcessorCount(0xFFFF) }.max(1) as f64;
            all.iter().filter_map(|p| { let old = *before.get(&p.id)?; if p.time < old { None } else { Some((p.id, ((p.time - old) as f64 / available * 100.0).min(100.0) as f32)) } }).collect()
        }
        Use::Gpu => {
            let fresh = state.graphics.as_ref().map_or(true, |g| g.1.elapsed().as_secs() >= 10);
            if fresh {
                let mut c = Counters::open()?;
                c.collect()?;
                state.graphics = Some((c, Instant::now()));
                return Ok(None);
            }
            let g = state.graphics.as_mut().unwrap();
            g.1 = Instant::now();
            g.0.collect()?;
            g.0.busiest()?
        }
    };
    let mut groups: HashMap<&str, (f32, u32, usize)> = HashMap::new();
    for p in &all {
        if let Some(v) = use_now.get(&p.id) { let g = groups.entry(&p.name).or_insert((0.0, p.id, 0)); g.0 += v; g.2 += 1 }
    }
    let least = if kind == Use::Memory { 1.0 } else { 0.05 };
    let mut top: Vec<_> = groups.into_iter().filter(|g| g.1 .0 >= least).collect();
    top.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0).then(a.0.cmp(b.0)));
    top.truncate(8);
    Ok(Some(top.into_iter().map(|(name, (value, id, count))| {
        let title = state.titles.entry(name.to_string()).or_insert_with(|| title(id).unwrap_or(name.to_string()));
        App {
            name: if count > 1 { format!("{title} ({count})") } else { title.clone() },
            text: if kind != Use::Memory { format!("{value:.1} %") } else if value >= 1024.0 { format!("{:.1} GB", value / 1024.0) } else { format!("{value:.0} MB") },
            value,
        }
    }).collect()))
}

/// Forgets the measurements when the list closes.
pub fn rest() { if let Ok(mut s) = STATE.try_lock() { if let Some(s) = s.as_mut() { s.times = None; s.graphics = None } } }

/// "Google Chrome" instead of "chrome", where the app says what it is called.
fn title(id: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if h.is_null() { return None }
        let mut path = [0u16; 1024];
        let mut n = 1024;
        let ok = QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut n);
        CloseHandle(h);
        if ok == 0 { return None }
        let size = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        if size == 0 { return None }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr() as _) == 0 { return None }
        let find = |what: &str| {
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            if VerQueryValueW(data.as_ptr() as _, wide(what).as_ptr(), &mut p, &mut n) == 0 || n == 0 { None } else { Some((p as *const u16, n as usize)) }
        };
        let mut languages = vec![(0x0409, 1200), (0x0409, 1252)];
        if let Some((p, n)) = find("\\VarFileInfo\\Translation") { if n >= 4 { languages.insert(0, (*p, *p.add(1))) } }
        languages.into_iter().find_map(|(a, b)| {
            let (p, n) = find(&format!("\\StringFileInfo\\{a:04x}{b:04x}\\FileDescription"))?;
            let text = from_wide(std::slice::from_raw_parts(p, n)).trim().to_string();
            if text.is_empty() { None } else { Some(text) }
        })
    }
}

/// Windows reports each app's use of each part of the graphics card. Like Task Manager, this takes the busiest part.
struct Counters { query: isize, counter: isize, collect: unsafe extern "C" fn(isize) -> u32, array: unsafe extern "C" fn(isize, u32, *mut u32, *mut u32, *mut Item) -> u32, close: unsafe extern "C" fn(isize) -> u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Item { name: *const u16, status: u32, value: f64 }

impl Counters {
    fn open() -> Result<Counters, String> {
        let dll = library("pdh.dll");
        let go = || {
            let open = import!(dll, "PdhOpenQueryW", fn(*const u16, usize, *mut isize) -> u32)?;
            let add = import!(dll, "PdhAddEnglishCounterW", fn(isize, *const u16, usize, *mut isize) -> u32)?;
            let mut c = Counters { query: 0, counter: 0, collect: import!(dll, "PdhCollectQueryData", fn(isize) -> u32)?,
                array: import!(dll, "PdhGetFormattedCounterArrayW", fn(isize, u32, *mut u32, *mut u32, *mut Item) -> u32)?, close: import!(dll, "PdhCloseQuery", fn(isize) -> u32)? };
            unsafe {
                if open(std::ptr::null(), 0, &mut c.query) != 0 { return None }
                if add(c.query, wide("\\GPU Engine(*)\\Utilization Percentage").as_ptr(), 0, &mut c.counter) != 0 { return None }
            }
            Some(c)
        };
        go().ok_or("no graphics counters".into())
    }

    fn collect(&mut self) -> Result<(), String> { match unsafe { (self.collect)(self.query) } { 0 => Ok(()), e => Err(format!("graphics counters gave {e:#x}")) } }

    fn busiest(&self) -> Result<HashMap<u32, f32>, String> {
        let (mut size, mut n) = (0, 0);
        const DOUBLE: u32 = 0x200;
        unsafe { (self.array)(self.counter, DOUBLE, &mut size, &mut n, std::ptr::null_mut()); }
        if size == 0 { return Ok(HashMap::new()) }
        // Room for a few more, in case an app starts in between.
        size += 4096;
        let mut buffer = vec![0u64; size as usize / 8 + 1];
        let e = unsafe { (self.array)(self.counter, DOUBLE, &mut size, &mut n, buffer.as_mut_ptr() as _) };
        if e != 0 { return Err(format!("graphics counters gave {e:#x}")) }
        let items = unsafe { std::slice::from_raw_parts(buffer.as_ptr() as *const Item, n as usize) };
        let mut parts: HashMap<(u32, String), f32> = HashMap::new();
        for i in items {
            if i.status > 1 || i.name.is_null() { continue }
            // Names look like pid_1234_luid_0x0_0x1_phys_0_eng_0_engtype_3D
            let name = unsafe { let mut n = 0; while *i.name.add(n) != 0 { n += 1 } String::from_utf16_lossy(std::slice::from_raw_parts(i.name, n)) };
            let (Some(id), Some(at)) = (name.split('_').nth(1).and_then(|x| x.parse().ok()), name.find("engtype_")) else { continue };
            *parts.entry((id, name[at..].to_string())).or_insert(0.0) += i.value as f32;
        }
        let mut out = HashMap::new();
        for ((id, _), v) in parts { let e: &mut f32 = out.entry(id).or_insert(0.0); *e = e.max(v).min(100.0) }
        Ok(out)
    }
}
impl Drop for Counters { fn drop(&mut self) { if self.query != 0 { unsafe { (self.close)(self.query); } } } }

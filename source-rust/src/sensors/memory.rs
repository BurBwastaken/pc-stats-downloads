//! Memory use. MPL 2.0, see mod.rs.
use super::*;
use windows_sys::Win32::System::SystemInformation::*;

pub struct Memory { hw: Hw, virt: bool }

pub fn find(out: &mut Vec<Box<dyn Device>>) {
    for virt in [true, false] {
        let mut hw = Hw::new(if virt { "Virtual Memory" } else { "Total Memory" }, HwType::Memory);
        hw.add("Memory Used", Kind::Data);
        hw.add("Memory Available", Kind::Data);
        hw.add("Memory", Kind::Load);
        out.push(Box::new(Memory { hw, virt }));
    }
}

impl Device for Memory {
    fn hw(&self) -> &Hw { &self.hw }
    fn update(&mut self) {
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 { return }
        let (total, free) = if self.virt { (m.ullTotalPageFile, m.ullAvailPageFile) } else { (m.ullTotalPhys, m.ullAvailPhys) };
        let gb = 1024f32 * 1024.0 * 1024.0;
        self.hw.put(0, total.saturating_sub(free) as f32 / gb);
        self.hw.put(1, free as f32 / gb);
        if total > 0 { self.hw.put(2, 100.0 - 100.0 * free as f32 / total as f32) }
    }
}

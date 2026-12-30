//! Made-up hardware, to test the window on a PC without sensors. Not part of the real app.
use crate::sensors::*;
pub struct Fake { hw: Hw, base: Vec<f32>, step: f32 }
pub fn find(kind: &str, out: &mut Vec<Box<dyn Device>>) {
    use Kind::*;
    let mut add = |name: &str, ty, list: &[(&str, Kind, f32)]| {
        let mut hw = Hw::new(name, ty);
        for x in list { hw.add(x.0, x.1); }
        out.push(Box::new(Fake { hw, base: list.iter().map(|x| x.2).collect(), step: name.len() as f32 }));
    };
    match kind {
        "Cpu" => add("AMD Ryzen 7 7800X3D", HwType::Cpu, &[("CPU Total", Load, 23.0), ("CPU Core #1", Load, 40.0), ("CPU Core #2", Load, 12.0), ("CPU Core #3", Load, 8.0), ("CPU Core #4", Load, 31.0),
            ("Core (Tctl/Tdie)", Temperature, 61.0), ("CCD1 (Tdie)", Temperature, 55.0), ("Package", Power, 48.0), ("Core #1", Clock, 4850.0), ("Core #2", Clock, 4700.0)]),
        "Memory" => add("Total Memory", HwType::Memory, &[("Memory Used", Data, 14.2), ("Memory Available", Data, 17.6), ("Memory", Load, 44.0)]),
        "Gpu" => add("NVIDIA GeForce RTX 4070", HwType::GpuNvidia, &[("GPU Core", Temperature, 72.0), ("GPU Hot Spot", Temperature, 84.0), ("GPU Core", Load, 91.0), ("GPU Memory", Load, 55.0), ("GPU Fan", Fan, 1450.0), ("GPU Core", Clock, 2610.0), ("GPU Package", Power, 187.0), ("D3D 3D", Load, 90.0)]),
        "Motherboard" => add("Nuvoton NCT6798D", HwType::SuperIO, &[("CPU Core", Temperature, 58.0), ("Motherboard", Temperature, 36.0), ("Fan #1", Fan, 890.0), ("Fan #2", Fan, 1210.0)]),
        _ => for n in ["Samsung SSD 990 PRO 2TB", "WDC WD40EZAZ-00SF3B0"] { add(n, HwType::Storage, &[("Temperature", Temperature, 41.0), ("Used Space", Load, 63.0), ("Free Space", Data, 740.0), ("Total Activity", Load, 6.0)]) },
    }
}
impl Device for Fake {
    fn hw(&self) -> &Hw { &self.hw }
    fn update(&mut self) {
        if std::env::var("STILL").is_err() { self.step += 1.0 }
        for i in 0..self.base.len() { let b = self.base[i]; self.hw.put(i, (b + b * 0.12 * (self.step * 0.5 + i as f32 * 1.7).sin()).max(0.0)) }
    }
}

pub fn specs() -> Vec<crate::specs::Spec> {
    use crate::specs::{Part::*, Spec};
    let s = |part, title: &str, rows: &[(&str, &str)]| Spec { part, title: title.into(), rows: rows.iter().map(|r| (r.0.into(), r.1.into())).collect() };
    vec![s(Cpu, "AMD Ryzen 7 7800X3D", &[("Cores", "8"), ("Threads", "16"), ("Base speed", "4.2 GHz"), ("L2 cache", "8 MB"), ("L3 cache", "96 MB"), ("Socket", "AM5")]),
        s(Gpu, "NVIDIA GeForce RTX 4070", &[("Memory", "12 GB"), ("Driver", "560.94"), ("Driver date", "14 Aug 2024")]),
        s(Memory, "32 GB DDR5 memory", &[("Speed", "6000 MT/s"), ("Slots used", "2 of 4"), ("G Skill Intl F5-6000J3038F16G", "16 GB"), ("G Skill Intl F5-6000J3038F16G", "16 GB")]),
        s(Board, "ASUS ROG STRIX B650E-F GAMING WIFI", &[("BIOS version", "2413"), ("BIOS date", "14 May 2024"), ("Secure Boot", "On")]),
        s(Drives, "2 drives, 6 TB in total", &[("Samsung SSD 990 PRO 2TB", "2 TB NVMe SSD"), ("WDC WD40EZAZ-00SF3B0", "4 TB hard drive")]),
        s(Screens, "2 displays", &[("DELL S2721DGF 27\"", "2560 x 1440, 165 Hz"), ("LG ULTRAGEAR 24\"", "1920 x 1080, 144 Hz")]),
        s(Windows, "Windows 11 Pro", &[("Version", "24H2"), ("Build", "26100.2605"), ("Type", "64-bit")]),
        s(Network, "Network", &[("Intel Ethernet Controller I226-V", ""), ("MediaTek Wi-Fi 6E MT7922 (RZ616) 160MHz Wireless LAN Card", "")]),
        s(Sound, "Sound", &[("NVIDIA High Definition Audio", ""), ("Realtek Audio", "")])]
}

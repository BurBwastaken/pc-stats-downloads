//! The motherboard chips that watch temperatures and fans. MPL 2.0, see mod.rs.
use super::nuvoton_tables::{self as nt, Source};
use super::pawnio::{self, PawnIo};
use std::time::{Duration, Instant};

/// One of the two places such a chip can be.
pub struct Port { io: PawnIo, pub register: u16 }

impl Port {
    pub fn open(register: u16) -> Port {
        let io = PawnIo::load(include_bytes!("../data/LpcIO.bin"));
        io.run("ioctl_select_slot", &[if register == 46 { 0 } else { 1 }], &mut []);
        Port { io, register }
    }
    pub fn ready(&self) -> bool { self.io.loaded() }
    pub fn read(&self, port: u16) -> u8 { self.io.one("ioctl_pio_inb", &[port as i64]) as u8 }
    pub fn write(&self, port: u16, v: u8) { self.io.run("ioctl_pio_outb", &[port as i64, v as i64], &mut []); }
    pub fn byte(&self, r: u8) -> u8 { self.io.one("ioctl_superio_inb", &[r as i64]) as u8 }
    pub fn word(&self, r: u8) -> u16 { self.io.one("ioctl_superio_inw", &[r as i64]) as u16 }
    pub fn put(&self, r: u8, v: u8) { self.io.run("ioctl_superio_outb", &[r as i64, v as i64], &mut []); }
    pub fn find_bars(&self) { self.io.run("ioctl_find_bars", &[], &mut []); }
    pub fn select(&self, device: u8) { self.put(7, device) }
    pub fn enter(&self) { self.write(self.register, 135); self.write(self.register, 135) }
    pub fn exit(&self) { self.write(self.register, 170) }
    pub fn unlock(&self) {
        let v = self.byte(40);
        if v & 0x10 != 0 { self.put(40, v & 0xEF) }
    }
    pub fn ite_enter(&self) { for v in [135, 1, 85, if self.register == 78 { 170 } else { 85 }] { self.write(self.register, v) } }
    pub fn ite_exit(&self) {
        if self.register != 78 {
            self.write(self.register, 2);
            self.write(self.register + 1, 2);
        }
    }
}

pub trait Chip {
    /// How many temperatures and fans it has.
    fn size(&self) -> (usize, usize);
    /// Fills in the readings. Only the fans marked as wanted are read.
    fn read(&mut self, temps: &mut [Option<f32>], fans: &mut [Option<f32>], wanted: &[bool]);
    fn volts(&self, _index: usize) -> Option<f32> { None }
    fn gpio(&self, _index: u16) -> Option<u8> { None }
    fn set_gpio(&self, _index: u16, _value: u8) {}
}

pub fn build(name: &'static str, port: Port, address: u16, gpio: u16, version: u8) -> Box<dyn Chip> {
    if name.starts_with("IT") { Box::new(Ite::new(port, name, address, gpio, version)) }
    else if name.starts_with("NCT") { Box::new(Nuvoton::new(port, name, address)) }
    else if name.starts_with('W') { Box::new(Winbond::new(port, name, address)) }
    else { Box::new(Fintek { port, name, address }) }
}

fn small(v: u8) -> Option<f32> { let v = v as i8; if v > 0 && v < 127 { Some(v as f32) } else { None } }

// ---- ITE ----

struct Ite { port: Port, name: &'static str, address: u16, gpio: u16, temps: usize, fans: usize, off: [bool; 6], wide: bool, bank: bool, spare6: bool, gpios: u16 }

impl Ite {
    fn new(port: Port, name: &'static str, address: u16, gpio: u16, version: u8) -> Ite {
        let mut c = Ite { port, name, address, gpio, temps: 0, fans: 0, off: [false; 6], wide: false, bank: false, spare6: false, gpios: 0 };
        let (vendor, ok) = c.byte(88);
        if !ok || (vendor != 144 && vendor != 127) { return c }
        let (config, ok) = c.byte(0);
        if !ok || (config & 0x10 == 0 && name != "IT8655E" && name != "IT8665E") { return c }
        c.spare6 = matches!(name, "IT8625E" | "IT8665E");
        c.bank = matches!(name, "IT8665E" | "IT8655E");
        (c.temps, c.fans) = match name {
            "IT8613E" => (4, 5),
            "IT8625E" => (3, 6),
            "IT8628E" | "IT8665E" | "IT8686E" | "IT8688E" | "IT8689E" | "IT8696E" => (6, 6),
            "IT8631E" | "IT8638E" => (2, 2),
            "IT87952E" | "IT8792E" | "IT8705F" => (3, 3),
            "IT8655E" => (6, 3),
            _ => (3, 5),
        };
        c.gpios = match name { "IT8712F" | "IT8716F" | "IT8718F" | "IT8726F" => 5, "IT8720F" | "IT8721F" => 8, _ => 0 };
        c.wide = (name != "IT8705F" || version >= 3) && (name != "IT8712F" || version >= 8);
        if c.wide {
            let (v, ok) = c.byte(12);
            if !ok { return c }
            if c.fans >= 5 {
                c.off[3] = v & 0x10 == 0;
                c.off[4] = v & 0x20 == 0;
            }
            if c.fans >= 6 {
                if name == "IT8665E" {
                    let (v, ok) = c.byte(11);
                    if ok { c.off[5] = v & 8 == 0 }
                } else { c.off[5] = v & 4 == 0 }
            }
        }
        c
    }

    fn byte(&self, r: u8) -> (u8, bool) {
        self.port.write(self.address + 5, r);
        let v = self.port.read(self.address + 6);
        (v, self.port.read(self.address + 5) == r || self.name == "IT8688E")
    }
}

impl Chip for Ite {
    fn size(&self) -> (usize, usize) { (self.temps, self.fans) }
    fn gpio(&self, i: u16) -> Option<u8> { if i < self.gpios { Some(self.port.read(self.gpio + i)) } else { None } }
    fn set_gpio(&self, i: u16, v: u8) { if i < self.gpios { self.port.write(self.gpio + i, v) } }
    fn read(&mut self, temps: &mut [Option<f32>], fans: &mut [Option<f32>], wanted: &[bool]) {
        let Some(_held) = pawnio::isa().wait(10) else { return };
        if self.bank {
            let (v, ok) = self.byte(6);
            if ok {
                self.port.write(self.address + 5, 6);
                self.port.write(self.address + 6, v & 0x9F);
                self.port.read(self.address + 5);
            }
        }
        for (i, t) in temps.iter_mut().enumerate() {
            let (v, ok) = self.byte(41 + i as u8);
            if ok { *t = small(v) }
        }
        let low = [13, 14, 15, 128, 130, if self.spare6 { 147 } else { 76 }];
        let high = [24, 25, 26, 129, 131, if self.spare6 { 148 } else { 77 }];
        for i in 0..fans.len() {
            if !wanted[i] || self.off[i] { continue }
            let (a, ok) = self.byte(low[i]);
            if !ok { continue }
            if self.wide {
                let (b, ok) = self.byte(high[i]);
                if !ok { continue }
                let n = a as u32 | (b as u32) << 8;
                fans[i] = if n > 63 { Some(if n < 65535 { 1350000.0 / (n * 2) as f32 } else { 0.0 }) } else { None };
            } else {
                let mut divide = 2;
                if i < 2 {
                    let (v, ok) = self.byte(11);
                    if !ok { continue }
                    divide = 1 << ((v >> (3 * i)) & 7);
                }
                fans[i] = if a > 0 { Some(if a < 255 { 1350000.0 / (a as u32 * divide) as f32 } else { 0.0 }) } else { None };
            }
        }
    }
}

// ---- Nuvoton ----

struct Nuvoton { port: Port, name: &'static str, address: u16, paged: bool, ok: bool, sources: Vec<Source>, temps: usize, fans: Vec<u16>, counts: bool, least: u32 }

impl Nuvoton {
    fn new(port: Port, name: &'static str, address: u16) -> Nuvoton {
        let paged = matches!(name, "NCT6683D" | "NCT6686D" | "NCT6687D" | "NCT6687DR");
        let mut c = Nuvoton { port, name, address, paged, ok: false, sources: vec![], temps: 0, fans: vec![], counts: false, least: 0 };
        c.ok = c.genuine();
        if !c.ok { return c }
        match name {
            "NCT6771F" | "NCT6776F" => {
                let old = name == "NCT6771F";
                c.least = if old { 20 } else { 164 };
                c.fans = (0..if old { 4 } else { 5 }).map(|i| 1622 + i * 2).collect();
                c.sources = vec![(if old { 5 } else { 12 }, 39, 0, -1, 1569, 0), (2, 115, 116, 7, 256, 0), (3, 117, 118, 7, 512, 0), (1, 119, 120, 7, 768, 0),
                    (0, 336, 337, 7, 1570, 0), (0, 592, 593, 7, 1571, 0), (0, 1579, 1582, 0, 1572, 0), (0, 1580, 1582, 1, 1573, 0), (0, 1581, 1582, 2, 1574, 0)];
                c.temps = 4;
            }
            "NCT610XD" => {
                c.least = 164;
                c.fans = vec![48, 50, 52];
                c.sources = nt::T610X.to_vec();
                c.temps = 7;
            }
            "NCT6683D" | "NCT6686D" | "NCT6687D" | "NCT6687DR" => {
                let r = name == "NCT6687DR";
                c.temps = if r { 7 } else { 11 };
                c.sources = (0..c.temps as u16).map(|i| (0, 256 + i * 2, 0, -1, 0, 0)).collect();
                c.fans = if r { vec![320, 322, 324, 326, 328, 330, 332, 334, 336, 338, 350, 348, 346, 344, 342, 340] } else { (0..16).map(|i| 320 + i * 2).chain([2130]).collect() };
                // Turns on fan speed counting, as LibreHardwareMonitor does.
                let v = c.byte(384);
                if v & 0x80 == 0 { c.put(384, v | 0x80) }
                for i in 0..5 { c.put(443 + i, 97 + i as u8) }
            }
            _ => {
                c.counts = true;
                let n = match name { "NCT6779D" => 5, "NCT6796DR" | "NCT6798D" | "NCT6797D" | "NCT6799D" | "NCT6701D" | "NCT5585D" | "NCT6796DS" => 7, _ => 6 };
                c.fans = [1200, 1202, 1204, 1206, 1208, 1210, 1228][..n].to_vec();
                c.sources = match name {
                    "NCT6791D" | "NCT6792D" | "NCT6793D" | "NCT6795D" | "NCT6701D" => nt::T6791,
                    "NCT6796D" | "NCT6796DR" | "NCT6797D" => nt::T6796,
                    "NCT6798D" | "NCT6799D" => nt::T6798,
                    "NCT6796DS" => nt::T6796DS,
                    "NCT5585D" => nt::T5585,
                    _ => nt::T6779,
                }.to_vec();
                c.temps = c.sources.len();
            }
        }
        c
    }

    fn genuine(&self) -> bool {
        if self.paged || self.name == "NCT6701D" { return true }
        let (high, low) = if self.name == "NCT610XD" { (33022, 254) } else { (32847, 79) };
        (self.byte(high) as u16) << 8 | self.byte(low) as u16 == 23715
    }

    /// Waits until the chip isn't busy with something else, then points it at a register.
    fn aim(&self, r: u16) {
        let a = self.address;
        if !self.paged {
            self.port.write(a + 5, 78);
            self.port.write(a + 6, (r >> 8) as u8);
            self.port.write(a + 5, r as u8);
            return;
        }
        let end = Instant::now() + Duration::from_millis(500);
        loop {
            if self.port.read(a + 4) == 255 { break }
            if Instant::now() > end {
                self.port.write(a + 4, 255);
                break;
            }
            pawnio::sleep(1);
        }
        self.port.write(a + 4, (r >> 8) as u8);
        self.port.write(a + 5, r as u8);
    }
    fn byte(&self, r: u16) -> u8 {
        self.aim(r);
        let v = self.port.read(self.address + 6);
        if self.paged { self.port.write(self.address + 4, 255) }
        v
    }
    fn put(&self, r: u16, v: u8) {
        self.aim(r);
        self.port.write(self.address + 6, v);
        if self.paged { self.port.write(self.address + 4, 255) }
    }

    fn counted(&self, high: u8, low: u8) -> Option<f32> {
        if self.name == "NCT6687D" && high == 255 && low == 248 { return Some(0.0) }
        let n = (high as u32) << 5 | (low & 0x1F) as u32;
        if n >= 8191 { Some(0.0) } else if n >= 21 { Some(1350000.0 / n as f32) } else { None }
    }
}

impl Chip for Nuvoton {
    fn size(&self) -> (usize, usize) { (self.temps, self.fans.len()) }

    fn volts(&self, i: usize) -> Option<f32> {
        let _held = pawnio::isa().wait(10)?;
        Some(0.008 * self.byte(1152 + i as u16) as f32)
    }

    fn read(&mut self, temps: &mut [Option<f32>], fans: &mut [Option<f32>], wanted: &[bool]) {
        if !self.ok { return }
        let Some(_held) = pawnio::isa().wait(10) else { return };
        // Some chips lock themselves again, for example after the PC sleeps.
        if self.counts && !matches!(self.name, "NCT6779D" | "NCT6701D") && !self.genuine() {
            self.port.enter();
            self.port.unlock();
            self.port.exit();
        }
        let mut seen = 0u64;
        let careful = matches!(self.name, "NCT6796D" | "NCT6796DR" | "NCT6798D" | "NCT6797D" | "NCT6799D" | "NCT5585D" | "NCT6796DS");
        for (i, &(source, register, half, bit, from, _)) in self.sources.iter().enumerate() {
            if self.paged || self.name == "NCT610XD" {
                let v = self.byte(register) as i8 as f32;
                let h = if self.paged { self.byte(register + 1) >> 7 } else if bit >= 0 { self.byte(half) >> bit & 1 } else { 0 };
                temps[i] = Some(v + 0.5 * h as f32);
                continue;
            }
            if careful && register == 0 { continue }
            let mut v = (self.byte(register) as i8 as i32) << 1;
            if bit > 0 { v |= (self.byte(half) >> bit & 1) as i32 }
            let source = if !careful { self.byte(from) } else if from > 0 { self.byte(from) & 0x1F } else { source };
            if careful && seen & 1 << (source & 63) != 0 { continue }
            let t = 0.5 * v as f32;
            let t = if (-55.0..=125.0).contains(&t) { Some(t) } else { None };
            if t.is_some() || !careful { seen |= 1 << (source & 63) }
            for (j, s) in self.sources.iter().enumerate().take(temps.len()) { if s.0 == source { temps[j] = t } }
        }
        for (i, s) in self.sources.iter().enumerate() {
            if s.5 == 0 || seen & 1 << (s.0 & 63) != 0 { continue }
            let t = self.byte(s.5) as i8 as f32;
            temps[i] = if t > 0.0 && t <= 125.0 { Some(t) } else { None };
        }
        for (i, r) in self.fans.iter().enumerate() {
            if !wanted[i] { continue }
            let (a, b) = (self.byte(*r), self.byte(r + 1));
            let n = (a as u32) << 8 | b as u32;
            fans[i] = if self.counts || (self.paged && *r == 2130) { self.counted(a, b) }
                else if self.paged { Some(n as f32) }
                else { Some(if n > self.least { n as f32 } else { 0.0 }) };
        }
    }
}

// ---- Winbond ----

struct Winbond { port: Port, address: u16, temps: usize, fans: usize, peci: [bool; 3] }

impl Winbond {
    fn new(port: Port, name: &'static str, address: u16) -> Winbond {
        let mut c = Winbond { port, address, temps: 0, fans: 0, peci: [false; 3] };
        if (c.byte(128, 79) as u16) << 8 | c.byte(0, 79) as u16 != 23715 { return c }
        c.temps = 3;
        c.fans = if matches!(name, "W83627HF" | "W83627THF" | "W83687THF") { 3 } else { 5 };
        let v = c.byte(0, 73);
        match name {
            "W83667HG" | "W83667HGB" => c.peci = [v & 4 != 0, v & 0x40 != 0, false],
            "W83627DHG" | "W83627DHGP" => c.peci = [v & 7 != 0, v & 0x70 != 0, false],
            _ => {}
        }
        c
    }
    fn byte(&self, bank: u8, r: u8) -> u8 {
        self.port.write(self.address + 5, 78);
        self.port.write(self.address + 6, bank);
        self.port.write(self.address + 5, r);
        self.port.read(self.address + 6)
    }
}

impl Chip for Winbond {
    fn size(&self) -> (usize, usize) { (self.temps, self.fans) }
    fn read(&mut self, temps: &mut [Option<f32>], fans: &mut [Option<f32>], wanted: &[bool]) {
        let Some(_held) = pawnio::isa().wait(10) else { return };
        for (i, t) in temps.iter_mut().enumerate() {
            let (bank, r) = [(1, 80), (2, 80), (0, 39)][i];
            let mut v = (self.byte(bank, r) as i8 as i32) << 1;
            if bank > 0 { v |= (self.byte(bank, r + 1) >> 7) as i32 }
            let v = v as f32 / 2.0;
            *t = if (-55.0..=125.0).contains(&v) && !self.peci[i] { Some(v) } else { None };
        }
        let mut bits = 0u64;
        for r in [71, 75, 76, 89, 93] { bits = bits << 8 | self.byte(0, r) as u64 }
        for i in 0..fans.len() {
            if !wanted[i] { continue }
            let n = self.byte([0, 0, 0, 0, 5][i], [40, 41, 42, 63, 83][i]) as u32;
            let bit = |at: [u8; 5]| (bits >> at[i] & 1) as u32;
            let divide = 1u32 << (bit([5, 6, 7, 23, 15]) << 2 | bit([37, 39, 31, 9, 11]) << 1 | bit([36, 38, 30, 8, 10]));
            fans[i] = Some(if n == 0 { f32::INFINITY } else if n < 255 { 1350000.0 / (n * divide) as f32 } else { 0.0 });
        }
    }
}

// ---- Fintek ----

struct Fintek { port: Port, name: &'static str, address: u16 }

impl Fintek {
    fn byte(&self, r: u8) -> u8 {
        self.port.write(self.address + 5, r);
        self.port.read(self.address + 6)
    }
}

impl Chip for Fintek {
    fn size(&self) -> (usize, usize) { (if self.name == "F71808E" { 2 } else { 3 }, if matches!(self.name, "F71858" | "F71882") { 4 } else { 3 }) }
    fn read(&mut self, temps: &mut [Option<f32>], fans: &mut [Option<f32>], wanted: &[bool]) {
        let Some(_held) = pawnio::isa().wait(10) else { return };
        for (i, t) in temps.iter_mut().enumerate() {
            let i = i as u8;
            if self.name != "F71858" {
                *t = small(self.byte(112 + 2 * (i + 1)));
                continue;
            }
            let mode = self.byte(105) & 3;
            let (high, low) = (self.byte(112 + 2 * i) as i32, self.byte(113 + 2 * i) as i32);
            if high == 187 || high == 204 { *t = None; continue }
            let sign = match mode { 2 => (high & 0x80) << 8, 3 => (low & 1) << 15, _ => 0 };
            *t = Some(((sign | high << 7 | (low & 0xE0) >> 1) & 0xFFF0) as i16 as f32 / 128.0);
        }
        for i in 0..fans.len() {
            if !wanted[i] { continue }
            let r = [160, 176, 192, 208][i];
            let n = (self.byte(r) as u32) << 8 | self.byte(r + 1) as u32;
            fans[i] = if n > 0 { Some(if n < 4095 { 1500000.0 / n as f32 } else { 0.0 }) } else { None };
        }
    }
}

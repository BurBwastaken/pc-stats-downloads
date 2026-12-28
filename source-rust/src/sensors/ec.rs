//! The embedded controller, which holds extra readings on some ASUS boards. MPL 2.0, see mod.rs.
use super::pawnio::{self, PawnIo};
use super::*;

struct Source { size: usize, factor: f32, offset: f32, blank: i32, little: bool, signed: bool, register: u16, id: Option<usize> }

pub struct Embedded { hw: Hw, io: PawnIo, sources: Vec<Source>, failures: u32 }

impl Embedded {
    pub fn new(list: &str) -> Embedded {
        let mut hw = Hw::new("Embedded Controller", HwType::EmbeddedController);
        let mut rows: Vec<Vec<&str>> = list.split('|').map(|r| r.splitn(8, ',').collect::<Vec<_>>()).filter(|r| r.len() == 8).collect();
        rows.sort_by_key(|r| r[1].parse().unwrap_or(0u16));
        let mut sources = vec![];
        for r in rows {
            let kind = match r[0] { "Temperature" => Kind::Temperature, "Fan" => Kind::Fan, _ => continue };
            sources.push(Source { register: r[1].parse().unwrap_or(0), size: r[2].parse().unwrap_or(1), factor: r[3].parse().unwrap_or(1.0), offset: r[4].parse().unwrap_or(0.0),
                blank: r[5].parse().unwrap_or(i32::MAX), little: r[6] == "1", signed: kind == Kind::Temperature, id: Some(hw.add(r[7], kind)) });
        }
        Embedded { hw, io: PawnIo::load(include_bytes!("../data/LpcACPIEC.bin")), sources, failures: 0 }
    }

    fn status(&self) -> u8 { self.io.one("ioctl_pio_read", &[102]) as u8 }
    fn send(&self, port: i64, v: u8) { self.io.run("ioctl_pio_write", &[port, v as i64], &mut []); }

    fn free(&self) -> bool {
        for _ in 0..50 {
            if self.status() & 2 == 0 { return true }
            pawnio::sleep(1);
        }
        false
    }

    fn answered(&mut self) -> bool {
        if self.failures > 20 { return true }
        for i in 0..55 {
            let s = self.status();
            if if i < 5 { s & 1 != 0 } else { s & 2 == 0 } {
                self.failures = 0;
                return true;
            }
            pawnio::sleep(1);
        }
        self.failures += 1;
        false
    }

    fn byte(&mut self, r: u8) -> u8 {
        for _ in 0..5 {
            if !self.free() { continue }
            self.send(102, 128);
            if !self.free() { continue }
            self.send(98, r);
            if self.free() && self.answered() { return self.io.one("ioctl_pio_read", &[98]) as u8 }
        }
        0
    }

    fn put(&mut self, r: u8, v: u8) {
        for _ in 0..5 {
            if !self.free() { continue }
            self.send(102, 129);
            if !self.free() { continue }
            self.send(98, r);
            if !self.free() { continue }
            self.send(98, v);
            return;
        }
    }

    fn bank(&mut self, bank: u8) -> u8 {
        let before = self.byte(255);
        self.put(255, bank);
        before
    }
}

impl Device for Embedded {
    fn hw(&self) -> &Hw { &self.hw }
    fn update(&mut self) {
        if !self.io.loaded() { return }
        let Some(_held) = pawnio::embedded().wait(10) else { return };
        self.failures = 0;
        let mut bank = 0;
        let first = self.bank(0);
        for i in 0..self.sources.len() {
            let mut bytes = [0u8; 2];
            for n in 0..self.sources[i].size.min(2) {
                let r = self.sources[i].register + n as u16;
                if (r >> 8) as u8 > bank {
                    bank = (r >> 8) as u8;
                    self.bank(bank);
                }
                bytes[n] = self.byte(r as u8);
            }
            let s = &self.sources[i];
            let raw = match (s.size, s.little) {
                (1, _) => if s.signed { bytes[0] as i8 as i32 } else { bytes[0] as i32 },
                (_, false) => i16::from_be_bytes(bytes) as i32,
                (_, true) => i16::from_le_bytes(bytes) as i32,
            };
            let value = if raw == s.blank { None } else { Some(raw as f32 * s.factor + s.offset) };
            if let Some(id) = s.id { self.hw.set(id, value) }
        }
        self.bank(first);
    }
}

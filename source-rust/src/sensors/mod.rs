//! Reads the hardware. Ported from LibreHardwareMonitor 0.9.6 (https://github.com/LibreHardwareMonitor/LibreHardwareMonitor).
//! This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
//! If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//! That covers every file in this folder.

/// A function from a library, or None when the library doesn't have it.
#[macro_export]
macro_rules! import {
    ($module:expr, $name:expr, fn($($arg:ty),*) -> $ret:ty) => {
        $crate::sensors::method($module, $name).map(|f| unsafe { std::mem::transmute::<_, unsafe extern "C" fn($($arg),*) -> $ret>(f) })
    };
}

pub mod amdgpu;
pub mod board;
pub mod chips;
pub mod cpu;
pub mod d3d;
pub mod ec;
pub mod intelgpu;
pub mod memory;
pub mod nuvoton_tables;
pub mod nvidia;
pub mod pawnio;
pub mod storage;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Temperature, Load, Fan, Clock, Power, Data }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HwType { Cpu, Memory, GpuNvidia, GpuAmd, GpuIntel, SuperIO, EmbeddedController, Storage }

impl HwType {
    pub fn is_gpu(self) -> bool { matches!(self, HwType::GpuNvidia | HwType::GpuAmd | HwType::GpuIntel) }
}

pub struct Sensor { pub name: String, pub kind: Kind, pub value: Option<f32> }

/// One piece of hardware. `shown` holds the sensors to list, in the order they were turned on.
pub struct Hw { pub name: String, pub ty: HwType, pub sensors: Vec<Sensor>, pub shown: Vec<usize> }

impl Hw {
    pub fn new(name: &str, ty: HwType) -> Hw { Hw { name: name.to_string(), ty, sensors: Vec::new(), shown: Vec::new() } }

    /// Creates a sensor without showing it yet.
    pub fn make(&mut self, name: impl Into<String>, kind: Kind) -> usize {
        self.sensors.push(Sensor { name: name.into(), kind, value: None });
        self.sensors.len() - 1
    }

    /// Creates a sensor and shows it.
    pub fn add(&mut self, name: impl Into<String>, kind: Kind) -> usize {
        let i = self.make(name, kind);
        self.shown.push(i);
        i
    }

    pub fn show(&mut self, i: usize) { if !self.shown.contains(&i) { self.shown.push(i) } }
    pub fn set(&mut self, i: usize, value: Option<f32>) { self.sensors[i].value = value }
    pub fn put(&mut self, i: usize, value: f32) { self.sensors[i].value = Some(value); self.show(i) }
    pub fn get(&self, i: usize) -> Option<f32> { self.sensors[i].value }
}

pub trait Device {
    fn hw(&self) -> &Hw;
    fn update(&mut self);
}

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }
pub fn from_wide(s: &[u16]) -> String { String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]) }
pub fn from_ascii(s: &[u8]) -> String { s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())].iter().map(|c| *c as char).collect() }
pub fn has(text: &str, part: &str) -> bool { text.to_ascii_lowercase().contains(&part.to_ascii_lowercase()) }

/// A function from a library that may not be there.
pub fn library(name: &str) -> isize {
    unsafe { windows_sys::Win32::System::LibraryLoader::LoadLibraryW(wide(name).as_ptr()) as isize }
}
pub fn method(module: isize, name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    if module == 0 { return None }
    let name: Vec<u8> = name.bytes().chain(std::iter::once(0)).collect();
    unsafe { windows_sys::Win32::System::LibraryLoader::GetProcAddress(module as _, name.as_ptr()) }
}
pub fn registry(path: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::*;
    let mut buffer = [0u16; 1024];
    let mut size = 2048u32;
    let ok = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(path).as_ptr(), wide(value).as_ptr(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND | RRF_SUBKEY_WOW6464KEY,
        std::ptr::null_mut(), buffer.as_mut_ptr() as _, &mut size) };
    if ok == 0 { Some(from_wide(&buffer)) } else { None }
}

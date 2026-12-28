//! Graphics engine use as Windows counts it (3D, copy, video and so on). MPL 2.0, see mod.rs.
use super::*;
use std::time::Instant;
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;

const DISPLAY: GUID = GUID { data1: 0x1CA05180, data2: 0xA699, data3: 0x450A, data4: [0x9A, 0x0C, 0xDE, 0x4F, 0xBE, 0x3D, 0xDD, 0x89] };

#[repr(C)]
struct Open { name: *const u16, adapter: u32, luid: [u32; 2] }
#[repr(C)]
struct Query { adapter: u32, kind: u32, data: *mut u8, size: u32 }
#[repr(C, align(8))]
struct Statistics([u8; 808]);

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTOpenAdapterFromDeviceName(x: *mut Open) -> i32;
    fn D3DKMTQueryAdapterInfo(x: *mut Query) -> i32;
    fn D3DKMTQueryStatistics(x: *mut Statistics) -> i32;
    fn D3DKMTCloseAdapter(x: *const u32) -> i32;
}

/// The graphics devices Windows has, as device paths.
pub fn devices() -> Vec<String> {
    unsafe {
        let mut n = 0;
        if CM_Get_Device_Interface_List_SizeW(&mut n, &DISPLAY, std::ptr::null(), 0) != 0 || n < 2 { return Vec::new() }
        let mut buffer = vec![0u16; n as usize];
        if CM_Get_Device_Interface_ListW(&DISPLAY, std::ptr::null(), buffer.as_mut_ptr(), n, 0) != 0 { return Vec::new() }
        buffer.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

/// Turns a device path into the name the registry uses.
pub fn actual(device: &str) -> String {
    let mut d = device.strip_prefix("\\\\?\\").unwrap_or(device);
    if d.ends_with('}') { if let Some(i) = d.rfind('{') { if i > 0 { d = &d[..i - 1] } } }
    d.replace('#', "\\")
}

fn pack(b: &[u8], at: usize) -> u32 { u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) }
fn long(b: &[u8], at: usize) -> u64 { u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) }

pub struct Adapter { path: Vec<u16>, handle: u32, luid: [u32; 2], pub integrated: bool, segments: u32, nodes: u32 }

impl Adapter {
    pub fn open(device: &str) -> Option<Adapter> {
        let mut a = Adapter { path: wide(device), handle: 0, luid: [0; 2], integrated: false, segments: 0, nodes: 0 };
        if !a.connect() { return None }
        let kind = a.info::<4>(15, [0; 4])?;
        if kind[0] & 4 != 0 { return None }
        a.integrated = kind[0] & 0x20 != 0;
        let s = a.statistics(0, 0)?;
        a.segments = pack(&s, 0).min(64);
        a.nodes = pack(&s, 4).min(256);
        Some(a)
    }

    fn connect(&mut self) -> bool {
        self.close();
        let mut o = Open { name: self.path.as_ptr(), adapter: 0, luid: [0; 2] };
        if unsafe { D3DKMTOpenAdapterFromDeviceName(&mut o) } != 0 { return false }
        self.handle = o.adapter;
        self.luid = o.luid;
        true
    }

    fn close(&mut self) {
        if self.handle != 0 { unsafe { D3DKMTCloseAdapter(&self.handle); } self.handle = 0 }
    }

    fn info<const N: usize>(&self, kind: u32, mut data: [u8; N]) -> Option<[u8; N]> {
        let mut q = Query { adapter: self.handle, kind, data: data.as_mut_ptr(), size: N as u32 };
        if unsafe { D3DKMTQueryAdapterInfo(&mut q) } == 0 { Some(data) } else { None }
    }

    fn statistics(&self, kind: u32, index: u32) -> Option<Box<[u8]>> {
        let mut s = Statistics([0; 808]);
        s.0[0..4].copy_from_slice(&kind.to_le_bytes());
        s.0[4..8].copy_from_slice(&self.luid[0].to_le_bytes());
        s.0[8..12].copy_from_slice(&self.luid[1].to_le_bytes());
        s.0[800..804].copy_from_slice(&index.to_le_bytes());
        if unsafe { D3DKMTQueryStatistics(&mut s) } == 0 { Some(s.0[24..200].into()) } else { None }
    }

    fn node_name(&self, node: u32) -> String {
        let mut data = [0u8; 78];
        data[..4].copy_from_slice(&node.to_le_bytes());
        let Some(d) = self.info(25, data) else { return "D3D Unknown".into() };
        let name = match pack(&d, 4) {
            0 => {
                let text: Vec<u16> = d[8..72].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let text = from_wide(&text);
                let text = if text.is_empty() { "Other".to_string() } else { text };
                text.replace("JPEG_Decode_", "JPEG Decode ").replace("OFA_", "Optical Flow Accelerator ")
            }
            1 => "3D".into(),
            2 => "Video Decode".into(),
            3 => "Video Encode".into(),
            4 => "Video Processing".into(),
            5 => "Scene Assembly".into(),
            6 => "Copy".into(),
            7 => "Overlay".into(),
            8 => "Crypto".into(),
            _ => "Unknown".into(),
        };
        format!("D3D {name}")
    }

    /// Memory on the card itself: (size, used).
    pub fn memory(&self) -> Option<(u64, u64)> {
        let total = long(&self.info(3, [0u8; 24])?, 0);
        let mut used = 0;
        for i in 0..self.segments {
            let s = self.statistics(3, i)?;
            if pack(&s, 40) != 1 { used += long(&s, 16) }
        }
        Some((total, used))
    }

}

impl Drop for Adapter { fn drop(&mut self) { self.close() } }

/// The use of every engine on one graphics card.
pub struct Nodes { pub adapter: Adapter, sensors: Vec<usize>, running: Vec<u64>, at: Vec<Instant> }

impl Nodes {
    pub fn new(adapter: Adapter, hw: &mut Hw) -> Nodes {
        let mut names: Vec<(String, u32)> = (0..adapter.nodes).map(|i| (adapter.node_name(i), i)).collect();
        names.sort();
        let mut sensors = vec![0; names.len()];
        for (name, i) in names { sensors[i as usize] = hw.make(name, Kind::Load) }
        let running = (0..adapter.nodes).map(|i| adapter.statistics(5, i).map(|s| long(&s, 0)).unwrap_or(0)).collect();
        Nodes { at: vec![Instant::now(); sensors.len()], adapter, sensors, running }
    }

    pub fn update(&mut self, hw: &mut Hw) {
        for i in 0..self.sensors.len() {
            let Some(s) = self.adapter.statistics(5, i as u32) else {
                // The driver restarted or was updated, so open the card again.
                self.adapter.connect();
                return;
            };
            let (now, running) = (Instant::now(), long(&s, 0));
            let gone = (now - self.at[i]).as_nanos() as f64 / 100.0;
            if gone < 10_000.0 { continue }
            hw.put(self.sensors[i], (100.0 * running.saturating_sub(self.running[i]) as f64 / gone).min(100.0) as f32);
            self.running[i] = running;
            self.at[i] = now;
        }
    }
}

//! Talks to the PawnIO driver, which reads processor and motherboard sensors. MPL 2.0, see mod.rs.

use super::wide;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Threading::*;

pub struct PawnIo(HANDLE);

impl PawnIo {
    /// Without the driver this still returns something, and every read gives zeros.
    pub fn load(module: &[u8]) -> PawnIo {
        unsafe {
            let h = CreateFileW(wide("\\\\?\\GLOBALROOT\\Device\\PawnIO").as_ptr(), 3, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, null_mut());
            if h == INVALID_HANDLE_VALUE { return PawnIo(null_mut()) }
            let mut got = 0;
            if DeviceIoControl(h, 2712805508, module.as_ptr() as _, module.len() as u32, null_mut(), 0, &mut got, null_mut()) == 0 {
                CloseHandle(h);
                return PawnIo(null_mut());
            }
            PawnIo(h)
        }
    }

    pub fn loaded(&self) -> bool { !self.0.is_null() }

    pub fn run(&self, name: &str, input: &[i64], out: &mut [i64]) -> bool {
        if self.0.is_null() { return false }
        let mut buffer = [0i64; 8];
        let bytes = unsafe { std::slice::from_raw_parts_mut(buffer.as_mut_ptr() as *mut u8, 32) };
        let n = name.len().min(31);
        bytes[..n].copy_from_slice(&name.as_bytes()[..n]);
        buffer[4..4 + input.len()].copy_from_slice(input);
        let mut got = 0;
        unsafe { DeviceIoControl(self.0, 2712805636, buffer.as_ptr() as _, (32 + input.len() * 8) as u32, out.as_mut_ptr() as _, (out.len() * 8) as u32, &mut got, null_mut()) != 0 }
    }

    pub fn one(&self, name: &str, input: &[i64]) -> i64 {
        let mut out = [0i64];
        self.run(name, input, &mut out);
        out[0]
    }

    pub fn msr(&self, index: u32) -> u64 { self.one("ioctl_read_msr", &[index as i64]) as u64 }
}

impl Drop for PawnIo {
    fn drop(&mut self) { if !self.0.is_null() { unsafe { CloseHandle(self.0); } } }
}

/// Locks shared with other sensor apps, so two of them never talk to the same chip at once.
pub struct Bus(HANDLE);
pub struct Held(HANDLE);
unsafe impl Send for Bus {}
unsafe impl Sync for Bus {}

impl Bus {
    fn open(name: &str) -> Bus {
        use windows_sys::Win32::Security::*;
        unsafe {
            // Everyone may use the lock, as the other sensor apps do.
            let mut descriptor: SECURITY_DESCRIPTOR = std::mem::zeroed();
            InitializeSecurityDescriptor(&mut descriptor as *mut _ as _, 1);
            SetSecurityDescriptorDacl(&mut descriptor as *mut _ as _, 1, null(), 0);
            let attributes = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: &mut descriptor as *mut _ as _, bInheritHandle: 0 };
            let name = wide(name);
            let mut h = CreateMutexW(&attributes, 0, name.as_ptr());
            if h.is_null() { h = OpenMutexW(0x0010_0000 | 1, 0, name.as_ptr()) }
            Bus(h)
        }
    }

    pub fn wait(&self, ms: u32) -> Option<Held> {
        if self.0.is_null() { return Some(Held(null_mut())) }
        match unsafe { WaitForSingleObject(self.0, ms) } { WAIT_OBJECT_0 | WAIT_ABANDONED => Some(Held(self.0)), _ => None }
    }
}

impl Drop for Held {
    fn drop(&mut self) { if !self.0.is_null() { unsafe { ReleaseMutex(self.0); } } }
}

pub fn isa() -> &'static Bus { static B: OnceLock<Bus> = OnceLock::new(); B.get_or_init(|| Bus::open("Global\\Access_ISABUS.HTP.Method")) }
pub fn pci() -> &'static Bus { static B: OnceLock<Bus> = OnceLock::new(); B.get_or_init(|| Bus::open("Global\\Access_PCI")) }
pub fn embedded() -> &'static Bus { static B: OnceLock<Bus> = OnceLock::new(); B.get_or_init(|| Bus::open("Global\\Access_EC")) }

pub fn sleep(ms: u32) { unsafe { Sleep(ms) } }

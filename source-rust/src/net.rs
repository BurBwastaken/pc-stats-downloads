//! Getting files from the download page. Uses the web client built into Windows.
use crate::sensors::wide;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Networking::WinHttp::*;

const HOST: &str = "raw.githubusercontent.com";
const FOLDER: &str = "/BurBwastaken/pc-stats-downloads/main/";

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle { fn drop(&mut self) { if !self.0.is_null() { unsafe { WinHttpCloseHandle(self.0); } } } }

pub fn get(file: &str) -> Result<Vec<u8>, String> {
    let fail = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    let fresh = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    unsafe {
        let mut session = Handle(WinHttpOpen(wide("PCStats").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0));
        if session.0.is_null() { session = Handle(WinHttpOpen(wide("PCStats").as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0)) }
        if session.0.is_null() { return Err(fail("open")) }
        // Older versions of Windows have to be told to use the current kind of secure connection.
        let secure: u32 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
        WinHttpSetOption(session.0, WINHTTP_OPTION_SECURE_PROTOCOLS, &secure as *const u32 as _, 4);
        let site = Handle(WinHttpConnect(session.0, wide(HOST).as_ptr(), 443, 0));
        if site.0.is_null() { return Err(fail("connect")) }
        let request = Handle(WinHttpOpenRequest(site.0, wide("GET").as_ptr(), wide(&format!("{FOLDER}{file}?t={fresh}")).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE));
        if request.0.is_null() || WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 { return Err(fail("request")) }
        let (mut code, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), &mut code as *mut u32 as _, &mut size, null_mut());
        if code != 200 { return Err(format!("the page answered {code}")) }
        // How much should come, so a download that was cut off is never mistaken for a whole one.
        let (mut whole, mut size) = (0u32, 4u32);
        let told = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER, null(), &mut whole as *mut u32 as _, &mut size, null_mut()) != 0;
        let mut all = Vec::new();
        let mut part = vec![0u8; 32768];
        loop {
            let mut n = 0;
            if WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut n) == 0 { return Err(fail("read")) }
            if n == 0 { return if told && all.len() != whole as usize { Err(format!("only {} of {whole} bytes came", all.len())) } else { Ok(all) } }
            all.extend_from_slice(&part[..n as usize]);
        }
    }
}

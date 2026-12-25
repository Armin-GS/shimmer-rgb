//! Small web requests to a device on the local network, through Windows' own client: JSON in and
//! out, no proxy, no redirects followed, and every wait bounded.

use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Networking::WinHttp::*;

/// Largest answer read.
const MOST: usize = 1 << 20;

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> io::Result<Self> {
        match h.is_null() {
            true => Err(io::Error::last_os_error()),
            false => Ok(Self(h)),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle WinHTTP gave, closed once
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// A device's web address; requests reuse one connection while the device keeps it open.
pub struct Http {
    // closed before the session it belongs to
    connection: Handle,
    _session: Handle,
    secure: bool,
}

// SAFETY: WinHTTP handles may be used from any thread, and each is used by one at a time here
unsafe impl Send for Http {}

fn done(ok: i32) -> io::Result<()> {
    match ok {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

impl Http {
    /// `secure` speaks HTTPS and takes the device's own certificate, as bridges sign theirs.
    pub fn new(host: &str, port: u16, secure: bool) -> io::Result<Self> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // SAFETY: NUL-terminated strings that outlive the calls
        unsafe {
            let session = Handle::new(WinHttpOpen(
                wide("Shimmer RGB").as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                null(),
                null(),
                0,
            ))?;
            done(WinHttpSetTimeouts(session.0, 2000, 2000, 2000, 3000))?;
            let connection = Handle::new(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
            Ok(Self {
                connection,
                _session: session,
                secure,
            })
        }
    }

    /// The status and body of the answer to `method` on `path` with the JSON `body` (empty: none).
    pub fn ask(&self, method: &str, path: &str, body: &str) -> io::Result<(u32, Vec<u8>)> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // SAFETY: strings, buffers and numbers outlive each call, and reads stay within `chunk`
        unsafe {
            let request = Handle::new(WinHttpOpenRequest(
                self.connection.0,
                wide(method).as_ptr(),
                wide(path).as_ptr(),
                null(),
                null(),
                null(),
                if self.secure { WINHTTP_FLAG_SECURE } else { 0 },
            ))?;
            let set = |option, v: u32| {
                done(WinHttpSetOption(
                    request.0,
                    option,
                    (&raw const v).cast(),
                    4,
                ))
            };
            set(
                WINHTTP_OPTION_REDIRECT_POLICY,
                WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
            )?;
            if self.secure {
                // shortcut: any certificate is taken, as these devices sign their own; remember
                // each device's at pairing if the keys ever guard more than its lights
                set(
                    WINHTTP_OPTION_SECURITY_FLAGS,
                    SECURITY_FLAG_IGNORE_UNKNOWN_CA
                        | SECURITY_FLAG_IGNORE_CERT_CN_INVALID
                        | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID
                        | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE,
                )?;
            }
            let n = body.len() as u32;
            let (head, data) = match body {
                "" => (null(), null()),
                b => (
                    windows_sys::core::w!("Content-Type: application/json"),
                    b.as_ptr().cast::<c_void>(),
                ),
            };
            let head_len = if head.is_null() { 0 } else { u32::MAX };
            done(WinHttpSendRequest(request.0, head, head_len, data, n, n, 0))?;
            done(WinHttpReceiveResponse(request.0, null_mut()))?;
            let (mut status, mut four) = (0u32, 4u32);
            done(WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut four,
                null_mut(),
            ))?;
            let (mut out, mut chunk) = (Vec::new(), [0u8; 4096]);
            loop {
                let mut got = 0;
                let room = chunk.len() as u32;
                done(WinHttpReadData(
                    request.0,
                    chunk.as_mut_ptr().cast(),
                    room,
                    &mut got,
                ))?;
                if got == 0 || out.len() + got as usize > MOST {
                    return Ok((status, out));
                }
                out.extend_from_slice(&chunk[..got as usize]);
            }
        }
    }
}

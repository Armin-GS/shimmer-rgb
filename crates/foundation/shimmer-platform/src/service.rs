//! Administrator rights: whether this process has them, running a program with them after the
//! user agrees, the memory modules the firmware lists, and the security of the background
//! program's pipes.

use std::io;
use std::path::Path;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Runs `exe` with `args` with administrator rights (Windows asks the user first) and waits for
/// it; an error when the user said no or it failed.
pub fn run_elevated(exe: &Path, args: &str) -> io::Result<()> {
    #[cfg(feature = "sim")]
    {
        crate::sim::record("elevated.log", &format!("{} {args}", exe.display()));
        return Ok(());
    }
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        UI::WindowsAndMessaging::SW_HIDE,
    };
    let (verb, file, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(args));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;
    // SAFETY: the strings outlive the call; the returned process handle is closed below
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut code = 1;
    // SAFETY: hProcess is a process handle owned here
    unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
    }
    match code {
        0 => Ok(()),
        c => Err(io::Error::other(format!("exit code {c}"))),
    }
}

/// SMBIOS memory type of DDR4 and DDR5 modules.
pub const DDR4: u8 = 0x1A;
pub const DDR5: u8 = 0x22;

/// What the firmware's SMBIOS table lists: the memory modules (type 17, empty slots left out)
/// with their memory type and part number, the memory slots (every type 17 structure), and the
/// motherboard's product name (type 2) and the system's (type 1).
#[derive(Debug, Default, PartialEq)]
pub struct Firmware {
    pub memory: Vec<(u8, String)>,
    pub slots: usize,
    pub board: String,
    /// The system's product name (a laptop's model).
    pub product: String,
}

/// Reads the firmware's SMBIOS table.
pub fn firmware() -> io::Result<Firmware> {
    #[cfg(feature = "sim")]
    return Ok(Firmware {
        board: crate::sim::text("board"),
        product: crate::sim::text("product"),
        ..Firmware::default()
    });
    use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    // SAFETY: a null buffer asks for the size
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buf = vec![0u8; size as usize];
    // SAFETY: `buf` holds `size` bytes
    if unsafe { GetSystemFirmwareTable(RSMB, 0, buf.as_mut_ptr().cast(), size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // 8-byte header, then the structure table
    Ok(firmware_in(buf.get(8..).unwrap_or_default()))
}

/// The populated type 17 structures and the type 2 product name of an SMBIOS table.
fn firmware_in(mut table: &[u8]) -> Firmware {
    let mut out = Firmware::default();
    while table.len() >= 4 {
        let (kind, len) = (table[0], usize::from(table[1]));
        if len < 4 || table.len() < len {
            break;
        }
        // the strings after the formatted part end with two zero bytes
        let strings_end = table[len..]
            .windows(2)
            .position(|w| w == [0, 0])
            .map_or(table.len(), |p| len + p + 2);
        let strings: Vec<&[u8]> = table[len..strings_end].split(|&b| b == 0).collect();
        let text = |i: u8| {
            (i > 0)
                .then(|| strings.get(usize::from(i) - 1))
                .flatten()
                .map(|s| String::from_utf8_lossy(s).trim().to_string())
                .unwrap_or_default()
        };
        if kind == 17 && len > 0x1A {
            out.slots += 1;
            let size = u16::from_le_bytes([table[0x0C], table[0x0D]]);
            if size != 0 {
                out.memory.push((table[0x12], text(table[0x1A])));
            }
        }
        if kind == 1 && len > 0x05 {
            out.product = text(table[0x05]);
        }
        if kind == 2 && len > 0x05 {
            out.board = text(table[0x05]);
        }
        if kind == 127 {
            break;
        }
        table = &table[strings_end..];
    }
    out
}

/// Whether this process runs with administrator rights (elevated).
pub fn is_elevated() -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut token = std::ptr::null_mut();
    let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut len = 0;
    // SAFETY: the token handle is closed below; `e` is the size given
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut e).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        CloseHandle(token);
        ok != 0 && e.TokenIsElevated != 0
    }
}

/// Runs `f` with this thread's file access checked as the signed-in user's without administrator
/// rights, when the process runs elevated: a link or junction planted in a folder the user can
/// write (the settings folder, a game's folder) then reaches only what the user could reach
/// anyway. Not elevated, `f` runs as it is; elevated without such a token, nothing runs.
pub fn as_user<T>(f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    use windows_sys::Win32::{Security::RevertToSelf, System::Threading::SetThreadToken};
    struct Revert;
    impl Drop for Revert {
        fn drop(&mut self) {
            // SAFETY: ends this thread's impersonation; harmless when there is none
            unsafe { RevertToSelf() };
        }
    }
    static TOKEN: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let token = *TOKEN.get_or_init(|| {
        if is_elevated() {
            user_token().map(|h| h as usize)
        } else {
            Some(0)
        }
    });
    match token {
        Some(0) => f(),
        None => Err(io::Error::other(
            "could not drop administrator rights for file access",
        )),
        Some(h) => {
            // SAFETY: the token lives for the whole process; a null thread means this thread
            if unsafe { SetThreadToken(std::ptr::null(), h as _) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let _revert = Revert;
            f()
        }
    }
}

/// An impersonation copy of this process's token with Administrators deny-only, no privileges
/// but traverse, and medium integrity: what the same user has without elevation.
fn user_token() -> Option<windows_sys::Win32::Foundation::HANDLE> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::*,
        System::{
            SystemServices::SE_GROUP_INTEGRITY,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };
    let sid = |kind| {
        let mut buf = vec![0u8; SECURITY_MAX_SID_SIZE as usize];
        let mut len = SECURITY_MAX_SID_SIZE;
        // SAFETY: the buffer holds the largest SID
        (unsafe {
            CreateWellKnownSid(
                kind,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        } != 0)
            .then_some(buf)
    };
    let (mut admins, mut medium) = (sid(WinBuiltinAdministratorsSid)?, sid(WinMediumLabelSid)?);
    let (mut own, mut restricted, mut imp) = (
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    );
    // SAFETY: every handle opened here is closed, except the returned one; the SIDs outlive the calls
    unsafe {
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
            &mut own,
        ) == 0
        {
            return None;
        }
        let deny = SID_AND_ATTRIBUTES {
            Sid: admins.as_mut_ptr().cast(),
            Attributes: 0,
        };
        let ok = CreateRestrictedToken(
            own,
            DISABLE_MAX_PRIVILEGE,
            1,
            &deny,
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            &mut restricted,
        ) != 0
            && DuplicateTokenEx(
                restricted,
                TOKEN_IMPERSONATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
                std::ptr::null(),
                SecurityImpersonation,
                TokenImpersonation,
                &mut imp,
            ) != 0;
        CloseHandle(own);
        if !restricted.is_null() {
            CloseHandle(restricted);
        }
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: medium.as_mut_ptr().cast(),
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        if ok
            && SetTokenInformation(
                imp,
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of::<TOKEN_MANDATORY_LABEL>() as u32 + medium.len() as u32,
            ) != 0
        {
            return Some(imp);
        }
        if !imp.is_null() {
            CloseHandle(imp);
        }
        None
    }
}

/// The signed-in user's SID as text (`S-1-5-21-...`), from this process's token.
fn user_sid() -> io::Result<String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::{Authorization::ConvertSidToStringSidW, *},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut token = std::ptr::null_mut();
    let mut buf = [0u64; 64]; // TOKEN_USER and its SID, aligned
    let mut len = 0;
    let mut text = std::ptr::null_mut();
    // SAFETY: the buffer is the size given; the token and string are freed below
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut len,
        );
        CloseHandle(token);
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Ok(sid)
    }
}

/// A security descriptor that lets only SYSTEM, administrators and the signed-in user open the
/// background program's pipes, whether it runs elevated or not (an elevated token's default
/// would shut the user's own window out). Freed with `LocalFree`.
pub(crate) fn pipe_security() -> io::Result<windows_sys::Win32::Security::PSECURITY_DESCRIPTOR> {
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    let sddl = wide(&format!(
        "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;{})",
        user_sid()?
    ));
    let mut sd = std::ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated; the caller frees `sd`
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(sd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_written_with_the_restricted_token_and_the_thread_reverts() {
        use windows_sys::Win32::{
            Security::RevertToSelf,
            System::Threading::{GetCurrentThread, OpenThreadToken, SetThreadToken},
        };
        let token = user_token().expect("restricted token");
        let path = std::env::temp_dir().join(format!("shimmer-as-user-{}.txt", std::process::id()));
        // SAFETY: the thread token is set and reverted here; a thread token handle is closed
        unsafe {
            assert_ne!(SetThreadToken(std::ptr::null(), token), 0);
            std::fs::write(&path, "ok").unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "ok");
            RevertToSelf();
            let mut t = std::ptr::null_mut();
            assert_eq!(
                OpenThreadToken(
                    GetCurrentThread(),
                    windows_sys::Win32::Security::TOKEN_QUERY,
                    1,
                    &mut t
                ),
                0,
                "still impersonating"
            );
        }
        assert_eq!(as_user(|| std::fs::read_to_string(&path)).unwrap(), "ok");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn memory_and_board_come_from_types_17_and_2() {
        let mut t17 = vec![0u8; 0x1C];
        (t17[0], t17[1]) = (17, 0x1C);
        t17[0x0C] = 0x00;
        t17[0x0D] = 0x40; // 16 GB
        t17[0x12] = DDR4;
        t17[0x1A] = 2;
        let mut table = vec![0, 4, 0, 0, 0, 0]; // type 0, no strings
        table.extend([2, 8, 0, 0, 1, 2, 0, 0]);
        table.extend(b"Micro-Star International Co., Ltd.\0MAG Z790 TOMAHAWK WIFI (MS-7D91)\0\0");
        table.extend(&t17);
        table.extend(b"Maker\0CMW16GX4M2C3200C16  \0\0");
        let mut empty = t17.clone();
        (empty[0x0C], empty[0x0D]) = (0, 0);
        table.extend(&empty);
        table.extend(b"\0\0");
        table.extend([127, 4, 0, 0, 0, 0]);
        let f = firmware_in(&table);
        assert_eq!(f.memory, [(DDR4, "CMW16GX4M2C3200C16".into())]);
        assert_eq!(f.slots, 2);
        assert_eq!(f.board, "MAG Z790 TOMAHAWK WIFI (MS-7D91)");
    }
}

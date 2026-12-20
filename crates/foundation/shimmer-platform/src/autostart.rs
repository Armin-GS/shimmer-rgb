//! Start at login: a Task Scheduler task with a logon trigger for the current user only, run with
//! administrator rights (needed for RAM lighting over the SMBus) so Windows asks only when the task
//! is made or removed; the window starts the program through it too. A logon task is not held
//! back by Windows' delay for startup apps.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The file that stands for logon task `name` in a simulation.
#[cfg(feature = "sim")]
fn sim_task(name: &str) -> std::path::PathBuf {
    crate::sim::dir().join(format!("{name}.task"))
}

fn schtasks(args: &[&str]) -> io::Result<Output> {
    Command::new("schtasks")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

fn checked(out: Output) -> io::Result<()> {
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

/// Whether the logon task `name` exists and starts the program with administrator rights (an older
/// task without them counts as none).
pub fn starts_at_login(name: &str) -> io::Result<bool> {
    #[cfg(feature = "sim")]
    return Ok(sim_task(name).exists());
    let out = schtasks(&["/Query", "/TN", name, "/XML"])?;
    Ok(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("HighestAvailable"))
}

/// Whether the logon task `name` starts `exe` with administrator rights.
pub fn login_task_runs(name: &str, exe: &Path) -> bool {
    #[cfg(feature = "sim")]
    return false;
    schtasks(&["/Query", "/TN", name, "/XML"]).is_ok_and(|out| {
        let xml = String::from_utf8_lossy(&out.stdout);
        out.status.success()
            && xml.contains("HighestAvailable")
            && xml.contains(&escape(&exe.to_string_lossy()))
    })
}

/// Starts the logon task `name` now: the program runs with the task's rights, without asking.
pub fn run_login_task(name: &str) -> io::Result<()> {
    #[cfg(feature = "sim")]
    return Err(io::Error::other("simulated"));
    checked(schtasks(&["/Run", "/TN", name])?)
}

/// Runs `schtasks` with administrator rights (Windows asks the user once); a failure carries
/// what schtasks said. It comes back through a file this process made and holds read only while
/// letting others write: cmd can fill it, but nothing can delete it or swap it for a link.
fn schtasks_elevated(args: &str) -> io::Result<()> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    let path =
        std::env::temp_dir().join(format!("shimmer-rgb-schtasks-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let mut said = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&path)?;
    let cmd =
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()))
            .join("System32\\cmd.exe");
    let result = crate::run_elevated(
        &cmd,
        &format!(
            "/d /c \"schtasks.exe {args} > \"{}\" 2>&1\"",
            path.display()
        ),
    );
    let mut text = Vec::new();
    let _ = said.read_to_end(&mut text);
    drop(said);
    let _ = std::fs::remove_file(&path);
    let text = String::from_utf8_lossy(&text).trim().to_string();
    result.map_err(|e| {
        if text.is_empty() {
            e
        } else {
            io::Error::other(text)
        }
    })
}

/// Writes `bytes` to the new file `path` and opens it again read only, sharing reading alone:
/// Task Scheduler can read it, while nothing can change, rename or delete it until the handle
/// closes. What it holds is checked against `bytes`, in case it was swapped in between.
fn held_for_reading(path: &Path, bytes: &[u8]) -> io::Result<std::fs::File> {
    use std::io::{Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(bytes)?;
    let mut held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ)
        .open(path)?;
    let mut back = Vec::new();
    held.read_to_end(&mut back)?;
    if back != bytes {
        return Err(io::Error::other(
            "The task file changed before Task Scheduler read it",
        ));
    }
    Ok(held)
}

/// Creates (or replaces) the logon task `name` that starts `exe` with administrator rights, or
/// removes it; either way Windows asks the user once.
pub fn set_start_at_login(name: &str, exe: &Path, on: bool) -> io::Result<()> {
    #[cfg(feature = "sim")]
    return match on {
        true => std::fs::write(sim_task(name), exe.to_string_lossy().as_bytes()),
        false => std::fs::remove_file(sim_task(name))
            .or_else(|e| (e.kind() == io::ErrorKind::NotFound).then_some(()).ok_or(e)),
    };
    if !on {
        let exists = schtasks(&["/Query", "/TN", name])?.status.success();
        return if exists {
            schtasks_elevated(&format!("/Delete /TN \"{name}\" /F"))
        } else {
            Ok(())
        };
    }
    let user = format!(
        "{}\\{}",
        std::env::var("USERDOMAIN").unwrap_or_default(),
        std::env::var("USERNAME").map_err(io::Error::other)?
    );
    let xml = task_xml(&user, &exe.to_string_lossy());
    // schtasks reads task XML as UTF-16 with a byte-order mark
    let bytes: Vec<u8> = std::iter::once(0xFEFF)
        .chain(xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let file = std::env::temp_dir().join(format!("shimmer-rgb-task-{}.xml", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let held = held_for_reading(&file, &bytes)?;
    let result = schtasks_elevated(&format!(
        "/Create /TN \"{name}\" /XML \"{}\" /F",
        file.display()
    ));
    drop(held);
    let _ = std::fs::remove_file(&file);
    result
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The task: logon of `user` only, with administrator rights, normal priority (Task Scheduler's default 7 is
/// below normal), no time limit, also on battery, one copy at a time.
fn task_xml(user: &str, exe: &str) -> String {
    let (user, exe) = (escape(user), escape(exe));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts the Shimmer RGB background program when you sign in.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command></Exec></Actions>
</Task>
"#
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_cmd_writes_into_the_held_output_file_comes_back() {
        use std::io::Read;
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        let path =
            std::env::temp_dir().join(format!("shimmer-said-test-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let mut said = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)
            .unwrap();
        // the same redirect the elevated run uses, without the rights
        let ok = std::process::Command::new("cmd.exe")
            .raw_arg(format!("/d /c \"echo said > \"{}\" 2>&1\"", path.display()))
            .status()
            .unwrap()
            .success();
        let mut text = String::new();
        said.read_to_string(&mut text).unwrap();
        assert!(ok);
        assert_eq!(text.trim(), "said");
        assert!(std::fs::remove_file(&path).is_err());
        drop(said);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_held_task_file_can_be_read_by_another_reader_but_not_changed() {
        use std::os::windows::fs::OpenOptionsExt;
        let path =
            std::env::temp_dir().join(format!("shimmer-held-test-{}.xml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let held = super::held_for_reading(&path, b"task").unwrap();
        // a reader that shares reading only, as Task Scheduler opens it
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ)
            .open(&path);
        assert!(reader.is_ok());
        drop(reader);
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(std::fs::remove_file(&path).is_err());
        drop(held);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn task_names_the_user_and_escapes_the_path() {
        let xml = super::task_xml(r"PC\Sam", r"C:\Tools & Apps\rgbd.exe");
        assert!(xml.contains(r"<UserId>PC\Sam</UserId></LogonTrigger>"));
        assert!(xml.contains(r"<Command>C:\Tools &amp; Apps\rgbd.exe</Command>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
    }
}

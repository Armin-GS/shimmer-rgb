//! The Windows file dialogs.

use std::ffi::OsString;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::UI::Controls::Dialogs::*;

/// Asks for a file to save (with `name` suggested) or to open, of the type `kind` (its name and
/// extension, such as `("Shimmer RGB backup", "toml")`); none when the user cancels. Blocks until the
/// dialog closes.
pub fn pick_file(save: bool, name: &str, kind: (&str, &str)) -> Option<PathBuf> {
    #[cfg(feature = "sim")]
    {
        crate::sim::record("dialogs.log", &format!("save {save} {name} {kind:?}"));
        return Some(PathBuf::from(crate::sim::text("file"))).filter(|f| !f.as_os_str().is_empty());
    }
    let mut file = [0u16; 1024];
    for (d, s) in file.iter_mut().zip(name.encode_utf16().take(1000)) {
        *d = s;
    }
    let filter: Vec<u16> = format!("{} (*.{})\0*.{}\0", kind.0, kind.1, kind.1)
        .encode_utf16()
        .chain([0])
        .collect();
    // several types come as "png;*.jpg"; the first is the one added to a bare name
    let first = kind.1.split(';').next().unwrap_or_default();
    let ext: Vec<u16> = first.encode_utf16().chain([0]).collect();
    // shortcut: no owner window, so the main window does not dim behind the dialog; pass its HWND if that matters
    // SAFETY: every pointer refers to a buffer that outlives the call; the struct is zeroed first
    let ok = unsafe {
        let mut ofn: OPENFILENAMEW = zeroed();
        ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file.as_mut_ptr();
        ofn.nMaxFile = file.len() as u32;
        ofn.lpstrDefExt = ext.as_ptr();
        ofn.Flags = OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            };
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    let len = file.iter().position(|&c| c == 0)?;
    (ok != 0 && len > 0).then(|| PathBuf::from(OsString::from_wide(&file[..len])))
}

//! Ãrea de transferÃªncia: lÃª os arquivos copiados (Ctrl+C no Explorer ou no FL) â€” o caminho
//! que funciona quando o arraste entre programas nÃ£o chega ao plugin.

#[cfg(windows)]
pub fn copied_files() -> Vec<std::path::PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    const CF_HDROP: u32 = 15;
    let mut out = Vec::new();
    unsafe {
        if OpenClipboard(Some(HWND::default())).is_err() {
            return out;
        }
        if let Ok(h) = GetClipboardData(CF_HDROP) {
            let hdrop = HDROP(h.0);
            let n = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            for i in 0..n {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let written = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                buf.truncate(written);
                out.push(PathBuf::from(OsString::from_wide(&buf)));
            }
        }
        let _ = CloseClipboard();
    }
    out
}

#[cfg(not(windows))]
pub fn copied_files() -> Vec<std::path::PathBuf> {
    Vec::new()
}


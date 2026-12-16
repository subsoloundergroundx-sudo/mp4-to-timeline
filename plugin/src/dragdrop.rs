//! Alvo de soltar OLE (IDropTarget) para arquivos de Ã¡udio vindos do Explorer ou do browser do FL.
//! Ao soltar, pega o caminho via CF_HDROP e entrega ao plugin junto com a posiÃ§Ã£o do cursor.

#![cfg(windows)]

use std::path::PathBuf;
use windows::core::{implement, Result};
use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL};
use windows::Win32::System::Ole::ReleaseStgMedium;
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

const CF_HDROP: u16 = 15;

/// Callback: (caminho do arquivo, posiÃ§Ã£o do cursor em pixels relativa Ã  janela) -> aceitou?
pub type OnFileDrop = Box<dyn Fn(PathBuf, (i32, i32)) -> bool + Send + Sync>;

#[implement(IDropTarget)]
pub struct DropTarget {
    pub hwnd: HWND,
    pub on_file: OnFileDrop,
}

/// LÃª o primeiro arquivo do objeto soltado (CF_HDROP).
fn first_file(data: &IDataObject) -> Option<PathBuf> {
    let fmt = FORMATETC {
        cfFormat: CF_HDROP,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0 as u32,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        let mut medium: STGMEDIUM = data.GetData(&fmt).ok()?;
        let hglobal = medium.u.hGlobal;
        let ptr = GlobalLock(hglobal);
        let mut out = None;
        if !ptr.is_null() {
            let hdrop = HDROP(ptr as _);
            let n = DragQueryFileW(hdrop, 0, None);
            if n > 0 {
                let len = DragQueryFileW(hdrop, 0, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let w = DragQueryFileW(hdrop, 0, Some(&mut buf)) as usize;
                buf.truncate(w);
                out = Some(PathBuf::from(String::from_utf16_lossy(&buf)));
            }
            let _ = GlobalUnlock(hglobal);
        }
        ReleaseStgMedium(&mut medium);
        out
    }
}

impl DropTarget_Impl {
    fn accepts(&self, data: Option<&IDataObject>) -> bool {
        data.and_then(first_file).map_or(false, |p| {
            p.extension().and_then(|e| e.to_str()).map_or(false, |e| {
                ["wav", "mp3", "m4a", "aac", "flac", "ogg", "aif", "aiff"].iter().any(|x| x.eq_ignore_ascii_case(e))
            })
        })
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, pdataobj: windows::core::Ref<IDataObject>, _k: MODIFIERKEYS_FLAGS, _pt: &POINTL, pdweffect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *pdweffect = if self.accepts(pdataobj.as_ref()) { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        }
        Ok(())
    }

    fn DragOver(&self, _k: MODIFIERKEYS_FLAGS, _pt: &POINTL, pdweffect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *pdweffect = DROPEFFECT_COPY;
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        Ok(())
    }

    fn Drop(&self, pdataobj: windows::core::Ref<IDataObject>, _k: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> Result<()> {
        let mut ok = false;
        if let Some(path) = pdataobj.as_ref().and_then(first_file) {
            // Coordenada de tela -> coordenada da janela (em pixels fÃ­sicos).
            let mut p = POINT { x: pt.x, y: pt.y };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut p);
            }
            ok = (self.on_file)(path, (p.x, p.y));
        }
        unsafe {
            *pdweffect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        }
        Ok(())
    }
}

/// Registra o alvo de soltar na janela. Guarde o retorno e chame `unregister` ao fechar o editor.
pub fn register(hwnd: HWND, on_file: OnFileDrop) -> Result<IDropTarget> {
    let target: IDropTarget = DropTarget { hwnd, on_file }.into();
    unsafe {
        RegisterDragDrop(hwnd, &target)?;
    }
    Ok(target)
}

pub fn unregister(hwnd: HWND) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}





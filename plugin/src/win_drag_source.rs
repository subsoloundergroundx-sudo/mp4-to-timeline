//! Minimal Windows OLE drag source for a single file path (CF_HDROP).
//! This is the Windows-only half of `drag_export.rs` — see that file for
//! why it's split out. Cannot be compiled or tested on Linux, so every API
//! call here is cross-checked against the `windows` crate 0.58 docs; it has
//! not been run through an actual Windows compiler yet (same residual risk
//! noted for the GUI/host glue in Multi Code Compress).

use anyhow::{Context, Result};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::core::implement;
use windows::Win32::Foundation::{HGLOBAL, POINT, S_FALSE, S_OK};
use windows::Win32::System::Com::{
    IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumFORMATETC_Impl, DVASPECT_CONTENT,
    FORMATETC, TYMED_HGLOBAL,
};
use windows::Win32::System::Com::{STGMEDIUM, STGMEDIUM_0};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, PeekMessageW, MSG, PM_NOREMOVE,
};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
    OleInitialize, OleUninitialize,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::DROPFILES;

#[implement(IDropSource)]
struct FileDropSource;

impl IDropSource_Impl for FileDropSource_Impl {
    fn QueryContinueDrag(&self, escape_pressed: windows::Win32::Foundation::BOOL, key_state: MODIFIERKEYS_FLAGS) -> windows::core::HRESULT {
        use windows::Win32::Foundation::S_OK;
        use windows::Win32::Foundation::DRAGDROP_S_CANCEL;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};

        if escape_pressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        // Estado REAL do botão, direto do hardware. O key_state das mensagens
        // falha quando o host tem a captura do mouse: o botão solto nunca chega
        // a esta janela e o arrasto fica preso para sempre (sem crash, sem drop).
        let down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000 != 0;
        let _ = key_state;
        if !down {
            diag("QueryContinueDrag: botao solto -> DROP");
            return windows::Win32::Foundation::DRAGDROP_S_DROP;
        }
        S_OK.into()
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> windows::core::HRESULT {
        // DRAGDROP_S_USEDEFAULTCURSORS: let the OS draw the normal drag cursor.
        windows::Win32::Foundation::DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[implement(IDataObject)]
struct FileDataObject {
    wide_path_with_double_null: Vec<u16>,
}

impl IDataObject_Impl for FileDataObject_Impl {
    fn GetData(&self, format: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        // Only CF_HDROP via HGLOBAL is supported — enough for a single
        // local-file drop onto the FL Studio timeline.
        unsafe {
            let fmt = &*format;
            if fmt.tymed as u32 & TYMED_HGLOBAL.0 as u32 == 0 {
                return Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL));
            }

            let dropfiles_size = std::mem::size_of::<DROPFILES>();
            let total_size = dropfiles_size + self.wide_path_with_double_null.len() * 2;

            let hglobal = windows::Win32::System::Memory::GlobalAlloc(
                windows::Win32::System::Memory::GMEM_MOVEABLE,
                total_size,
            )
            .context("GlobalAlloc failed")
            .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_OUTOFMEMORY))?;

            let ptr = windows::Win32::System::Memory::GlobalLock(hglobal) as *mut u8;
            let dropfiles = DROPFILES {
                pFiles: dropfiles_size as u32,
                pt: POINT { x: 0, y: 0 },
                fNC: windows::Win32::Foundation::BOOL(0),
                fWide: windows::Win32::Foundation::BOOL(1), // wide (UTF-16) paths
            };
            std::ptr::copy_nonoverlapping(&dropfiles as *const _ as *const u8, ptr, dropfiles_size);
            std::ptr::copy_nonoverlapping(
                self.wide_path_with_double_null.as_ptr() as *const u8,
                ptr.add(dropfiles_size),
                self.wide_path_with_double_null.len() * 2,
            );
            let _ = windows::Win32::System::Memory::GlobalUnlock(hglobal);

            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: HGLOBAL(hglobal.0) },
                pUnkForRelease: std::mem::ManuallyDrop::new(None),
            })
        }
    }

    fn GetDataHere(&self, _format: *const FORMATETC, _medium: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))
    }

    fn QueryGetData(&self, format: *const FORMATETC) -> windows::core::HRESULT {
        use windows::Win32::Foundation::S_OK;
        use windows::Win32::System::Ole::CF_HDROP;
        unsafe {
            if (*format).cfFormat == CF_HDROP.0 as u16 {
                S_OK
            } else {
                windows::Win32::Foundation::E_NOTIMPL.into()
            }
        }
    }

    fn GetCanonicalFormatEtc(&self, _in_format: *const FORMATETC, _out_format: *mut FORMATETC) -> windows::core::HRESULT {
        windows::Win32::Foundation::E_NOTIMPL.into()
    }

    fn SetData(&self, _format: *const FORMATETC, _medium: *const STGMEDIUM, _release: windows::Win32::Foundation::BOOL) -> windows::core::Result<()> {
        Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<windows::Win32::System::Com::IEnumFORMATETC> {
        // DATADIR_GET (1): o FL pergunta quais formatos existem. Sem isso ele
        // recusa o drop (cursor proibido). Devolvemos só CF_HDROP.
        if direction == 1 {
            let e: IEnumFORMATETC = FormatEnum { pos: std::cell::Cell::new(0) }.into();
            Ok(e)
        } else {
            Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))
        }
    }

    fn DAdvise(&self, _format: *const FORMATETC, _flags: u32, _sink: Option<&windows::Win32::System::Com::IAdviseSink>) -> windows::core::Result<u32> {
        Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))
    }

    fn DUnadvise(&self, _connection: u32) -> windows::core::Result<()> {
        Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<windows::Win32::System::Com::IEnumSTATDATA> {
        Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))
    }
}

/// Formato único que o arrasto oferece: CF_HDROP em HGLOBAL.
fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: windows::Win32::System::Ole::CF_HDROP.0 as u16,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0 as u32,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// Enumerador de formatos (IEnumFORMATETC). O FL só aceita o drop se isso
/// responder: Next precisa preencher pceltFetched com a quantidade entregue.
#[implement(IEnumFORMATETC)]
struct FormatEnum {
    pos: std::cell::Cell<u32>,
}

impl IEnumFORMATETC_Impl for FormatEnum_Impl {
    fn Next(&self, celt: u32, rgelt: *mut FORMATETC, pceltfetched: *mut u32) -> windows::core::HRESULT {
        let mut fetched = 0u32;
        if celt >= 1 && self.pos.get() == 0 && !rgelt.is_null() {
            unsafe { *rgelt = hdrop_format(); }
            self.pos.set(1);
            fetched = 1;
        }
        if !pceltfetched.is_null() {
            unsafe { *pceltfetched = fetched; }
        }
        if fetched == celt { S_OK } else { S_FALSE }
    }

    fn Skip(&self, celt: u32) -> windows::core::Result<()> {
        let p = self.pos.get();
        if p.saturating_add(celt) <= 1 {
            self.pos.set(p + celt);
            Ok(())
        } else {
            self.pos.set(1);
            // Fim da lista: S_FALSE como código de retorno.
            Err(windows::core::Error::from(S_FALSE))
        }
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.pos.set(0);
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
        let e: IEnumFORMATETC = FormatEnum { pos: std::cell::Cell::new(self.pos.get()) }.into();
        Ok(e)
    }
}

/// Registro de diagnóstico em arquivo: cada etapa do arrasto e qualquer pânico.
/// Fica em %LOCALAPPDATA%\MP4ToTimeline\diag.log.
fn diag(msg: &str) {
    use std::io::Write;
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        let dir = Path::new(&base).join("MP4ToTimeline");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("diag.log"))
        {
            let _ = writeln!(f, "{msg}");
        }
    }
}

static PANIC_HOOK: std::sync::Once = std::sync::Once::new();

/// Inicia o arrasto numa thread própria. O DoDragDrop tem um loop de mensagens
/// próprio: rodado dentro do desenho da interface, ele re-entra no lock do
/// estado e derruba o FL Studio. Numa thread separada isso não acontece.
pub fn begin_drag(wav_path: &Path) -> Result<()> {
    PANIC_HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            diag(&format!("PANICO: {info}"));
            prev(info);
        }));
    });
    diag(&format!("begin_drag: {}", wav_path.display()));
    let path = wav_path.to_path_buf();
    std::thread::spawn(move || {
        if let Err(e) = run_drag(&path) {
            diag(&format!("run_drag erro: {e:#}"));
            log::error!("arrasto para a timeline falhou: {e:#}");
        }
    });
    Ok(())
}

fn run_drag(wav_path: &Path) -> Result<()> {
    let mut wide: Vec<u16> = OsStr::new(wav_path).encode_wide().collect();
    wide.push(0); // first NUL terminates the single path
    wide.push(0); // second NUL terminates the DROPFILES list

    let data_object: IDataObject = FileDataObject {
        wide_path_with_double_null: wide,
    }
    .into();
    let drop_source: IDropSource = FileDropSource.into();

    let mut effect = DROPEFFECT_NONE;
    unsafe {
        // 1) Cria a fila de mensagens desta thread: o DoDragDrop não começa sem ela.
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);

        // 2) Anexa a entrada desta thread à da janela que tem o mouse (a DAW).
        //    Sem isso o OLE não vê o botão segurado e o arrasto fica preso antes
        //    de começar (é o que o registro mostra: DoDragDrop nunca retorna).
        let owner = GetForegroundWindow();
        let owner_thread = GetWindowThreadProcessId(owner, None);
        let me = GetCurrentThreadId();
        let attached = owner_thread != 0
            && owner_thread != me
            && AttachThreadInput(me, owner_thread, true).as_bool();
        diag(&format!("attach={attached} owner_thread={owner_thread} me={me}"));

        // OLE precisa de um apartamento STA nesta thread.
        diag("OleInitialize...");
        OleInitialize(None).context("OleInitialize failed")?;
        diag("DoDragDrop...");
        let result = DoDragDrop(&data_object, &drop_source, DROPEFFECT_COPY, &mut effect);
        diag(&format!("DoDragDrop retornou {:?} effect={:?}", result, effect));
        OleUninitialize();
        if attached {
            let _ = AttachThreadInput(me, owner_thread, false);
        }
        result.ok().context("DoDragDrop failed")?;
    }
    diag("arrasto concluido");
    Ok(())
}



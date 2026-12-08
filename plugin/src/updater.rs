//! Auto-update: on startup the plugin checks the "latest" GitHub release of
//! this repo. If the release has a newer build number than the one baked
//! into this DLL, it downloads the new .clap next to the current one and
//! swaps the files (Windows allows renaming a loaded DLL, just not
//! overwriting it). The new version loads the next time the DAW restarts.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const REPO: &str = "subsoloundergroundx-sudo/mp4-to-timeline";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static STATUS: Mutex<String> = Mutex::new(String::new());

pub fn build_id() -> u64 {
    option_env!("BUILD_ID").and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

pub fn status() -> String {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set_status(msg: impl Into<String>) {
    if let Ok(mut s) = STATUS.lock() {
        *s = msg.into();
    }
}

/// Path of this very DLL (the .clap file), not of the host process.
pub fn dll_path() -> Option<PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    unsafe {
        let mut module = HMODULE::default();
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(dll_path as *const () as *const u16),
            &mut module,
        )
        .ok()?;
        let mut buf = [0u16; 2048];
        let n = GetModuleFileNameW(module, &mut buf) as usize;
        if n == 0 || n >= buf.len() {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
}

fn curl() -> Command {
    let mut c = Command::new("curl.exe");
    c.creation_flags(CREATE_NO_WINDOW);
    c.args(["-fsSL", "--max-time", "120"]);
    c
}

fn release_url(file: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/latest/{file}")
}

fn check(dll: &Path) -> Result<(), String> {
    let out = curl()
        .arg(release_url("version.txt"))
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err("sem acesso ao GitHub".into());
    }
    let remote: u64 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .map_err(|_| "version.txt invalido".to_string())?;
    let local = build_id();
    if remote <= local {
        set_status(format!("versao {local} (atualizada)"));
        return Ok(());
    }

    set_status(format!("baixando versao {remote}..."));
    let new_path = dll.with_extension("clap.new");
    let ok = curl()
        .arg("-o")
        .arg(&new_path)
        .arg(release_url("MP4ToTimeline.clap"))
        .status()
        .map_err(|e| format!("curl: {e}"))?
        .success();
    let size = std::fs::metadata(&new_path).map(|m| m.len()).unwrap_or(0);
    if !ok || size < 1_000_000 {
        let _ = std::fs::remove_file(&new_path);
        return Err("download falhou".into());
    }

    let old_path = dll.with_extension("clap.old");
    let _ = std::fs::remove_file(&old_path);
    std::fs::rename(dll, &old_path).map_err(|e| format!("trocar arquivo: {e}"))?;
    if let Err(e) = std::fs::rename(&new_path, dll) {
        let _ = std::fs::rename(&old_path, dll); // roll back
        return Err(format!("trocar arquivo: {e}"));
    }
    set_status(format!("versao {remote} instalada - reinicie o FL Studio"));
    Ok(())
}

/// Fire-and-forget background check; never blocks the GUI.
pub fn spawn_check() {
    let Some(dll) = dll_path() else { return };
    set_status("verificando atualizacao...");
    std::thread::spawn(move || {
        let _ = std::fs::remove_file(dll.with_extension("clap.old"));
        if let Err(e) = check(&dll) {
            set_status(format!("atualizacao: {e}"));
        }
    });
}

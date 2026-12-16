//! Auto-update: on startup the plugin checks the "latest" GitHub release of
//! this repo. If the release has a newer build number than the one baked
//! into this DLL, it downloads the new DLL once and swaps it into the
//! installed VST3 bundle. Windows allows renaming a loaded DLL, just not
//! overwriting it, so the installed file is renamed to `.old` and the new one
//! is copied into its place. Takes effect the next time the DAW restarts.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const REPO: &str = "subsoloundergroundx-sudo/mp4-to-timeline";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const VST3_PATH: &str =
    r"C:\Program Files\Common Files\VST3\MP4ToTimeline.vst3\Contents\x86_64-win\MP4ToTimeline.vst3";

static STATUS: Mutex<String> = Mutex::new(String::new());
/// Novidades da versÃ£o nova (build, texto do notes.txt), atÃ© o usuÃ¡rio fechar o pop-up.
static NOTES: Mutex<Option<(u64, String)>> = Mutex::new(None);

/// Notas da atualizaÃ§Ã£o encontrada, se o pop-up ainda nÃ£o foi fechado.
pub fn pending_notes() -> Option<(u64, String)> {
    NOTES.lock().ok().and_then(|n| n.clone())
}

pub fn dismiss_notes() {
    if let Ok(mut n) = NOTES.lock() {
        *n = None;
    }
}

/// Baixa o notes.txt do release (o CI escreve os commits desde a build anterior).
fn fetch_notes() -> String {
    curl()
        .arg(release_url("notes.txt"))
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Sem descriÃ§Ã£o para esta versÃ£o.".into())
}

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

/// Path of this very DLL, not of the host process.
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
        let n = GetModuleFileNameW(Some(module), &mut buf) as usize;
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

fn check(_dll: &Path) -> Result<(), String> {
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

    // Pop-up de novidades: aparece assim que a versÃ£o nova Ã© encontrada.
    if let Ok(mut n) = NOTES.lock() {
        *n = Some((remote, fetch_notes()));
    }

    let target = PathBuf::from(VST3_PATH);
    if !target.exists() {
        set_status("nada instalado para atualizar (instale pelo Setup)");
        return Ok(());
    }

    set_status(format!("baixando versao {remote}..."));
    let new_path = std::env::temp_dir().join("mp4tt_new_build.dll");
    let ok = curl()
        .arg("-o")
        .arg(&new_path)
        .arg(release_url("MP4ToTimeline.vst3"))
        .status()
        .map_err(|e| format!("curl: {e}"))?
        .success();
    let size = std::fs::metadata(&new_path).map(|m| m.len()).unwrap_or(0);
    if !ok || size < 1_000_000 {
        let _ = std::fs::remove_file(&new_path);
        return Err("download falhou".into());
    }

    let old = target.with_extension("vst3.old");
    let _ = std::fs::remove_file(&old);
    let swapped = std::fs::rename(&target, &old).is_ok()
        && match std::fs::copy(&new_path, &target) {
            Ok(_) => true,
            Err(_) => {
                let _ = std::fs::rename(&old, &target); // desfaz
                false
            }
        };
    let _ = std::fs::remove_file(&new_path);

    if swapped {
        set_status(format!("versao {remote} instalada - reinicie o FL Studio"));
    } else {
        set_status("atualizacao: nao foi possivel trocar o arquivo (rode como administrador ou reinstale)");
    }
    Ok(())
}

/// Fire-and-forget background check; never blocks the GUI.
pub fn spawn_check() {
    // Build local (sem BUILD_ID do CI) vale 0: sem esta guarda o updater acharia
    // sempre uma versÃ£o "nova" e sobrescreveria o VST3 instalado a cada abertura.
    if build_id() == 0 {
        set_status("build de desenvolvimento (sem auto-atualizacao)");
        return;
    }
    let Some(dll) = dll_path() else { return };
    set_status("verificando atualizacao...");
    std::thread::spawn(move || {
        if let Err(e) = check(&dll) {
            set_status(format!("atualizacao: {e}"));
        }
    });
}


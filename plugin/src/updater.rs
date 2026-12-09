//! Auto-update: on startup the plugin checks the "latest" GitHub release of
//! this repo. If the release has a newer build number than the one baked
//! into this DLL, it downloads the new DLL once and swaps it into the copies
//! the user chose: CLAP, VST3 or both (see `formato.txt`). Windows allows
//! renaming a loaded DLL, just not overwriting it, so each target is renamed
//! to `.old` and the new file is copied into its place. Takes effect the next
//! time the DAW restarts.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const REPO: &str = "subsoloundergroundx-sudo/mp4-to-timeline";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const CLAP_PATH: &str = r"C:\Program Files\Common Files\CLAP\MP4ToTimeline.clap";
const VST3_PATH: &str =
    r"C:\Program Files\Common Files\VST3\MP4ToTimeline.vst3\Contents\x86_64-win\MP4ToTimeline.vst3";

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

// ---------- Escolha de formato (clap / vst3 / ambos) ----------

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("MP4ToTimeline").join("formato.txt"))
}

/// "clap", "vst3" ou "ambos" (padrão).
pub fn format_mode() -> String {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| s == "clap" || s == "vst3" || s == "ambos")
        .unwrap_or_else(|| "ambos".to_string())
}

/// Avança para o próximo formato (clap → vst3 → ambos → clap) e salva.
pub fn cycle_format() -> String {
    let next = match format_mode().as_str() {
        "clap" => "vst3",
        "vst3" => "ambos",
        _ => "clap",
    };
    if let Some(p) = config_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&p, next);
    }
    next.to_string()
}

/// Cópias que o atualizador deve trocar, conforme a escolha. Só as que existem.
fn targets() -> Vec<PathBuf> {
    let clap = PathBuf::from(CLAP_PATH);
    let vst3 = PathBuf::from(VST3_PATH);
    let wanted = match format_mode().as_str() {
        "clap" => vec![clap],
        "vst3" => vec![vst3],
        _ => vec![clap, vst3],
    };
    wanted.into_iter().filter(|p| p.exists()).collect()
}

// ---------- Atualização ----------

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

    let targets = targets();
    if targets.is_empty() {
        set_status("nada instalado para atualizar (formato escolhido)");
        return Ok(());
    }

    set_status(format!("baixando versao {remote}..."));
    // Baixa uma vez só; o mesmo arquivo serve para CLAP e VST3.
    let new_path = std::env::temp_dir().join("mp4tt_new_build.dll");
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

    let mut done = Vec::new();
    for t in &targets {
        let old = t.with_extension(format!(
            "{}.old",
            t.extension().and_then(|e| e.to_str()).unwrap_or("dll")
        ));
        let _ = std::fs::remove_file(&old);
        if std::fs::rename(t, &old).is_err() {
            continue; // em uso e não dá para renomear: pula esta cópia
        }
        if std::fs::copy(&new_path, t).is_err() {
            let _ = std::fs::rename(&old, t); // desfaz
            continue;
        }
        done.push(if t.to_string_lossy().contains("VST3") { "VST3" } else { "CLAP" });
    }
    let _ = std::fs::remove_file(&new_path);

    if done.is_empty() {
        set_status("atualizacao: nao foi possivel trocar os arquivos (rode como administrador ou reinstale)");
    } else {
        set_status(format!(
            "versao {remote} instalada ({}) - reinicie o FL Studio",
            done.join(" + ")
        ));
    }
    Ok(())
}

/// Fire-and-forget background check; never blocks the GUI.
pub fn spawn_check() {
    let Some(dll) = dll_path() else { return };
    set_status("verificando atualizacao...");
    std::thread::spawn(move || {
        if let Err(e) = check(&dll) {
            set_status(format!("atualizacao: {e}"));
        }
    });
}

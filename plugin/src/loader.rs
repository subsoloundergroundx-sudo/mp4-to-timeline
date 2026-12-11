//! Carregamento do áudio em threads de fundo: nunca trava a GUI nem o áudio,
//! e um erro/pânico aqui não derruba o FL Studio.

use crate::shared::Shared;
use mp4_to_timeline_core::sampler::SampleBank;
use mp4_to_timeline_core::{audio_extract, bpm, slicer};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Pasta fixa onde guardamos o WAV extraído (o projeto do FL aponta para ela).
pub fn samples_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("MP4ToTimeline")
        .join("samples")
}

fn safe_stem(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "audio".into());
    let clean: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    clean.chars().take(60).collect()
}

/// Fatiamento inicial (estilo "auto-chop"): transientes; se não achar o
/// bastante, divide em 16 partes iguais.
fn initial_markers(samples: &[f32], channels: usize, sr: u32, total: usize) -> Vec<usize> {
    let m = slicer::transient_markers(samples, channels, sr, 0.5, 60.0);
    if m.len() >= 4 {
        m
    } else {
        slicer::even_markers(total, 16)
    }
}

/// WAV abre direto (não precisa do ffmpeg); o resto (MP4, MP3, M4A...) passa pelo ffmpeg.
fn load_media(ffmpeg: &Path, path: &Path) -> anyhow::Result<audio_extract::ExtractedAudio> {
    let is_wav = path.extension().map_or(false, |e| e.eq_ignore_ascii_case("wav"));
    if is_wav {
        if let Ok(a) = audio_extract::read_wav(path) {
            if !a.samples.is_empty() {
                return Ok(a);
            }
        }
    }
    audio_extract::extract_audio(ffmpeg, path)
}

/// Extrai o áudio do arquivo (vídeo ou áudio) e prepara o sampler.
pub fn spawn_load_video(shared: Arc<Shared>, plugin_dir: PathBuf, video: PathBuf) {
    std::thread::spawn(move || {
        let name = video.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        shared.set_status(format!("Carregando {name}..."));
        let ffmpeg = audio_extract::locate_ffmpeg(&plugin_dir);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_media(&ffmpeg, &video)));
        let extracted = match result {
            Ok(Ok(e)) => e,
            Ok(Err(e)) => {
                log::error!("falha ao extrair áudio: {e:#}");
                shared.set_status(format!("Erro ao extrair áudio: {e}"));
                return;
            }
            Err(_) => {
                shared.set_status("Erro inesperado ao extrair o áudio.");
                return;
            }
        };

        let channels = extracted.channels.max(1);
        let total = extracted.samples.len() / channels;
        if total < slicer::MIN_SLICE_FRAMES {
            shared.set_status("O vídeo não tem áudio utilizável.");
            return;
        }

        shared.set_status("Detectando BPM e fatiando...");
        let detected = bpm::detect_bpm(&extracted.samples, channels, extracted.sample_rate);
        let markers = initial_markers(&extracted.samples, channels, extracted.sample_rate, total);

        // Cópia fixa para o projeto do FL conseguir recarregar depois.
        let dir = samples_dir();
        let _ = std::fs::create_dir_all(&dir);
        let wav = dir.join(format!("{} - {}.wav", safe_stem(&video), total));
        let saved = audio_extract::write_trimmed_wav(&wav, &extracted.samples, channels, extracted.sample_rate).is_ok();
        if !saved {
            log::error!("não consegui gravar {}", wav.display());
        }

        let slices = slicer::slices_from_markers(&markers, total);
        let n = slices.len();
        let final_markers = slicer::markers_from_slices(&slices);
        shared.publish_bank(Some(Arc::new(SampleBank {
            samples: Arc::new(extracted.samples),
            channels,
            sample_rate: extracted.sample_rate,
            slices,
        })));
        shared.set_sample_bpm(detected.map(|d| d.bpm));
        {
            let mut p = shared.persist.lock().unwrap_or_else(|p| p.into_inner());
            p.sample_wav = saved.then(|| wav.to_string_lossy().into_owned());
            p.source_name = Some(name.clone());
            p.markers = final_markers;
        }
        shared.set_status(match detected {
            Some(d) => format!("{name}: {n} slices, ~{:.1} BPM", d.bpm),
            None => format!("{name}: {n} slices (BPM não detectado)"),
        });
    });
}

/// Reabre o áudio que o projeto do FL tinha salvo.
pub fn spawn_restore(shared: Arc<Shared>) {
    let (wav, markers, name) = {
        let p = shared.persist.lock().unwrap_or_else(|p| p.into_inner());
        (p.sample_wav.clone(), p.markers.clone(), p.source_name.clone())
    };
    let Some(wav) = wav else { return };
    if shared.bank().is_some() {
        return;
    }
    std::thread::spawn(move || {
        let path = PathBuf::from(&wav);
        let result = std::panic::catch_unwind(|| audio_extract::read_wav(&path));
        match result {
            Ok(Ok(a)) => {
                let channels = a.channels.max(1);
                let total = a.samples.len() / channels;
                let markers = if markers.is_empty() {
                    initial_markers(&a.samples, channels, a.sample_rate, total)
                } else {
                    markers
                };
                let slices = slicer::slices_from_markers(&markers, total);
                shared.publish_bank(Some(Arc::new(SampleBank {
                    samples: Arc::new(a.samples),
                    channels,
                    sample_rate: a.sample_rate,
                    slices,
                })));
                shared.set_status(format!("Projeto restaurado: {}", name.unwrap_or_default()));
            }
            _ => shared.set_status("O áudio salvo neste projeto não foi encontrado. Abra o MP4 de novo."),
        }
    });
}

/// Detecta o BPM da amostra atual em segundo plano.
pub fn spawn_detect_bpm(shared: Arc<Shared>) {
    let Some(bank) = shared.bank() else { return };
    std::thread::spawn(move || {
        shared.set_status("Detectando BPM...");
        match bpm::detect_bpm(&bank.samples, bank.channels, bank.sample_rate) {
            Some(d) => {
                shared.set_sample_bpm(Some(d.bpm));
                shared.set_status(format!("BPM detectado: {:.1}", d.bpm));
            }
            None => shared.set_status("Não consegui detectar o BPM (áudio curto ou sem pulso). Digite manualmente."),
        }
    });
}

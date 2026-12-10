//! Extracts audio from a local MP4 file by shelling out to a bundled,
//! static `ffmpeg.exe` (downloaded at CI build time, shipped next to the
//! .clap file — see `.github/workflows/build.yml`). Never touches the
//! network at runtime: the input path must already exist on disk.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct ExtractedAudio {
    pub samples: Vec<f32>, // interleaved
    pub channels: usize,
    pub sample_rate: u32,
}

/// Resolves the ffmpeg binary. Order: next to the plugin DLL, then the places
/// older installs used (CLAP folder, per-user folder), then `ffmpeg` on PATH.
pub fn locate_ffmpeg(plugin_dir: &Path) -> PathBuf {
    ffmpeg_candidates(plugin_dir)
        .into_iter()
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

fn ffmpeg_candidates(plugin_dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![plugin_dir.join("ffmpeg.exe")];
    #[cfg(windows)]
    {
        v.push(PathBuf::from(r"C:\Program Files\Common Files\VST3\MP4ToTimeline.vst3\Contents\x86_64-win\ffmpeg.exe"));
        v.push(PathBuf::from(r"C:\Program Files\Common Files\CLAP\ffmpeg.exe"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            v.push(PathBuf::from(local).join("MP4ToTimeline").join("ffmpeg.exe"));
        }
    }
    v
}
/// Extracts the audio track of a local MP4/MOV/MKV file to a temporary WAV
/// (48kHz, stereo, 32-bit float) and reads it back as interleaved samples.
///
/// `input_path` must point to a file already on disk — this function never
/// accepts a URL and never performs any network I/O itself.
pub fn extract_audio(ffmpeg_path: &Path, input_path: &Path) -> Result<ExtractedAudio> {
    if !input_path.is_file() {
        bail!("not a local file: {}", input_path.display());
    }

    let tmp = tempfile::Builder::new()
        .prefix("mp4_to_timeline_")
        .suffix(".wav")
        .tempfile()
        .context("failed to create temp WAV file")?;
    let tmp_path = tmp.path().to_path_buf();

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(["-y", "-i"])
        .arg(input_path)
        .args([
            "-vn",              // drop video, audio only
            "-ar", "48000",
            "-ac", "2",
            "-c:a", "pcm_f32le", // 32-bit float WAV (sample_fmt não serve para WAV)
            "-f", "wav",
        ])
        .arg(&tmp_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: nada de janela de console
    }
    let output = cmd
        .output()
        .context("failed to launch ffmpeg — is it bundled next to the plugin?")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let last: Vec<&str> = err.lines().rev().take(3).collect();
        bail!("ffmpeg falhou ({}): {}", output.status, last.join(" | "));
    }


    read_wav(&tmp_path)
}

/// Lê um WAV (float ou inteiro) como amostras intercaladas em f32.
pub fn read_wav(path: &Path) -> Result<ExtractedAudio> {
    let mut reader = hound::WavReader::open(path).context("failed to read WAV")?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<Vec<_>, _>>()
            .context("failed reading float samples")?,
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 / max))
                .collect::<Result<Vec<_>, _>>()
                .context("failed reading int samples")?
        }
    };

    Ok(ExtractedAudio {
        samples,
        channels: spec.channels as usize,
        sample_rate: spec.sample_rate,
    })
}

/// Writes a trimmed selection back out as a standalone WAV file the OS can
/// hand to the DAW as a drag source (see `drag_export.rs`).
pub fn write_trimmed_wav(out_path: &Path, samples: &[f32], channels: usize, sample_rate: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: channels as u16,
        sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(out_path, spec).context("failed to create output WAV")?;
    for &s in samples {
        writer.write_sample(s).context("failed to write sample")?;
    }
    writer.finalize().context("failed to finalize WAV")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_nonexistent_input_without_touching_ffmpeg() {
        let result = extract_audio(Path::new("ffmpeg"), Path::new("/no/such/file.mp4"));
        assert!(result.is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn locate_ffmpeg_falls_back_to_path_when_not_bundled() {
        let dir = tempfile::tempdir().unwrap();
        let found = locate_ffmpeg(dir.path());
        assert_eq!(found, PathBuf::from("ffmpeg"));
    }

    #[test]
    fn write_then_describe_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("cut.wav");
        let samples = vec![0.0f32, 0.25, -0.25, 0.5, -0.5, 1.0];
        write_trimmed_wav(&out, &samples, 2, 48000).unwrap();

        let reader = hound::WavReader::open(&out).unwrap();
        let spec = reader.spec();
        assert_eq!(spec.channels, 2);
        assert_eq!(spec.sample_rate, 48000);
        assert_eq!(spec.sample_format, hound::SampleFormat::Float);
    }
}

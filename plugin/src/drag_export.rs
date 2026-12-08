//! Lets the user drag the trimmed WAV straight out of the plugin window and
//! drop it onto the FL Studio timeline, the same way Edison's waveform does.
//!
//! Windows only: implemented as a native OLE drag source (`IDropSource` +
//! `IDataObject` carrying `CF_HDROP`) so the host sees a real file drag,
//! not a custom in-process gesture. This file is intentionally thin — the
//! actual COM plumbing lives in `win_drag_source.rs`, kept separate so the
//! rest of the crate stays portable and testable on any OS.

use anyhow::Result;
use std::path::Path;

#[cfg(target_os = "windows")]
#[path = "win_drag_source.rs"]
mod win_drag_source;

/// Starts a native file drag for `wav_path`. Must be called from the UI
/// thread while the mouse button is down over the waveform (egui reports
/// this via `Sense::drag()` in `gui.rs`).
pub fn begin_file_drag(wav_path: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        win_drag_source::begin_drag(wav_path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        anyhow::bail!(
            "native file drag is only implemented for Windows (path was: {})",
            wav_path.display()
        )
    }
}

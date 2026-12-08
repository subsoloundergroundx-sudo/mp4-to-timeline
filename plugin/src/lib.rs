//! MP4 to Timeline — a CLAP plugin (Windows only).
//!
//! Drop a local MP4 onto the plugin, trim its audio in an Edison-style
//! editor, and drag the cut straight onto the FL Studio timeline as a
//! native file drag (no "render to disk then import" round trip).
//!
//! Module layout:
//! - `trim`          pure sample-range math, unit-tested headlessly (Linux CI)
//! - `audio_extract`  shells out to the bundled ffmpeg.exe, local files only
//! - `gui`            egui drawing: video strip + waveform + trim handles
//! - `drag_export`    Windows OLE drag source so the DAW accepts the drop
//!
//! Like Multi Code Compress and Comp Dynamics EQ before it, the CLAP
//! host-glue below can only be checked against the `nice-plug` API by
//! reading, not by compiling here — this sandbox has no CLAP host and no
//! Windows toolchain. The `trim` and `audio_extract` modules ARE compiled
//! and unit-tested for real (see their `#[cfg(test)]` blocks); treat the
//! glue below as reviewed-but-unverified until the Windows CI build passes.

mod drag_export;
mod gui;

use gui::EditorState;
use mp4_to_timeline_core::{audio_extract, trim};
use nice_plug::prelude::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub struct Mp4ToTimeline {
    params: Arc<PluginParams>,
    editor_state: Arc<Mutex<EditorState>>,
    plugin_dir: PathBuf,
    // The exported WAV path lives in `EditorState::last_export_path`
    // instead (see gui.rs) — it needs to be reachable from the same place
    // that draws the waveform and handles the drag gesture.
}

#[derive(Params)]
pub struct PluginParams {
    // No audio-processing parameters: this plugin produces no live signal
    // of its own (it's an import/edit utility, like Edison), so CLAP's
    // audio-ports extension reports zero output ports. Kept as a struct
    // for forward compatibility (e.g. a future "preview gain" knob).
}

impl Default for PluginParams {
    fn default() -> Self {
        Self {}
    }
}

impl Default for Mp4ToTimeline {
    fn default() -> Self {
        Self {
            params: Arc::new(PluginParams::default()),
            editor_state: Arc::new(Mutex::new(EditorState::new())),
            plugin_dir: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                .unwrap_or_default(),
        }
    }
}

impl ClapPlugin for Mp4ToTimeline {
    const CLAP_ID: &'static str = "com.suwave.mp4-to-timeline";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("Drop a local MP4, trim its audio like Edison, drag the cut onto the timeline.");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Utility, ClapFeature::Stereo];
}

impl Plugin for Mp4ToTimeline {
    const NAME: &'static str = "MP4 to Timeline";
    const VENDOR: &'static str = "Suwave";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const EMAIL: &'static str = "";
    const URL: &'static str = "";

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    /// No audio ports: this plugin never processes a live stream, so there
    /// is nothing to report here (and nothing for `process()` to touch).
    fn audio_io_layouts() -> &'static [AudioIOLayout] {
        &[]
    }

    fn process(
        &mut self,
        _buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        // No audio in, no audio out — the editor UI does all the work and
        // exports via a native file drag (`drag_export.rs`), not via the
        // CLAP audio stream.
        ProcessStatus::Normal
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        let state = self.editor_state.clone();
        let plugin_dir = self.plugin_dir.clone();
        Some(create_egui_editor(state.clone(), move |ctx, _setter, state_handle| {
            draw_ui(ctx, &state, &plugin_dir);
            let _ = state_handle; // nice-plug's egui adapter passes this through
        }))
    }
}

fn draw_ui(ctx: &egui::Context, state: &Arc<Mutex<EditorState>>, plugin_dir: &std::path::Path) {
    egui::CentralPanel::default().show(ctx, |ui| {
        let mut state = state.lock().unwrap();

        ui.horizontal(|ui| {
            if ui.button("Abrir MP4 local…").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Vídeo", &["mp4", "mov", "mkv", "m4v"])
                    .pick_file()
                {
                    load_video(&mut state, plugin_dir, path);
                }
            }
            ui.label("Arraste o resultado cortado direto para a timeline do FL Studio.");
        });

        ui.separator();

        let video_rect = ui.available_rect_before_wrap().shrink2(egui::vec2(0.0, 0.0));
        let video_h = video_rect.height() * 0.5;
        let (video_area, waveform_area) = {
            let top = egui::Rect::from_min_size(video_rect.min, egui::vec2(video_rect.width(), video_h));
            let bottom = egui::Rect::from_min_max(
                egui::pos2(video_rect.min.x, top.max.y + 4.0),
                video_rect.max,
            );
            (top, bottom)
        };

        state.draw_video_strip(ui, video_area);
        let wave_events = state.draw_waveform(ui, waveform_area);

        if wave_events.selection_changed {
            // Re-export the WAV on every handle move, so whatever gets
            // dragged out always matches exactly what's on screen — covers
            // both "I trimmed a piece" and "I didn't touch the handles, I
            // want the whole thing" (selection defaults to the full range).
            if let Some(selection) = state.selection {
                if !selection.is_empty() {
                    let cut = trim::apply_trim(&state.samples, state.channels, selection);
                    if let Some(export_path) = export_scratch_path(plugin_dir) {
                        if audio_extract::write_trimmed_wav(&export_path, &cut, state.channels, state.sample_rate).is_ok() {
                            state.last_export_path = Some(export_path);
                        }
                    }
                }
            }
        }

        // The user grabbed the selected region and started dragging it:
        // hand the freshest exported WAV to the OS as a native file drag so
        // the DAW accepts the drop onto its timeline, same as dragging a
        // .wav in from Explorer.
        if wave_events.export_drag_started {
            if let Some(export_path) = state.last_export_path.clone() {
                if let Err(e) = drag_export::begin_file_drag(&export_path) {
                    log::error!("falha ao iniciar o drag nativo para a timeline: {e:#}");
                }
            }
        }
    });
}

fn load_video(state: &mut EditorState, plugin_dir: &std::path::Path, video_path: PathBuf) {
    let ffmpeg = audio_extract::locate_ffmpeg(plugin_dir);
    match audio_extract::extract_audio(&ffmpeg, &video_path) {
        Ok(extracted) => {
            state.samples = extracted.samples;
            state.channels = extracted.channels;
            state.sample_rate = extracted.sample_rate;
            state.video_path = Some(video_path);
            state.reset_view_to_full();

            // Select the whole thing by default: if the user never touches
            // the trim handles, dragging out still throws the full audio
            // at the timeline, exactly as described ("ou se eu quiser
            // jogar tudo, eu jogo tudo").
            let total = state.total_frames();
            state.selection = mp4_to_timeline_core::trim::TrimRange::new(0, total, total).ok();
            state.last_export_path = None;

            if let Some(selection) = state.selection {
                let cut = trim::apply_trim(&state.samples, state.channels, selection);
                if let Some(export_path) = export_scratch_path(plugin_dir) {
                    if audio_extract::write_trimmed_wav(&export_path, &cut, state.channels, state.sample_rate).is_ok() {
                        state.last_export_path = Some(export_path);
                    }
                }
            }
        }
        Err(e) => {
            log::error!("falha ao extrair áudio do MP4 local: {e:#}");
        }
    }
}

fn export_scratch_path(plugin_dir: &std::path::Path) -> Option<PathBuf> {
    Some(plugin_dir.join("mp4_to_timeline_last_cut.wav"))
}

nice_plug::clap_export!(Mp4ToTimeline);

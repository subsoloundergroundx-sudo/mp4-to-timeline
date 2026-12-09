//! MP4 to Timeline - a CLAP plugin (Windows only).
//!
//! Drop a local MP4 onto the plugin, trim its audio in an Edison-style
//! editor, and drag the cut straight onto the FL Studio timeline as a
//! native file drag.
//!
//! Modules:
//! - `gui`          egui drawing: video strip + waveform + trim handles
//! - `drag_export`  Windows OLE drag source so the DAW accepts the drop
//! - core crate     trim math + ffmpeg audio extraction (tested on Linux CI)

mod drag_export;
mod gui;
mod updater;

use gui::EditorState;
use mp4_to_timeline_core::{audio_extract, phone_link, trim};
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use nice_plug_egui::{create_egui_editor, EguiEditor, EguiEditorState, EguiNiceSettings, NiceEguiApp, RepaintNotifier};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Phone->PC receiver (started once per process, when the first editor opens).
static LINK: std::sync::OnceLock<Option<phone_link::PhoneLink>> = std::sync::OnceLock::new();

fn link() -> Option<&'static phone_link::PhoneLink> {
    LINK.get_or_init(|| {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("MP4ToTimeline");
        phone_link::PhoneLink::start(phone_link::Config {
            tcp_port: phone_link::DEFAULT_TCP_PORT,
            udp_port: phone_link::DEFAULT_UDP_PORT,
            inbox_dir: std::env::temp_dir().join("mp4_to_timeline_inbox"),
            store_path: base.join("paired.txt"),
            pc_name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()),
        })
        .ok()
    })
    .as_ref()
}

pub struct Mp4ToTimeline {
    params: Arc<PluginParams>,
    window_state: Arc<EguiEditorState>,
    editor_state: Arc<Mutex<EditorState>>,
    plugin_dir: PathBuf,
}

/// No audio-processing parameters: this plugin is an import/edit utility.
#[derive(Params, Default)]
pub struct PluginParams {}

impl Default for Mp4ToTimeline {
    fn default() -> Self {
        Self {
            params: Arc::new(PluginParams::default()),
            window_state: EguiEditorState::from_size(LogicalSize::new(820.0, 520.0), 1.0),
            editor_state: Arc::new(Mutex::new(EditorState::new())),
            // Folder of this .clap (where ffmpeg.exe lives), NOT the host's exe folder.
            plugin_dir: updater::dll_path()
                .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                .unwrap_or_default(),
        }
    }
}

impl Plugin for Mp4ToTimeline {
    const NAME: &'static str = "MP4 to Timeline";
    const VENDOR: &'static str = "subsolo";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    // Stereo output only (silent): hosts like FL Studio ignore plugins that expose no audio ports.
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: std::num::NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;

    type SysExMessage = ();
    type BackgroundTask = ();
    type Editor = EguiEditor<Mp4Gui>;

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        static CHECK_ONCE: std::sync::Once = std::sync::Once::new();
        CHECK_ONCE.call_once(updater::spawn_check);
        let _ = link();
        create_egui_editor(
            self.window_state.clone(),
            RepaintNotifier::default(),
            EguiNiceSettings::default().with_tile("MP4 to Timeline"),
            Mp4Gui {
                state: self.editor_state.clone(),
                plugin_dir: self.plugin_dir.clone(),
                _gui_ctx: None,
            },
        )
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        for ch in buffer.as_slice() {
            ch.fill(0.0);
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for Mp4ToTimeline {
    const CLAP_ID: &'static str = "com.subsolo.mp4-to-timeline";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("Drop a local MP4, trim its audio like Edison, drag the cut onto the timeline.");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::Utility, ClapFeature::Stereo];
}

pub struct Mp4Gui {
    state: Arc<Mutex<EditorState>>,
    plugin_dir: PathBuf,
    _gui_ctx: Option<GuiContext>,
}

impl NiceEguiApp for Mp4Gui {
    fn build(
        &mut self,
        egui_ctx: egui::Context,
        nice_gui_ctx: GuiContext,
        _frame: &mut nice_plug_egui::Frame,
    ) -> Result<(), nice_plug_egui::baseview::HandlerError> {
        self._gui_ctx = Some(nice_gui_ctx);
        egui_ctx.set_visuals(egui::Visuals::dark());
        Ok(())
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut nice_plug_egui::Frame) {
        draw_ui(ui, &self.state, &self.plugin_dir);
    }
}

fn draw_ui(ui: &mut egui::Ui, shared: &Arc<Mutex<EditorState>>, plugin_dir: &std::path::Path) {
    // Nunca bloquear o desenho com diálogo ou extração: rodam em thread própria.
    let shared = shared.clone();
    let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());

    ui.horizontal(|ui| {
        if ui.button("Abrir MP4 local...").clicked() {
            let shared = shared.clone();
            let dir = plugin_dir.to_path_buf();
            std::thread::spawn(move || {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Video", &["mp4", "mov", "mkv", "m4v"])
                    .pick_file()
                {
                    load_video_in_background(shared, dir, path);
                }
            });
        }
        ui.label("Arraste o trecho selecionado para a timeline do FL Studio.");
        // Plano B sem arrasto: abre o Explorer com o WAV selecionado.
        if ui.button("Mostrar WAV (enviar p/ timeline)").clicked() {
            if let Some(path) = state.last_export_path.clone() {
                gui::reveal_in_explorer(&path);
            }
        }
        // Escolha do formato que o atualizador troca: clap, vst3 ou ambos.
        if ui.button(format!("Atualizar: {}", updater::format_mode())).clicked() {
            updater::cycle_format();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.weak(format!("build {} - {}", updater::build_id(), updater::status()));
        });
    });

    if let Some(link) = link() {
        if let Some(path) = link.take_received().pop() {
            load_video_in_background(shared.clone(), plugin_dir.to_path_buf(), path);
        }
        let ip = phone_link::local_ip().map(|i| i.to_string()).unwrap_or_else(|| "?".into());
        ui.weak(format!(
            "Celular: app MP4 to Timeline -> {}:{} | codigo de pareamento {} | {}",
            ip,
            link.tcp_port(),
            link.code(),
            link.status()
        ));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }

    ui.separator();

    let area = ui.available_rect_before_wrap();
    let video_h = area.height() * 0.5;
    let video_area = egui::Rect::from_min_size(area.min, egui::vec2(area.width(), video_h));
    let waveform_area = egui::Rect::from_min_max(egui::pos2(area.min.x, video_area.max.y + 4.0), area.max);

    state.draw_video_strip(ui, video_area);
    let wave_events = state.draw_waveform(ui, waveform_area);

    if wave_events.selection_changed {
        export_current_selection(&mut state, plugin_dir);
    }

    if wave_events.export_drag_started {
        if let Some(export_path) = state.last_export_path.clone() {
            if let Err(e) = drag_export::begin_file_drag(&export_path) {
                log::error!("falha ao iniciar o drag nativo para a timeline: {e:#}");
            }
        }
    }
}

fn export_current_selection(state: &mut EditorState, _plugin_dir: &std::path::Path) {
    if let Some(selection) = state.selection {
        if !selection.is_empty() {
            let cut = trim::apply_trim(&state.samples, state.channels, selection);
            // Pasta "My projects" do FL Studio: o WAV aparece no navegador do FL.
            let dir = std::env::var_os("USERPROFILE")
                .map(|h| {
                    std::path::PathBuf::from(h)
                        .join("Documents")
                        .join("Image-Line")
                        .join("FL Studio")
                        .join("Projects")
                        .join("MP4 to Timeline")
                })
                .unwrap_or_else(std::env::temp_dir);
            let _ = std::fs::create_dir_all(&dir);
            let stem = state
                .video_path
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "audio".into());
            let export_path = dir.join(format!("{stem} - corte.wav"));
            if audio_extract::write_trimmed_wav(&export_path, &cut, state.channels, state.sample_rate).is_ok() {
                state.last_export_path = Some(export_path);
            }
        }
    }
}

/// Extrai o áudio numa thread própria. Um erro ou pânico aqui não derruba o host.
fn load_video_in_background(shared: Arc<Mutex<EditorState>>, plugin_dir: PathBuf, video_path: PathBuf) {
    std::thread::spawn(move || {
        let ffmpeg = audio_extract::locate_ffmpeg(&plugin_dir);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            audio_extract::extract_audio(&ffmpeg, &video_path)
        }));
        match result {
            Ok(Ok(extracted)) => {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                state.peak_cache = None;
                state.samples = extracted.samples;
                state.channels = extracted.channels;
                state.sample_rate = extracted.sample_rate;
                state.video_path = Some(video_path);
                state.reset_view_to_full();

                // Selection starts covering the whole audio: drag without
                // touching the handles to throw everything at the timeline.
                let total = state.total_frames();
                state.selection = trim::TrimRange::new(0, total, total).ok();
                state.last_export_path = None;
                export_current_selection(&mut state, &plugin_dir);
            }
            Ok(Err(e)) => log::error!("falha ao extrair audio do MP4 local: {e:#}"),
            Err(_) => log::error!("pânico ao extrair audio do MP4 local"),
        }
    });
}


impl Vst3Plugin for Mp4ToTimeline {
    // 16 bytes exatos e únicos deste plugin (não mudar depois de publicado).
    const VST3_CLASS_ID: [u8; 16] = *b"MP4ToTimeline001";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument];
}

nice_export_clap!(Mp4ToTimeline);
nice_export_vst3!(Mp4ToTimeline);

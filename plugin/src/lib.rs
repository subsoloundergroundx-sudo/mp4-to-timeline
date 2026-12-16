//! MP4 to Timeline - sampler/slicer VST3 (Windows).
//!
//! Abre um MP4 local, extrai o áudio (FFmpeg empacotado), detecta o BPM e
//! fatia em pads. Cada slice é uma nota MIDI a partir de C3 (36): desenhe as
//! notas no piano roll do FL Studio e o áudio sai pela saída do plugin, como
//! qualquer instrumento. Nada de arrastar para a timeline: o plugin é o
//! sampler.
//!
//! Módulos:
//! - `shared`  estado compartilhado GUI <-> áudio (átomos, sem travar o áudio)
//! - `loader`  extração/restauração do áudio em threads de fundo
//! - `gui`     interface egui (waveform, marcadores, pads)
//! - core      BPM, fatiador e motor do sampler (testados em CI Linux)

mod clipboard;
mod dragdrop;
mod gui;
mod loader;
mod shared;
mod updater;

use gui::EditorState;
use mp4_to_timeline_core::sampler::{SampleBank, Sampler};
use mp4_to_timeline_core::phone_link;
use nice_plug::context::gui::GuiContext;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::prelude::*;
use nice_plug_egui::{create_egui_editor, EguiEditor, EguiEditorState, EguiNiceSettings, NiceEguiApp, RepaintNotifier};
use shared::{PersistState, Shared};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Receptor Celular->PC (iniciado uma vez por processo, quando o primeiro editor abre).
static LINK: std::sync::OnceLock<Option<phone_link::PhoneLink>> = std::sync::OnceLock::new();

/// Grava pânicos (com backtrace) em %LOCALAPPDATA%\MP4ToTimeline\crash.log, para achar os crashes.
static CRASH_HOOK: std::sync::Once = std::sync::Once::new();

fn install_crash_log() {
    CRASH_HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let dir = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("MP4ToTimeline");
            let _ = std::fs::create_dir_all(&dir);
            let msg = format!("{info}\n{}\n\n", std::backtrace::Backtrace::force_capture());
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
                use std::io::Write;
                let _ = f.write_all(msg.as_bytes());
            }
            prev(info);
        }));
    });
}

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
    shared: Arc<Shared>,
    window_state: Arc<EguiEditorState>,
    editor_state: Arc<Mutex<EditorState>>,
    plugin_dir: PathBuf,

    // --- só a thread de áudio mexe nestes ---
    sampler: Sampler,
    local_bank: Option<Arc<SampleBank>>,
    local_version: u64,
    sample_rate: f32,
}

/// O que o FL salva no projeto: o WAV usado, os marcadores, o BPM e os ajustes.
#[derive(Params)]
pub struct PluginParams {
    #[persist = "sampler_state"]
    state: Arc<Mutex<PersistState>>,
}

impl Default for Mp4ToTimeline {
    fn default() -> Self {
        let persist = Arc::new(Mutex::new(PersistState::default()));
        let shared = Shared::new(persist.clone());
        // Toques dos pads vindos do celular (UDP) vão direto para a thread de áudio.
        if let Some(l) = link() {
            let sh = shared.clone();
            l.set_pad_handler(std::sync::Arc::new(move |idx: u8, on: bool| {
                let key = mp4_to_timeline_core::sampler::BASE_NOTE.saturating_add(idx);
                if on {
                    sh.pad_press(key);
                } else {
                    sh.pad_release(key);
                }
            }));
            // Pedido PEAKS do celular: a onda sai do banco atual (o que a GUI mostra).
            let sh_peaks = shared.clone();
            l.set_peaks_provider(std::sync::Arc::new(move || {
                sh_peaks
                    .bank()
                    .map(|b| b.slice_peaks(phone_link::PEAK_COLUMNS))
                    .unwrap_or_default()
            }));
        }
        Self {
            params: Arc::new(PluginParams { state: persist }),
            window_state: EguiEditorState::from_size(LogicalSize::new(980.0, 700.0), 1.0),
            editor_state: Arc::new(Mutex::new(EditorState::new(shared.clone()))),
            shared,
            // Pasta desta DLL (onde o ffmpeg.exe fica), NÃO a pasta do exe do host.
            plugin_dir: updater::dll_path()
                .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                .unwrap_or_default(),
            sampler: Sampler::new(),
            local_bank: None,
            local_version: u64::MAX,
            sample_rate: 48_000.0,
        }
    }
}

impl Mp4ToTimeline {
    /// Pega o banco novo se a GUI/loader publicou um. Nunca espera.
    fn sync_bank(&mut self) {
        let v = self.shared.bank_version();
        if v == self.local_version {
            return;
        }
        if let Some(new) = self.shared.try_bank() {
            let same_samples = match (&self.local_bank, &new) {
                (Some(a), Some(b)) => Arc::ptr_eq(&a.samples, &b.samples),
                _ => false,
            };
            if !same_samples {
                self.sampler.kill_all();
            }
            self.local_bank = new;
            self.local_version = v;
        }
    }
}

/// Renderiza `[a, b)` separando cada pad na sua saida. Sem saida extra (layout
/// so com a geral), o que iria para ela cai na principal para nao sumir som.
fn render_segment(
    sampler: &mut Sampler,
    bank: &SampleBank,
    left: &mut [f32],
    right: &mut [f32],
    aux: &mut [Buffer],
    a: usize,
    b: usize,
) {
    let cap = sampler.capacity().max(1);
    let mut pos = a;
    while pos < b {
        let n = (b - pos).min(cap);
        sampler.render_buses(bank, n);
        let (ml, mr) = sampler.bus(0);
        for i in 0..n {
            left[pos + i] += ml[i];
            right[pos + i] += mr[i];
        }
        for k in 0..mp4_to_timeline_core::sampler::AUX_OUTS {
            let (al, ar) = sampler.bus(k + 1);
            match aux.get_mut(k).map(|buf| buf.as_slice()) {
                Some(ch) if ch.len() >= 2 => {
                    for i in 0..n {
                        ch[0][pos + i] += al[i];
                        ch[1][pos + i] += ar[i];
                    }
                }
                _ => {
                    for i in 0..n {
                        left[pos + i] += al[i];
                        right[pos + i] += ar[i];
                    }
                }
            }
        }
        pos += n;
    }
}

impl Plugin for Mp4ToTimeline {
    const NAME: &'static str = "MP4 to Timeline";
    const VENDOR: &'static str = "subsolo";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    // Instrumento: sem entrada de áudio, saída estéreo, entrada MIDI.
    // Primeiro layout: saida geral + 8 saidas extras (cada pad escolhe a sua, e o
    // usuario liga cada saida a um canal do mixer no host). Segundo: so a geral.
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: None,
            main_output_channels: std::num::NonZeroU32::new(2),
            aux_output_ports: &[new_nonzero_u32(2); mp4_to_timeline_core::sampler::AUX_OUTS],
            names: PortNames {
                main_output: Some("Geral"),
                aux_outputs: &["Saida 1", "Saida 2", "Saida 3", "Saida 4", "Saida 5", "Saida 6", "Saida 7", "Saida 8"],
                ..PortNames::const_default()
            },
            ..AudioIOLayout::const_default()
        },
        AudioIOLayout {
            main_input_channels: None,
            main_output_channels: std::num::NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
    ];

    const MIDI_INPUT: MidiConfig = MidiConfig::Basic;

    type SysExMessage = ();
    type BackgroundTask = ();
    type Editor = EguiEditor<Mp4Gui>;

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        install_crash_log();
        static CHECK_ONCE: std::sync::Once = std::sync::Once::new();
        CHECK_ONCE.call_once(updater::spawn_check);
        let _ = link();
        create_egui_editor(
            self.window_state.clone(),
            RepaintNotifier::default(),
            EguiNiceSettings::default().with_tile("MP4 to Timeline"),
            Mp4Gui {
                state: self.editor_state.clone(),
                shared: self.shared.clone(),
                plugin_dir: self.plugin_dir.clone(),
                _gui_ctx: None,
            },
        )
    }

    fn activate(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl ActivateContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        self.sampler.prepare(buffer_config.max_buffer_size as usize);
        // O host acabou de restaurar o projeto: copia os ajustes e reabre o WAV.
        self.shared.load_from_persist();
        loader::spawn_restore(self.shared.clone());
        true
    }

    fn reset(&mut self) {
        self.sampler.kill_all();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        if let Some(tempo) = context.transport().tempo {
            self.shared.set_host_bpm(tempo);
        }
        self.sync_bank();

        let frames = buffer.samples();
        let out = buffer.as_slice();
        if out.len() < 2 {
            return ProcessStatus::Normal;
        }
        for ch in out.iter_mut() {
            ch.fill(0.0);
        }
        for buf in aux.outputs.iter_mut() {
            for ch in buf.as_slice().iter_mut() {
                ch.fill(0.0);
            }
        }

        let Some(bank) = self.local_bank.as_ref() else {
            while context.next_event().is_some() {}
            return ProcessStatus::Normal;
        };
        let params = self.shared.voice_params(self.sample_rate);
        let host_sr = self.sample_rate;
        let (left, right) = out.split_at_mut(1);
        let left: &mut [f32] = &mut *left[0];
        let right: &mut [f32] = &mut *right[0];

        // Pads da interface: entram no começo do bloco, pelo mesmo caminho do MIDI.
        let sampler = &mut self.sampler;
        self.shared.drain_pads(|key, down| {
            if down {
                // Usa os ajustes do pad (attack, release, EQ, volume), não os padrões.
                let pad = self.shared.pad_params((key - mp4_to_timeline_core::sampler::BASE_NOTE) as usize);
                // Manda a nota também para o host, para gravar no piano roll do FL.
                let _ = context.try_send_event(NoteEvent::NoteOn {
                    timing: 0,
                    voice_id: nice_plug::midi::VoiceID::Wildcard,
                    channel: nice_plug::midi::Channel::Number(0),
                    key: nice_plug::midi::Key::Number(key),
                    velocity: 0.9,
                });
                match mp4_to_timeline_core::sampler::pad_bank((key - mp4_to_timeline_core::sampler::BASE_NOTE) as usize) {
                    Some(own) => sampler.note_on_own(own, key, 0.9, host_sr, &params, &pad),
                    None => sampler.note_on_pad(bank, key, 0.9, host_sr, &params, &pad),
                }
            } else {
                let _ = context.try_send_event(NoteEvent::NoteOff {
                    timing: 0,
                    voice_id: nice_plug::midi::VoiceID::Wildcard,
                    channel: nice_plug::midi::Channel::Number(0),
                    key: nice_plug::midi::Key::Number(key),
                    velocity: 0.0,
                });
                sampler.note_off(key, &params);
            }
        });

        // Notas MIDI com precisão de amostra.
        let mut pos = 0usize;
        while let Some(event) = context.next_event() {
            let at = (event.timing() as usize).min(frames);
            if at > pos {
                render_segment(sampler, bank, left, right, &mut *aux.outputs, pos, at);
                pos = at;
            }
            match event {
                NoteEvent::NoteOn { key, velocity, .. } => {
                    if let Some(k) = key.number() {
                        let k2 = self.shared.remap_key(k);
                        let pad = self.shared.pad_params(k2.saturating_sub(mp4_to_timeline_core::sampler::BASE_NOTE) as usize);
                        match mp4_to_timeline_core::sampler::pad_bank(k2.saturating_sub(mp4_to_timeline_core::sampler::BASE_NOTE) as usize) {
                            Some(own) => sampler.note_on_own(own, k2, velocity, host_sr, &params, &pad),
                            None => sampler.note_on_pad(bank, k2, velocity, host_sr, &params, &pad),
                        }
                    }
                }
                NoteEvent::NoteOff { key, .. } => {
                    if let Some(k) = key.number() {
                        sampler.note_off(self.shared.remap_key(k), &params);
                    }
                }
                _ => {}
            }
        }
        if pos < frames {
            render_segment(sampler, bank, left, right, &mut *aux.outputs, pos, frames);
        }
        // Alimenta o visualizador (FFT) da interface com o que está saindo.
        mp4_to_timeline_core::scope::push_block(left, right);
        ProcessStatus::Normal
    }
}

pub struct Mp4Gui {
    state: Arc<Mutex<EditorState>>,
    shared: Arc<Shared>,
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
        // Vídeo vindo do celular: carrega em segundo plano, sem travar o desenho.
        if let Some(link) = link() {
            if let Some(path) = link.take_received().pop() {
                loader::spawn_load_video(self.shared.clone(), self.plugin_dir.clone(), path);
            }
            let ip = phone_link::local_ip().map(|i| i.to_string()).unwrap_or_else(|| "?".into());
            ui.weak(format!(
                "Celular: app MP4 to Timeline -> {}:{} | codigo de pareamento {} | {}",
                ip,
                link.tcp_port(),
                link.code(),
                link.status()
            ));
        }
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.ui(ui, &self.plugin_dir);
    }
}

impl Vst3Plugin for Mp4ToTimeline {
    // 16 bytes exatos e únicos deste plugin (não mudar depois de publicado).
    const VST3_CLASS_ID: [u8; 16] = *b"MP4ToTimeline001";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Sampler];
}

nice_export_vst3!(Mp4ToTimeline);

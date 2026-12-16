//! Interface do sampler: waveform com marcadores, pads 4x4, BPM e ajustes.
//!
//! O plugin NÃO toca áudio por conta própria: pads e cliques na waveform
//! viram pedidos para a thread de áudio (`Shared::pad_press`), que renderiza
//! pelo mesmo caminho das notas MIDI — o som sai pelo mixer do FL Studio.

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use mp4_to_timeline_core::dsp::{PadParams, EQ_HIGH_HZ, EQ_LOW_HZ, EQ_MID_HZ};
use mp4_to_timeline_core::sampler::{note_name, SampleBank, BASE_NOTE};
use mp4_to_timeline_core::slicer::{self, MAX_SLICES, MIN_SLICE_FRAMES};
use mp4_to_timeline_core::stretch::{self, Algo, PRESETS};

/// Tema da interface: false = escuro (padrão), true = claro.
pub static LIGHT_THEME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
use std::path::Path;
use std::sync::Arc;

use crate::shared::{Shared, PAD_COUNT};
use crate::{loader, updater};

const ZOOM_STEP: f32 = 1.15;
const MIN_VISIBLE_FRAMES: usize = 512;
const PAD_COLUMNS: usize = 44;

const ACCENT: Color32 = Color32::from_rgb(90, 200, 230);

// Curva do EQ no mini editor.
const EQ_W: f32 = 240.0;
const EQ_H: f32 = 90.0;
const EQ_F_MIN: f64 = 40.0;
const EQ_F_MAX: f64 = 16_000.0;
const EQ_DB: f32 = 12.0;

/// Aproximação visual da resposta do EQ: shelf nos graves, pico nos médios e
/// shelf nos agudos. O áudio usa os filtros reais do core; isto só desenha a curva.
/// Espectro em tempo real atrás da curva do EQ (barras por faixa de frequência).
/// Usa as últimas amostras do motor, com janela Hann e um DFT por faixa.
fn draw_spectrum(painter: &egui::Painter, rect: Rect) {
    const N: usize = 1024;
    const BINS: usize = 48;
    const SR: f64 = 48_000.0;
    let mut buf = [0.0f32; N];
    mp4_to_timeline_core::scope::snapshot(&mut buf);
    for (i, s) in buf.iter_mut().enumerate() {
        let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (N as f32 - 1.0)).cos();
        *s *= w;
    }
    let span = EQ_F_MAX.log2() - EQ_F_MIN.log2();
    for b in 0..BINS {
        let t0 = b as f64 / BINS as f64;
        let t1 = (b + 1) as f64 / BINS as f64;
        let f = 2f64.powf(EQ_F_MIN.log2() + (t0 + t1) * 0.5 * span);
        let k = (f * N as f64 / SR).round() as usize;
        if k == 0 || k >= N / 2 {
            continue;
        }
        let (mut re, mut im) = (0.0f32, 0.0f32);
        let w = -2.0 * std::f32::consts::PI * k as f32 / N as f32;
        for (n, s) in buf.iter().enumerate() {
            let a = w * n as f32;
            re += s * a.cos();
            im += s * a.sin();
        }
        let mag = (re * re + im * im).sqrt() / N as f32 * 2.0;
        let db = 20.0 * mag.max(1e-6).log10();
        let level = ((db + 90.0) / 90.0).clamp(0.0, 1.0);
        let x0 = rect.left() + t0 as f32 * rect.width();
        let x1 = rect.left() + t1 as f32 * rect.width();
        let top = rect.bottom() - level * rect.height();
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(x0 + 0.5, top), Pos2::new(x1 - 0.5, rect.bottom())),
            0.0,
            Color32::from_rgba_unmultiplied(90, 200, 230, 60),
        );
    }
}

/// Decodifica o arquivo do pad em segundo plano (WAV direto; MP3, M4A, FLAC, OGG etc.
/// pelo ffmpeg) e registra como sample proprio do slice `slot`.
fn load_pad_sample(path: &std::path::Path, slot: usize, shared: &Arc<Shared>) {
    let path = path.to_path_buf();
    let shared = shared.clone();
    std::thread::spawn(move || {
        use mp4_to_timeline_core::audio_extract as ax;
        let via_ffmpeg = |p: &std::path::Path| {
            let dir = crate::updater::dll_path().and_then(|d| d.parent().map(|d| d.to_path_buf())).unwrap_or_default();
            ax::extract_audio(&ax::locate_ffmpeg(&dir), p)
        };
        let is_wav = path.extension().map_or(false, |e| e.eq_ignore_ascii_case("wav"));
        let decoded = if is_wav { ax::read_wav(&path).or_else(|_| via_ffmpeg(&path)) } else { via_ffmpeg(&path) };
        match decoded {
            Ok(a) => {
                let ch = a.channels.max(1);
                let frames = a.samples.len() / ch;
                if frames == 0 {
                    shared.set_status(format!("pad {}: arquivo sem audio", slot + 1));
                    return;
                }
                let bank = SampleBank {
                    samples: Arc::new(a.samples),
                    channels: ch,
                    sample_rate: a.sample_rate,
                    slices: vec![mp4_to_timeline_core::slicer::Slice { start: 0, end: frames }],
                };
                mp4_to_timeline_core::sampler::set_pad_bank(slot, Some(Arc::new(bank)));
                let t = shared.pad_trim(slot);
                if t != [0.0, 1.0] {
                    mp4_to_timeline_core::sampler::set_pad_trim(slot, t[0], t[1]);
                }
                shared.set_status(format!("sample carregado no pad {}", slot + 1));
            }
            Err(e) => {
                log::warn!("sample do pad {} nao carregou: {e}", slot + 1);
                shared.set_status(format!("Erro: o sample do pad {} nao carregou ({e})", slot + 1));
            }
        }
    });
}
/// Copia um arquivo de áudio para a pasta do plugin, como sample próprio do pad `slot`.
fn copy_pad_sample(src: &std::path::Path, slot: usize) -> Result<std::path::PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("MP4ToTimeline")
        .join("pads");
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let name = src
        .file_name()
        .ok_or_else(|| "nome de arquivo inválido".to_string())?
        .to_string_lossy()
        .to_string();
    let dest = base.join(format!("pad{:02}_{}", slot + 1, name));
    std::fs::copy(src, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

fn eq_curve_db(p: &PadParams, f: f64) -> f32 {
    let mut total = 0.0f64;
    for i in 0..3 {
        let f0 = p.eq_freq[i] as f64;
        let g = match i {
            0 => p.eq_low_db,
            1 => p.eq_mid_db,
            _ => p.eq_high_db,
        } as f64;
        total += match p.eq_kind[i] {
            1 => g / (1.0 + (f / f0).powi(2)),
            2 => {
                let r = (f / f0).powi(2);
                g * r / (1.0 + r)
            }
            _ => {
                let q = if i == 1 { p.eq_q as f64 } else { 0.7 };
                let x = (f / f0).log2() * q;
                g * (-2.0 * x * x).exp()
            }
        };
    }
    total as f32
}
const MARKER: Color32 = Color32::from_rgb(255, 170, 60);

#[derive(Clone, Copy, PartialEq)]
enum SliceMode {
    Transients,
    Grid,
    Even,
}

/// (rótulo, batidas por slice)
const GRID_DIVS: [(&str, f64); 5] = [
    ("1 compasso", 4.0),
    ("1/2 compasso", 2.0),
    ("1 batida", 1.0),
    ("1/2 batida", 0.5),
    ("1/4 de batida", 0.25),
];

pub struct EditorState {
    shared: Arc<Shared>,
    bank: Option<Arc<SampleBank>>,
    seen_version: u64,

    view_start: usize,
    view_end: usize,
    peak_cache: Option<((usize, usize, usize, usize, usize), Vec<f32>)>,
    pad_peaks: Vec<Vec<f32>>,

    selected: Option<usize>,
    page: usize,
    pad_pressed: Vec<bool>,
    /// Modo "reordenar pads": arrastar um pad para outro troca os dois de lugar.
    reorder_mode: bool,
    /// Modo "editar layout": arrastar um módulo para outro troca os dois de lugar.
    layout_edit: bool,
    /// Slot de onde começou o arraste de um módulo.
    drag_slot: Option<usize>,
    /// Samples próprios já carregados do projeto (feito uma vez ao abrir).
    pads_loaded: bool,
    /// Bloco que está sendo arrastado pelo título (para o "grude" ao soltar).
    glue_key: Option<String>,
    /// Retângulo do bloco antes de começar a arrastar (para trocar com quem estiver no destino).
    drag_origin: Option<[f32; 4]>,
    /// Onde começa a área dos blocos (medido a cada quadro), para encaixar as vagas certinho.
    blocks_origin: [f32; 2],
    /// Posição do pad que começou a ser arrastado.
    drag_from: Option<usize>,
    key_held: Vec<bool>,
    learning: Option<usize>,
    wave_audition: Option<usize>,

    mode: SliceMode,
    sensitivity: f32,
    grid_div: usize,
    even_n: usize,
    stretch_algo: Algo,
    /// Índice em PRESETS; PRESETS.len() = "Custom".
    stretch_preset: usize,
    custom_bars: u32,
    custom_beats: f64,
    stretch_popup_open: bool,
}

impl EditorState {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            bank: None,
            seen_version: u64::MAX,
            view_start: 0,
            view_end: 0,
            peak_cache: None,
            pad_peaks: Vec::new(),
            selected: None,
            page: 0,
            pad_pressed: vec![false; PAD_COUNT],
            reorder_mode: false,
            layout_edit: false,
            drag_slot: None,
            pads_loaded: false,
            glue_key: None,
            drag_origin: None,
            blocks_origin: [0.0, 0.0],
            drag_from: None,
            key_held: vec![false; PAD_COUNT],
            learning: None,
            wave_audition: None,
            mode: SliceMode::Transients,
            sensitivity: 0.5,
            grid_div: 3,
            even_n: 16,
            stretch_algo: Algo::Modern,
            stretch_preset: 2,
            custom_bars: 1,
            custom_beats: 0.0,
            stretch_popup_open: false,
        }
    }

    fn reset_view(&mut self) {
        self.view_start = 0;
        self.view_end = self.bank.as_ref().map(|b| b.total_frames()).unwrap_or(0).max(1);
    }

    /// Puxa o banco novo (carregado em segundo plano ou editado) para a GUI.
    fn sync_bank(&mut self) {
        let v = self.shared.bank_version();
        if v == self.seen_version {
            return;
        }
        self.seen_version = v;
        let new = self.shared.bank();
        let samples_changed = match (&self.bank, &new) {
            (Some(a), Some(b)) => !Arc::ptr_eq(&a.samples, &b.samples),
            (None, None) => false,
            _ => true,
        };
        self.bank = new;
        if samples_changed {
            self.peak_cache = None;
            self.selected = None;
            self.page = 0;
            self.reset_view();
        }
        let n = self.bank.as_ref().map(|b| b.slices.len()).unwrap_or(0);
        if self.selected.map_or(false, |s| s >= n) {
            self.selected = None;
        }
        self.rebuild_pad_peaks();
    }

    fn rebuild_pad_peaks(&mut self) {
        self.pad_peaks.clear();
        let Some(bank) = &self.bank else { return };
        let total = bank.total_frames();
        for sl in &bank.slices {
            let mut p = column_peaks(&bank.samples, bank.channels.max(1), sl.start, sl.len(), PAD_COLUMNS, total);
            let max = p.iter().cloned().fold(0.001f32, f32::max);
            for v in p.iter_mut() {
                *v /= max;
            }
            self.pad_peaks.push(p);
        }
    }

    // ======================= desenho principal =======================

    pub fn ui(&mut self, ui: &mut Ui, plugin_dir: &Path) {
        // Escala da interface (DPI): vale para a janela toda e fica salva no projeto.
        let scale = self.shared.ui_scale();
        if (ui.ctx().zoom_factor() - scale).abs() > 1e-3 {
            ui.ctx().set_zoom_factor(scale);
        }
        self.sync_bank();
        // Ctrl+S: o layout já fica salvo no projeto; o atalho confirma isso na barra de status.
        if ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            self.shared.set_status("Layout salvo no projeto.");
        }
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            self.draw_top_bar(ui, plugin_dir);
            ui.add_space(4.0);
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                self.draw_bpm_row(ui);
                ui.separator();
                self.draw_slice_row(ui);
            });
            ui.add_space(4.0);

            // Módulos como blocos flutuantes: arrasta pela barra do título, redimensiona pelo canto.
            self.draw_blocks(ui);
        });
        // Status, BPM do host e carregamento chegam de outras threads.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
    /// Cada módulo é um bloco flutuante: arrasta pelo título, redimensiona pelo canto.
    /// Organiza os blocos visíveis lado a lado, em linhas, sem sobreposição.
    fn arrange_blocks(&mut self) {
        let keys = ["wave", "ajustes", "pads", "editor"];
        let defaults = [[620.0f32, 340.0], [380.0, 520.0], [620.0, 300.0], [420.0, 460.0]];
        let (mut x, mut y, mut row_h) = (12.0f32, 150.0f32, 0.0f32);
        for (i, key) in keys.iter().enumerate() {
            if !self.shared.module_visible(key) {
                continue;
            }
            let (w, h) = match self.shared.block_rect(key) {
                Some(r) => (r[2], r[3]),
                None => (defaults[i][0], defaults[i][1]),
            };
            if x + w > 960.0 && x > 12.0 {
                x = 12.0;
                y += row_h + 12.0;
                row_h = 0.0;
            }
            self.shared.set_block_rect(key, [x, y, w, h]);
            x += w + 12.0;
            row_h = row_h.max(h);
        }
    }

    /// Conteúdo de cada bloco (cada módulo desenha o que é seu).
    fn block_body(&mut self, ui: &mut Ui, key: &str) {
        match key {
            "wave" => {
                let w = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 210.0), Sense::hover());
                self.draw_waveform(ui, rect);
                if let Some(sel) = self.selected {
                    let mut p = self.shared.pad_params(sel);
                    let mut ch = false;
                    ui.horizontal(|ui| {
                        ch |= Self::knob(ui, &mut p.attack_ms, 0.0..=500.0, "Attack");
                        ch |= Self::knob(ui, &mut p.release_ms, 0.0..=2000.0, "Release");
                    });
                    if ch {
                        self.shared.set_pad_params(sel, p);
                    }
                }
            }
            "ajustes" => {
                self.draw_settings(ui);
                self.draw_stretch(ui);
            }
            "editor" => self.draw_pad_editor(ui),
            _ => self.draw_pads(ui),
        }
    }

    /// Moldura de um bloco: posição fixa (Area), arrastar pelo título, redimensionar pelo canto,
    /// encaixe na grade ao soltar. Retorna false se o bloco foi fechado pelo X.
    fn block_chrome(
        &mut self,
        ui: &mut Ui,
        key: &str,
        title: &str,
        default: [f32; 4],
        body: fn(&mut Self, &mut Ui, &str),
    ) -> bool {
        let mut r = self.shared.block_rect(key).unwrap_or(default);
        let mut open = true;
        egui::Area::new(egui::Id::new(("bloco", key)))
            .fixed_pos([r[0], r[1]])
            .order(egui::Order::Middle)
            .show(ui.ctx(), |ui| {
                egui::Frame::window(ui.style()).show(ui, |ui| {
                    ui.set_width(r[2] - 16.0);
                    ui.set_height(r[3] - 16.0);
                    // Barra do título inteira arrasta o bloco (não só o texto). O "x" fecha.
                    let (tr, tresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::click_and_drag());
                    ui.painter().text(
                        tr.left_center() + Vec2::new(6.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        title,
                        egui::FontId::proportional(13.0),
                        Color32::from_gray(225),
                    );
                    let close = egui::Rect::from_min_size(tr.right_top() + Vec2::new(-24.0, 2.0), Vec2::new(20.0, 18.0));
                    let cresp = ui.interact(close, egui::Id::new(("fechar", key)), Sense::click());
                    ui.painter().text(
                        close.center(),
                        egui::Align2::CENTER_CENTER,
                        "x",
                        egui::FontId::proportional(13.0),
                        Color32::from_gray(170),
                    );
                    if cresp.clicked() {
                        open = false;
                    }
                    if tresp.dragged() {
                        self.glue_key = Some(key.to_string());
                        if self.drag_origin.is_none() {
                            self.drag_origin = Some(r);
                        }
                        let d = tresp.drag_delta();
                        r[0] += d.x;
                        r[1] += d.y;
                    }
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_height((r[3] - 60.0).max(20.0));
                        body(self, ui, key);
                    });
                    // Alça de redimensionar no canto inferior direito.
                    let (hr, hresp) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::drag());
                    ui.painter().line_segment(
                        [hr.right_bottom() - Vec2::new(10.0, 2.0), hr.right_bottom() - Vec2::new(2.0, 10.0)],
                        Stroke::new(1.5, Color32::from_gray(140)),
                    );
                    if hresp.dragged() {
                        self.glue_key = Some(key.to_string());
                        if self.drag_origin.is_none() {
                            self.drag_origin = Some(r);
                        }
                        let d = hresp.drag_delta();
                        r[2] = (r[2] + d.x).max(180.0);
                        r[3] = (r[3] + d.y).max(90.0);
                    }
                });
            });
        // Ao soltar o bloco arrastado: vai para a vaga mais próxima (trocando com quem estiver lá).
        let mut glued = false;
        if ui.input(|i| i.pointer.any_released()) && self.glue_key.as_deref() == Some(key) {
            self.glue_key = None;
            r = self.glue(key, r, ui.ctx().content_rect());
            glued = true;
        }
        // Sem vaga (ex.: ao redimensionar), encaixe na grade, se o encaixe magnético estiver ligado.
        if !glued && self.shared.layout_snap() && ui.input(|i| i.pointer.any_released()) {
            r = [Self::snap_grid(r[0]), Self::snap_grid(r[1]), Self::snap_grid(r[2]), Self::snap_grid(r[3])];
        }
        self.shared.set_block_rect(key, r);
        open
    }

    /// Vagas do layout, calculadas pelo tamanho da janela: 0 = Waveform (cima-esq), 1 = Ajustes (cima-dir),
    /// 2 = Pads (baixo-esq), 3 = Editor (baixo-dir). Funciona em qualquer DPI/escala.
    /// Vagas em uso: se o usuário salvou um layout para esta escala, usa o dele; senão, o padrão.
    fn slots(&self, o: [f32; 2]) -> [[f32; 4]; 4] {
        let key = (self.shared.ui_scale() * 100.0).round() as u32;
        if let Some(rel) = self.shared.layout_preset_for(key) {
            return rel.map(|r| [r[0] + o[0], r[1] + o[1], r[2], r[3]]);
        }
        Self::slot_rects(egui::Rect::NOTHING, o)
    }

    fn slot_rects(_sr: egui::Rect, o: [f32; 2]) -> [[f32; 4]; 4] {
        // Medidas em pontos do tamanho padrão (escala 100%). O egui escala tudo junto com o DPI,
        // então as vagas ficam proporcionais em qualquer escala.
        let g = 12.0;
        let (x0, y0) = (o[0], o[1]);
        let (wave_w, wave_h) = (565.0, 305.0);
        let ajustes_w = 390.0;
        let pads_w = 228.0;
        let bottom_h = 364.0;
        let total_w = wave_w + g + ajustes_w;
        let y2 = y0 + wave_h + g;
        [
            [x0, y0, wave_w, wave_h],
            [x0 + wave_w + g, y0, ajustes_w, wave_h],
            [x0, y2, pads_w, bottom_h],
            [x0 + pads_w + g, y2, total_w - pads_w - g, bottom_h],
        ]
    }

    /// Solta o bloco numa vaga: vai para a vaga mais próxima do centro dele. Se a vaga estava
    /// ocupada por outro bloco, esse outro vai para a vaga de onde o arrastado saiu (troca).
    fn glue(&mut self, key: &str, r: [f32; 4], sr: egui::Rect) -> [f32; 4] {
        const KEYS: [&str; 4] = ["wave", "ajustes", "pads", "editor"];
        let slots = self.slots(self.blocks_origin);
        let (cx, cy) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        let mut best = 0usize;
        let mut best_d = f32::MAX;
        for (i, s) in slots.iter().enumerate() {
            let d = (s[0] + s[2] / 2.0 - cx).powi(2) + (s[1] + s[3] / 2.0 - cy).powi(2);
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        let target = slots[best];
        let origin = self.drag_origin.take().unwrap_or(r);
        let same = |a: [f32; 4], b: [f32; 4]| (0..4).all(|i| (a[i] - b[i]).abs() < 2.0);
        for k in KEYS {
            if k == key || !self.shared.module_visible(k) {
                continue;
            }
            if let Some(o) = self.shared.block_rect(k) {
                if same(o, target) {
                    self.shared.set_block_rect(k, origin);
                }
            }
        }
        target
    }

    /// Layout pronto (botão no menu): cada bloco vai para a sua vaga.
    fn apply_layout_preset(&mut self, sr: egui::Rect) {
        const KEYS: [&str; 4] = ["wave", "ajustes", "pads", "editor"];
        let slots = self.slots(self.blocks_origin);
        for (i, k) in KEYS.iter().enumerate() {
            self.shared.set_block_rect(k, slots[i]);
            self.shared.set_module_visible(k, true);
        }
    }

    fn draw_blocks(&mut self, ui: &mut Ui) {
        // Mede onde a área dos blocos começa: a posição logo depois da barra de cima.
        let c = ui.cursor().min;
        self.blocks_origin = [c.x, c.y];
        // Se o mouse está solto há tempo, mas o arraste ficou marcado (soltou fora da janela), desmarca.
        // Não na frame do solte: ali o encaixe ainda precisa acontecer.
        if ui.input(|i| !i.pointer.any_down() && !i.pointer.any_released()) {
            self.glue_key = None;
            self.drag_origin = None;
        }
        // Os blocos ficam sempre nas vagas. Se algum estiver fora delas (ex.: tamanho antigo salvo
        // no projeto), volta para a vaga dele. Não mexe enquanto alguém está sendo arrastado.
        if self.glue_key.is_none() {
            let slots = self.slots(self.blocks_origin);
            for (i, k) in ["wave", "ajustes", "pads", "editor"].iter().enumerate() {
                let fora = match self.shared.block_rect(k) {
                    Some(r) => !slots.iter().any(|s| (0..4).all(|j| (r[j] - s[j]).abs() < 2.0)),
                    None => true,
                };
                if fora {
                    self.shared.set_block_rect(k, slots[i]);
                }
            }
        }
        // Ao abrir o projeto: decodifica os samples próprios salvos (uma vez).
        if !self.pads_loaded {
            self.pads_loaded = true;
            for s in 0..PAD_COUNT {
                if let Some(path) = self.shared.pad_sample(s) {
                    if mp4_to_timeline_core::sampler::pad_bank(s).is_none() {
                        load_pad_sample(std::path::Path::new(&path), s, &self.shared);
                    }
                }
            }
        }
        let blocks: [(&str, &str, [f32; 2], [f32; 2]); 4] = [
            ("wave", "Waveform", [12.0, 150.0], [620.0, 340.0]),
            ("ajustes", "Ajustes e stretch", [650.0, 150.0], [380.0, 520.0]),
            ("pads", "Pads", [12.0, 510.0], [620.0, 300.0]),
            ("editor", "Editor de pad", [650.0, 690.0], [420.0, 460.0]),
        ];
        let snap = self.shared.layout_snap();
        let sg = |v: f32| if snap { Self::snap_grid(v) } else { v };
        for (key, title, pos, size) in blocks {
            if !self.shared.module_visible(key) {
                continue;
            }
            // Posição e tamanho salvos no projeto; se não houver, usa o padrão.
            let (pos, size) = match self.shared.block_rect(key) {
                Some(r) => ([r[0], r[1]], [r[2], r[3]]),
                None => (pos, size),
            };
            let open = self.block_chrome(ui, key, title, [pos[0], pos[1], size[0], size[1]], Self::block_body);
            // Fechado pelo X do bloco: esconde e salva. Reabre pelo menu Layout.
            if !open {
                self.shared.set_module_visible(key, false);
            }
        }
        // Botões para reabrir blocos fechados (canto inferior esquerdo da janela).
        let hidden: Vec<(&str, &str)> = blocks
            .iter()
            .filter(|(k, _, _, _)| !self.shared.module_visible(k))
            .map(|(k, t, _, _)| (*k, *t))
            .collect();
        if !hidden.is_empty() {
            egui::Area::new(egui::Id::new("reabrir_blocos"))
                .anchor(egui::Align2::LEFT_BOTTOM, [8.0, -8.0])
                .show(ui.ctx(), |ui| {
                    ui.horizontal(|ui| {
                        for (k, t) in hidden {
                            if ui.button(format!("+ {t}")).clicked() {
                                self.shared.set_module_visible(k, true);
                            }
                        }
                    });
                });
        }
    }

    /// Desenha o módulo que ocupa um slot do layout ("wave", "ajustes" ou "pads").
    /// Em modo de edição, arrastar um slot e soltar em outro troca os dois.
    fn draw_module_slot(&mut self, ui: &mut Ui, name: &str, width: f32, slot: usize) {
        if !self.shared.module_visible(name) {
            return;
        }
        let resp = ui
            .group(|ui| {
                if width > 0.0 {
                    ui.set_width(width);
                }
                match name {
                    "wave" => {
                        let w = if width > 0.0 { width } else { 380.0 };
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w - 16.0, 210.0), Sense::hover());
                        self.draw_waveform(ui, rect);
                        // Knobs de attack e release logo abaixo da waveform, do pad selecionado.
                        if let Some(sel) = self.selected {
                            let mut p = self.shared.pad_params(sel);
                            let mut ch = false;
                            ui.horizontal(|ui| {
                                ch |= Self::knob(ui, &mut p.attack_ms, 0.0..=500.0, "Attack");
                                ch |= Self::knob(ui, &mut p.release_ms, 0.0..=2000.0, "Release");
                            });
                            if ch {
                                self.shared.set_pad_params(sel, p);
                            }
                        }
                        ui.weak("Duplo clique: novo marcador | botão direito no marcador: apagar | roda: zoom | Shift+roda: mover");
                    }
                    "ajustes" => {
                        self.draw_settings(ui);
                        self.draw_stretch(ui);
                    }
                    _ => {
                        ui.vertical(|ui| self.draw_pads(ui));
                    }
                }
            })
            .response;

        if self.layout_edit {
            ui.painter().rect_stroke(resp.rect, 6.0, Stroke::new(2.0, ACCENT), egui::StrokeKind::Outside);
            let r = ui.interact(resp.rect, ui.id().with(("slot", slot)), Sense::drag());
            if r.drag_started() {
                self.drag_slot = Some(slot);
            }
            let released = ui.input(|i| i.pointer.any_released());
            let over = ui.input(|i| i.pointer.interact_pos()).map(|p| resp.rect.contains(p)).unwrap_or(false);
            if let Some(from) = self.drag_slot {
                if released && over && from != slot {
                    self.shared.swap_layout_slots(from, slot);
                    self.drag_slot = None;
                }
            }
            if released {
                self.drag_slot = None;
            }
        }
    }

    fn draw_top_bar(&mut self, ui: &mut Ui, plugin_dir: &Path) {
        ui.horizontal(|ui| {
            if ui.button("Abrir arquivo...").clicked() {
                let shared = self.shared.clone();
                let dir = plugin_dir.to_path_buf();
                std::thread::spawn(move || {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Video e audio", &["mp4", "mov", "mkv", "m4v", "webm", "wav", "mp3", "m4a", "aac", "flac", "ogg"])
                        .pick_file()
                    {
                        loader::spawn_load_video(shared, dir, path);
                    }
                });
            }
            if ui.button("Mostrar WAV").clicked() {
                let wav = self.shared.persist.lock().unwrap_or_else(|p| p.into_inner()).sample_wav.clone();
                if let Some(wav) = wav {
                    reveal_in_explorer(Path::new(&wav));
                }
            }
            ui.menu_button("Layout", |ui| {
                ui.checkbox(&mut self.reorder_mode, "Reordenar pads (arrastar)");
                ui.checkbox(&mut self.layout_edit, "Editar layout (arrastar módulos)");
                let mut snap_on = self.shared.layout_snap();
                if ui.checkbox(&mut snap_on, "Encaixe magnético (grade)").changed() {
                    self.shared.set_layout_snap(snap_on);
                }
                if ui.button("Organizar blocos").clicked() {
                    self.arrange_blocks();
                }
                if ui.button("Layout padrão").clicked() {
                    let sr = ui.ctx().content_rect();
                    self.apply_layout_preset(sr);
                }
                // Calibragem: arrume do seu jeito nesta escala e salve. Vale só para esta escala.
                if ui.button("Salvar layout desta escala").clicked() {
                    let key = (self.shared.ui_scale() * 100.0).round() as u32;
                    let o = self.blocks_origin;
                    let mut rel = [[0.0f32; 4]; 4];
                    for (i, k) in ["wave", "ajustes", "pads", "editor"].iter().enumerate() {
                        if let Some(r) = self.shared.block_rect(k) {
                            rel[i] = [r[0] - o[0], r[1] - o[1], r[2], r[3]];
                        }
                    }
                    self.shared.save_layout_preset(key, rel);
                    self.shared.set_status(format!("layout salvo para a escala {key}%"));
                }
                if ui.button("Apagar layout desta escala").clicked() {
                    let key = (self.shared.ui_scale() * 100.0).round() as u32;
                    self.shared.clear_layout_preset(key);
                    self.shared.set_status(format!("layout da escala {key}% apagado (volta ao padrão)"));
                }
                ui.separator();
                for (key, label) in [("wave", "Waveform"), ("ajustes", "Ajustes e stretch"), ("editor", "Editor de pad"), ("pads", "Pads")] {
                    let mut vis = self.shared.module_visible(key);
                    if ui.checkbox(&mut vis, label).changed() {
                        self.shared.set_module_visible(key, vis);
                    }
                }
            });
            let status = self.shared.status();
            if status.starts_with("Erro") || status.starts_with("Não") {
                ui.colored_label(Color32::from_rgb(255, 120, 100), status);
            } else {
                ui.label(status);
            }
            // Tema claro/escuro (muda na hora; não fica salvo entre aberturas).
        let light = LIGHT_THEME.load(std::sync::atomic::Ordering::Relaxed);
        if ui.button(if light { "Tema: claro" } else { "Tema: escuro" }).clicked() {
            let next = !light;
            LIGHT_THEME.store(next, std::sync::atomic::Ordering::Relaxed);
            ui.ctx().set_visuals(if next { egui::Visuals::light() } else { egui::Visuals::dark() });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Escala: presets prontos (70%, 80%... 200%), como no Serum.
                let cur = self.shared.ui_scale();
                let presets = [0.7f32, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];
                egui::ComboBox::from_id_salt("escala_ui")
                    .selected_text(format!("Escala {:.0}%", cur * 100.0))
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for p in presets {
                            let on = (cur - p).abs() < 0.01;
                            if ui.selectable_label(on, format!("{:.0}%", p * 100.0)).clicked() {
                                self.shared.set_ui_scale(p);
                            }
                        }
                    });
                ui.weak(format!("build {} - {}", updater::build_id(), updater::status()));
            });
        });
        // Pop-up de novidades da versão que vai substituir a atual.
        if let Some((ver, notes)) = updater::pending_notes() {
            let mut open = true;
            egui::Window::new(format!("Novidades da versão {ver}"))
                .id(egui::Id::new("mp4tt_update_notes"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(440.0)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ui.ctx(), |ui| {
                    ui.label(format!(
                        "Versão atual: {} -> nova: {ver}",
                        updater::build_id()
                    ));
                    ui.weak(updater::status());
                    ui.separator();
                    egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                        ui.label(&notes);
                    });
                    ui.separator();
                    if ui.button("OK").clicked() {
                        updater::dismiss_notes();
                    }
                });
            if !open {
                updater::dismiss_notes();
            }
        }
    }

    fn draw_bpm_row(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("BPM da amostra:");
            let mut bpm = self.shared.sample_bpm().unwrap_or(0.0) as f32;
            let resp = ui.add(egui::DragValue::new(&mut bpm).range(0.0..=300.0).speed(0.1).fixed_decimals(2));
            if resp.changed() {
                self.shared.set_sample_bpm((bpm > 0.0).then_some(bpm as f64));
            }
            if ui.button("Detectar").clicked() {
                loader::spawn_detect_bpm(self.shared.clone());
            }
            if ui.button("/2").on_hover_text("Metade do BPM (se detectou o dobro)").clicked() && bpm > 0.0 {
                self.shared.set_sample_bpm(Some(bpm as f64 / 2.0));
            }
            if ui.button("x2").on_hover_text("Dobro do BPM (se detectou a metade)").clicked() && bpm > 0.0 {
                self.shared.set_sample_bpm(Some(bpm as f64 * 2.0));
            }
            ui.separator();
            match self.shared.host_bpm() {
                Some(h) => ui.label(format!("Projeto (FL): {h:.2} BPM")),
                None => ui.weak("Projeto (FL): aguardando o host..."),
            };
            let mut st = self.shared.settings();
            if ui.checkbox(&mut st.sync, "Smart BPM: ajustar ao projeto").changed() {
                self.shared.apply_settings(&st);
            }
            if st.sync {
                let ratio = self.shared.sync_ratio();
                if (ratio - 1.0).abs() > 1e-6 {
                    ui.weak(format!("velocidade x{ratio:.3}"));
                } else {
                    ui.weak("(precisa do BPM da amostra e do projeto)");
                }
            }
        });
    }

    fn draw_slice_row(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Fatiar por:");
            let label = match self.mode {
                SliceMode::Transients => "Transientes",
                SliceMode::Grid => "Grade do BPM",
                SliceMode::Even => "Partes iguais",
            };
            egui::ComboBox::from_id_salt("slice_mode").selected_text(label).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.mode, SliceMode::Transients, "Transientes");
                ui.selectable_value(&mut self.mode, SliceMode::Grid, "Grade do BPM");
                ui.selectable_value(&mut self.mode, SliceMode::Even, "Partes iguais");
            });
            match self.mode {
                SliceMode::Transients => {
                    ui.add(egui::Slider::new(&mut self.sensitivity, 0.0..=1.0).text("sensibilidade"));
                }
                SliceMode::Grid => {
                    egui::ComboBox::from_id_salt("grid_div")
                        .selected_text(GRID_DIVS[self.grid_div].0)
                        .show_ui(ui, |ui| {
                            for (i, (name, _)) in GRID_DIVS.iter().enumerate() {
                                ui.selectable_value(&mut self.grid_div, i, *name);
                            }
                        });
                }
                SliceMode::Even => {
                    ui.add(egui::DragValue::new(&mut self.even_n).range(2..=MAX_SLICES).suffix(" partes"));
                }
            }
            if ui.button("Fatiar").clicked() {
                self.apply_slicing();
            }
            if ui.button("Ver tudo").clicked() {
                self.reset_view();
            }
            let n = self.bank.as_ref().map(|b| b.slices.len()).unwrap_or(0);
            ui.weak(format!("{n} slices (máx. {MAX_SLICES})"));
        });
    }

    fn apply_slicing(&mut self) {
        let Some(bank) = self.bank.clone() else {
            self.shared.set_status("Abra um MP4 primeiro.");
            return;
        };
        let total = bank.total_frames();
        let ch = bank.channels.max(1);
        let markers = match self.mode {
            SliceMode::Transients => {
                slicer::transient_markers(&bank.samples, ch, bank.sample_rate, self.sensitivity, 40.0)
            }
            SliceMode::Even => slicer::even_markers(total, self.even_n),
            SliceMode::Grid => {
                let Some(bpm) = self.shared.sample_bpm() else {
                    self.shared.set_status("Defina o BPM da amostra (Detectar ou digitar) para fatiar pela grade.");
                    return;
                };
                // A grade começa no primeiro ataque, não no silêncio inicial.
                let first = slicer::transient_markers(&bank.samples, ch, bank.sample_rate, 0.8, 40.0)
                    .get(1)
                    .copied()
                    .unwrap_or(0);
                slicer::grid_markers(total, bank.sample_rate, bpm, GRID_DIVS[self.grid_div].1, first)
            }
        };
        let count = markers.len();
        self.shared.apply_markers(&markers);
        self.shared.set_status(if count >= MAX_SLICES {
            format!("Fatiado em {MAX_SLICES} slices (limite). Use uma divisão maior ou diminua a sensibilidade.")
        } else {
            format!("Fatiado em {count} slices.")
        });
    }

    // ======================= waveform =======================

    fn draw_waveform(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, Color32::from_gray(24));
        let Some(bank) = self.bank.clone() else {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Abra um MP4 (botão acima) ou envie do celular",
                FontId::proportional(14.0),
                Color32::from_gray(140),
            );
            return;
        };
        let total = bank.total_frames().max(1);
        let ch = bank.channels.max(1);
        if self.view_end == 0 || self.view_end > total || self.view_start >= self.view_end {
            self.reset_view();
        }

        // ---- zoom (roda) e deslocamento (Shift+roda / roda horizontal) ----
        let hover = ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p));
        if let Some(pos) = hover {
            let (sy, sx, shift) = ui.input(|i| (i.smooth_scroll_delta.y, i.smooth_scroll_delta.x, i.modifiers.shift));
            let view_len = (self.view_end - self.view_start).max(1);
            if shift || sx.abs() > 0.0 {
                let d = if shift { sy } else { sx };
                let delta = (-d / rect.width() * view_len as f32) as isize;
                let max_start = total.saturating_sub(view_len) as isize;
                let new_start = (self.view_start as isize + delta).clamp(0, max_start) as usize;
                self.view_start = new_start;
                self.view_end = new_start + view_len;
            } else if sy.abs() > 0.0 {
                let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                let anchor = self.view_start + (frac * view_len as f32) as usize;
                let new_len = if sy > 0.0 {
                    ((view_len as f32 / ZOOM_STEP) as usize).max(MIN_VISIBLE_FRAMES.min(total))
                } else {
                    ((view_len as f32 * ZOOM_STEP) as usize).min(total)
                };
                let new_start = anchor.saturating_sub((frac * new_len as f32) as usize).min(total.saturating_sub(new_len));
                self.view_start = new_start;
                self.view_end = (new_start + new_len).min(total);
            }
        }

        let vs = self.view_start;
        let vl = (self.view_end - self.view_start).max(1);
        let frame_to_x = move |f: usize| rect.left() + (f.saturating_sub(vs) as f32 / vl as f32) * rect.width();
        let x_to_frame = move |x: f32| vs + (((x - rect.left()) / rect.width()).clamp(0.0, 1.0) * vl as f32) as usize;

        // ---- fundo dos slices ----
        for (i, sl) in bank.slices.iter().enumerate() {
            if sl.end <= vs || sl.start >= vs + vl {
                continue;
            }
            let r = Rect::from_min_max(
                Pos2::new(frame_to_x(sl.start).max(rect.left()), rect.top()),
                Pos2::new(frame_to_x(sl.end).min(rect.right()), rect.bottom()),
            );
            let tint = if self.selected == Some(i) {
                Color32::from_rgba_unmultiplied(90, 200, 230, 55)
            } else if i % 2 == 1 {
                Color32::from_rgba_unmultiplied(255, 255, 255, 10)
            } else {
                Color32::TRANSPARENT
            };
            painter.rect_filled(r, 0.0, tint);
        }

        // ---- ondas (um pico por coluna de pixel) ----
        let px_w = rect.width().max(1.0) as usize;
        let key = (vs, vl, px_w, total, Arc::as_ptr(&bank.samples) as usize);
        let peaks = match &self.peak_cache {
            Some((k, p)) if *k == key => p.clone(),
            _ => {
                let p = column_peaks(&bank.samples, ch, vs, vl, px_w, total);
                self.peak_cache = Some((key, p.clone()));
                p
            }
        };
        let mid_y = rect.center().y;
        let half_h = rect.height() * 0.45;
        for (px, peak) in peaks.iter().enumerate() {
            let x = rect.left() + px as f32;
            painter.line_segment(
                [Pos2::new(x, mid_y - peak * half_h), Pos2::new(x, mid_y + peak * half_h)],
                Stroke::new(1.0, ACCENT),
            );
        }

        // ---- interação: base (tocar/duplo clique) ----
        let base = ui.interact(rect, ui.make_persistent_id("wave_base"), Sense::click_and_drag());

        // ---- com zoom: arrastar com o botão esquerdo desloca a visão (estilo Edge/Edison).
        // Clique sem arrastar continua tocando o slice.
        let zoomed = self.view_end - self.view_start < total;
        let panning = zoomed && base.dragged_by(egui::PointerButton::Primary);
        if panning {
            let view_len = (self.view_end - self.view_start).max(1);
            let delta = (-base.drag_delta().x / rect.width() * view_len as f32).round() as isize;
            let max_start = total.saturating_sub(view_len) as isize;
            let new_start = (self.view_start as isize + delta).clamp(0, max_start) as usize;
            self.view_start = new_start;
            self.view_end = new_start + view_len;
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }

        // ---- marcadores (por cima da base) ----
        let mut new_markers: Option<Vec<usize>> = None;
        let mut marker_hot = false;
        for (i, sl) in bank.slices.iter().enumerate() {
            if sl.start < vs || sl.start > vs + vl {
                continue;
            }
            let x = frame_to_x(sl.start);
            painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.5, MARKER));
            painter.text(
                Pos2::new(x + 3.0, rect.top() + 2.0),
                Align2::LEFT_TOP,
                format!("{}", i + 1),
                FontId::proportional(11.0),
                Color32::from_rgb(255, 205, 130),
            );
            if i == 0 {
                continue; // o primeiro marcador é sempre o frame 0
            }
            let hit = Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(12.0, rect.height()));
            let resp = ui.interact(hit, ui.make_persistent_id(("marker", i)), Sense::click_and_drag());
            if resp.hovered() || resp.dragged() {
                marker_hot = true;
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let mut markers = slicer::markers_from_slices(&bank.slices);
                    let lo = markers[i - 1] + MIN_SLICE_FRAMES;
                    let hi = markers.get(i + 1).map(|n| n.saturating_sub(MIN_SLICE_FRAMES)).unwrap_or(total.saturating_sub(MIN_SLICE_FRAMES));
                    // Arrastar encaixa no cruzamento de zero (sem estalo), como ao criar.
                    let f = slicer::snap_to_zero_crossing(&bank.samples, ch, x_to_frame(pos.x), 64);
                    markers[i] = f.clamp(lo, hi.max(lo));
                    new_markers = Some(markers);
                }
            } else if resp.secondary_clicked() {
                let mut markers = slicer::markers_from_slices(&bank.slices);
                markers.remove(i);
                new_markers = Some(markers);
            }
        }

        // Duplo clique OU Alt+clique: novo corte (marcador) no ponto clicado.
        // Cada slice vai para o próximo pad em sequência (1, 2, 3...).
        let alt = ui.input(|i| i.modifiers.alt);
        if base.double_clicked() || (alt && base.clicked()) {
            if let Some(pos) = base.interact_pointer_pos() {
                let f = slicer::snap_to_zero_crossing(&bank.samples, ch, x_to_frame(pos.x), 64);
                let mut markers = slicer::markers_from_slices(&bank.slices);
                markers.push(f);
                new_markers = Some(markers);
            }
        }

        // ---- tocar o slice enquanto o botão está apertado (sai pelo FL) ----
        let down = base.is_pointer_button_down_on() && !marker_hot && !alt && !panning;
        if down && self.wave_audition.is_none() {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                if let Some(idx) = slicer::slice_at(&bank.slices, x_to_frame(pos.x)) {
                    self.selected = Some(idx);
                    self.wave_audition = Some(idx);
                    self.shared.pad_press(BASE_NOTE + idx as u8);
                }
            }
        }
        if !down {
            if let Some(idx) = self.wave_audition.take() {
                self.shared.pad_release(BASE_NOTE + idx as u8);
            }
        }

        if let Some(m) = new_markers {
            self.shared.apply_markers(&m);
        }
    }

    // ======================= pads =======================

    fn draw_pads(&mut self, ui: &mut Ui) {
        const PER_PAGE: usize = 9;
        let n_slices = self.bank.as_ref().map(|b| b.slices.len()).unwrap_or(0);
        let pages = n_slices.div_ceil(PER_PAGE).max(1);
        if self.page >= pages {
            self.page = pages - 1;
        }
        let keys = self.shared.pad_keys();
        self.handle_keyboard(ui, &keys, n_slices);

        ui.horizontal(|ui| {
            if ui.add_enabled(self.page > 0, egui::Button::new(" < ")).clicked() {
                self.page -= 1;
            }
            ui.label(format!("Pads {}-{}", self.page * PER_PAGE + 1, self.page * PER_PAGE + PER_PAGE));
            if ui.add_enabled(self.page + 1 < pages, egui::Button::new(" > ")).clicked() {
                self.page += 1;
            }
        });
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for row in 0..3 {
            ui.horizontal(|ui| {
                for col in 0..3 {
                    let idx = self.page * PER_PAGE + (2 - row) * 3 + col; // pad 1 embaixo à esquerda
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(84.0, 70.0), Sense::click_and_drag());
                    // `idx` é a posição na tela; `s` é o slice que está nela agora.
                    let s = self.shared.slice_for_pos(idx);
                    let exists = s < n_slices;
                    if self.reorder_mode {
                        if resp.drag_started() {
                            self.drag_from = Some(idx);
                        }
                        let released = ui.input(|i| i.pointer.any_released());
                        let over = ui.input(|i| i.pointer.interact_pos()).map(|p| rect.contains(p)).unwrap_or(false);
                        if let Some(from) = self.drag_from {
                            if released && over && from != idx {
                                self.shared.swap_pad_positions(from, idx);
                                self.drag_from = None;
                            }
                        }
                    }
                    // Arquivo de áudio solto sobre o pad: vira o sample próprio dele.
                    if exists && resp.hovered() {
                        let dropped: Vec<std::path::PathBuf> =
                            ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
                        if let Some(src) = dropped.first() {
                            match copy_pad_sample(src, s) {
                                Ok(dest) => {
                                    self.shared.set_pad_trim(s, [0.0, 1.0]);
                                    self.shared.set_pad_sample(s, Some(dest.display().to_string()));
                                    load_pad_sample(&dest, s, &self.shared);
                                    self.shared.set_status(format!("carregando sample do pad {}...", s + 1));
                                }
                                Err(e) => self.shared.set_status(format!("erro ao guardar sample: {e}")),
                            }
                        }
                    }
                    let learning = self.learning == Some(idx);
                    let mouse = exists && !self.reorder_mode && resp.is_pointer_button_down_on();
                    let pressed = mouse || (exists && self.key_held[idx]);
                    if exists {
                        // Clique direito abre o pop-up do pad: tecla, cor, cut e insert.
                        let mut want_learn = false;
                        let mut new_color: Option<Option<[u8; 3]>> = None;
                        let mut new_group: Option<u8> = None;
                        let cur_color = self.shared.pad_color(s);
                        let cur_group = self.shared.pad_params(s).group;
                        resp.context_menu(|ui| {
                            if ui.button("Inserir tecla").clicked() {
                                want_learn = true;
                                ui.close();
                            }
                            ui.menu_button("Cor", |ui| {
                                let mut c = cur_color.unwrap_or([45, 55, 65]);
                                if ui.color_edit_button_srgb(&mut c).changed() {
                                    new_color = Some(Some(c));
                                }
                                if ui.button("Padrão").clicked() {
                                    new_color = Some(None);
                                    ui.close();
                                }
                            });
                            ui.menu_button("Cut", |ui| {
                                if ui.selectable_label(cur_group == 0, "Sem cut").clicked() {
                                    new_group = Some(0);
                                    ui.close();
                                }
                                for g in 1..=6u8 {
                                    if ui.selectable_label(cur_group == g, format!("Cut {g}")).clicked() {
                                        new_group = Some(g);
                                        ui.close();
                                    }
                                }
                            });
                        });
                        if want_learn {
                            self.learning = Some(idx);
                        }
                        if let Some(c) = new_color {
                            self.shared.set_pad_color(s, c);
                        }
                        if let Some(g) = new_group {
                            let mut p = self.shared.pad_params(s);
                            p.group = g;
                            self.shared.set_pad_params(s, p);
                        }
                    }
                    let fill = if !exists {
                        Color32::from_gray(28)
                    } else if pressed {
                        ACCENT
                    } else if learning {
                        Color32::from_rgb(120, 80, 30)
                    } else if self.selected != Some(s) && self.shared.pad_color(s).is_some() {
                        let [r, g, b] = self.shared.pad_color(s).unwrap_or([45, 55, 65]);
                        Color32::from_rgb(r, g, b)
                    } else if self.selected == Some(s) {
                        Color32::from_rgb(52, 92, 112)
                    } else if resp.hovered() {
                        Color32::from_rgb(62, 74, 86)
                    } else {
                        Color32::from_rgb(45, 55, 65)
                    };
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, 8.0, fill);
                    if exists {
                        let dark = pressed;
                        if let Some(peaks) = self.pad_peaks.get(s) {
                            let mid = rect.center().y + 6.0;
                            let h = (rect.height() - 28.0) / 2.0;
                            let step = (rect.width() - 12.0) / PAD_COLUMNS as f32;
                            let color = if dark { Color32::from_gray(20) } else { Color32::from_rgba_unmultiplied(90, 200, 230, 210) };
                            for (c, p) in peaks.iter().enumerate() {
                                let x = rect.left() + 6.0 + c as f32 * step;
                                painter.line_segment([Pos2::new(x, mid - p * h), Pos2::new(x, mid + p * h)], Stroke::new(1.2, color));
                            }
                        }
                        let tc = if dark { Color32::from_gray(20) } else { Color32::from_gray(215) };
                        painter.text(rect.left_top() + Vec2::new(6.0, 4.0), Align2::LEFT_TOP, format!("{}", idx + 1), FontId::proportional(12.0), tc);
                        let label = if learning {
                            "tecla?".to_string()
                        } else if keys[idx].is_empty() {
                            "-".to_string()
                        } else {
                            keys[idx].clone()
                        };
                        painter.text(rect.right_top() + Vec2::new(-6.0, 4.0), Align2::RIGHT_TOP, label, FontId::proportional(13.0), if learning { Color32::from_rgb(255, 200, 120) } else { tc });
                        painter.text(
                            rect.left_bottom() + Vec2::new(6.0, -3.0),
                            Align2::LEFT_BOTTOM,
                            note_name(BASE_NOTE + idx as u8),
                            FontId::proportional(10.0),
                            Color32::from_gray(140),
                        );
                    }
                    if idx < PAD_COUNT && mouse != self.pad_pressed[idx] {
                        self.pad_pressed[idx] = mouse;
                        let key = BASE_NOTE + idx as u8;
                        if mouse {
                            self.selected = Some(s);
                            self.shared.pad_press(key);
                        } else {
                            self.shared.pad_release(key);
                        }
                    }
                }
            });
        }
        if let Some(l) = self.learning {
            ui.colored_label(Color32::from_rgb(255, 200, 120), format!("Aperte a tecla do pad {} (Esc cancela, Backspace limpa)", l + 1));
        } else {
            ui.weak("Botão direito no pad: escolher a tecla");
        }
    }

    /// Teclado -> pads (tempo real) e modo "aprender tecla".
    fn handle_keyboard(&mut self, ui: &mut Ui, keys: &[String], n_slices: usize) {
        let events = ui.input(|i| i.events.clone());
        let typing = ui.ctx().egui_wants_keyboard_input();
        for ev in events {
            let egui::Event::Key { key, pressed, repeat, .. } = ev else { continue };
            if let Some(idx) = self.learning {
                if pressed && !repeat {
                    match key {
                        egui::Key::Escape => {}
                        egui::Key::Backspace | egui::Key::Delete => self.shared.set_pad_key(idx, ""),
                        k => self.shared.set_pad_key(idx, k.name()),
                    }
                    self.learning = None;
                }
                continue;
            }
            if typing {
                continue;
            }
            let Some(idx) = keys.iter().position(|k| !k.is_empty() && k == key.name()) else { continue };
            if self.shared.slice_for_pos(idx) >= n_slices || repeat {
                continue;
            }
            let note = BASE_NOTE + idx as u8;
            if pressed && !self.key_held[idx] {
                self.key_held[idx] = true;
                self.selected = Some(self.shared.slice_for_pos(idx));
                self.shared.pad_press(note);
            } else if !pressed && self.key_held[idx] {
                self.key_held[idx] = false;
                self.shared.pad_release(note);
            }
        }
    }

    // ======================= ajustes =======================

    /// Controles de stretch: algoritmo, duração (presets ou Custom) e Esticar/Desfazer.
    fn draw_stretch(&mut self, ui: &mut Ui) {
        let Some(bank) = self.bank.clone() else { return };
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Esticar ao tempo");
            if ui.button("Stretch...").clicked() {
                self.stretch_popup_open = true;
            }
        });
        // Pop-up com algoritmos, durações e Esticar/Desfazer.
        let mut open = self.stretch_popup_open;
        egui::Window::new("Esticar ao tempo")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ui.ctx(), |ui| self.stretch_controls(ui, &bank));
        self.stretch_popup_open = open;
    }

    fn stretch_controls(&mut self, ui: &mut Ui, bank: &Arc<SampleBank>) {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("stretch_algo")
                .selected_text(self.stretch_algo.name())
                .show_ui(ui, |ui| {
                    for a in Algo::ALL {
                        ui.selectable_value(&mut self.stretch_algo, a, a.name());
                    }
                });
            ui.weak(self.stretch_algo.hint());
        });
        ui.horizontal_wrapped(|ui| {
            for (i, (label, _)) in PRESETS.iter().enumerate() {
                ui.selectable_value(&mut self.stretch_preset, i, *label);
            }
            ui.selectable_value(&mut self.stretch_preset, PRESETS.len(), "Custom");
        });
        if self.stretch_preset == PRESETS.len() {
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.custom_bars).range(0..=128).suffix(" bar"));
                ui.add(
                    egui::DragValue::new(&mut self.custom_beats)
                        .range(0.0..=3.0)
                        .speed(0.05)
                        .suffix(" beat"),
                );
            });
        }
        let beats = if self.stretch_preset == PRESETS.len() {
            stretch::custom_beats(self.custom_bars, self.custom_beats)
        } else {
            PRESETS[self.stretch_preset].1
        };
        ui.horizontal(|ui| {
            if ui.button("Esticar").clicked() {
                self.apply_stretch(bank, beats);
            }
            if self.shared.can_undo() && ui.button("Desfazer").clicked() {
                self.shared.undo_audio();
            }
        });
    }

    /// Estica o áudio inteiro para `beats` batidas no andamento do host
    /// (ou do sample, ou 120 BPM). Roda em thread própria: não trava a tela.
    fn apply_stretch(&self, bank: &Arc<SampleBank>, beats: f64) {
        let bpm = self.shared.host_bpm().or(self.shared.sample_bpm()).unwrap_or(120.0);
        let ch = bank.channels.max(1);
        let current = bank.samples.len() / ch;
        let target = stretch::target_frames(beats, bpm, bank.sample_rate);
        if target == 0 {
            self.shared.set_status("duracao invalida");
            return;
        }
        let ratio = stretch::ratio_for(current, target);
        let samples = bank.samples.clone();
        let markers = slicer::markers_from_slices(&bank.slices);
        let (channels, sr, algo) = (bank.channels, bank.sample_rate, self.stretch_algo);
        let shared = self.shared.clone();
        self.shared.set_status("esticando...");
        std::thread::spawn(move || {
            let edited = stretch::stretch_all(&samples[..], channels, sr, &markers, algo, ratio);
            shared.replace_audio(edited.samples, &edited.markers, None);
            shared.set_status(format!("esticado para {beats} batidas"));
        });
    }

    /// Curva do EQ de 3 bandas: arraste cada bolinha na vertical; duplo clique zera.
    fn draw_eq_curve(&mut self, ui: &mut Ui, p: &mut PadParams) -> bool {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(EQ_W, EQ_H), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, Color32::from_gray(24));
        // Espectro em tempo real atrás da curva, e repintura rápida pra ele acompanhar.
        draw_spectrum(&painter, rect);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        let span = EQ_F_MAX.log2() - EQ_F_MIN.log2();
        let f_to_x = |f: f64| rect.left() + ((f.log2() - EQ_F_MIN.log2()) / span) as f32 * rect.width();
        let usable = rect.height() * 0.5 - 6.0;
        let db_to_y = |db: f32| rect.center().y - db / EQ_DB * usable;
        let y_to_db = |y: f32| ((rect.center().y - y) / usable * EQ_DB).clamp(-EQ_DB, EQ_DB);

        painter.line_segment(
            [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
            Stroke::new(1.0, Color32::from_gray(70)),
        );
        let pts: Vec<Pos2> = (0..=64)
            .map(|k| {
                let t = k as f64 / 64.0;
                let f = 2f64.powf(EQ_F_MIN.log2() + t * span);
                Pos2::new(rect.left() + t as f32 * rect.width(), db_to_y(eq_curve_db(p, f)))
            })
            .collect();
        painter.add(egui::Shape::line(pts, Stroke::new(1.5, ACCENT)));

        let mut changed = false;
        for i in 0..3usize {
            let mut freq = p.eq_freq[i] as f64;
            let gain = match i {
                0 => &mut p.eq_low_db,
                1 => &mut p.eq_mid_db,
                _ => &mut p.eq_high_db,
            };
            let center = Pos2::new(f_to_x(freq), db_to_y(*gain));
            let hit = Rect::from_center_size(center, Vec2::splat(16.0));
            let resp = ui.interact(hit, ui.make_persistent_id(("eq_band", i)), Sense::click_and_drag());
            if resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    *gain = y_to_db(pos.y);
                    // Arrastar na horizontal muda a frequência (escala log).
                    let t = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
                    freq = 2f64.powf(EQ_F_MIN.log2() + t * span).clamp(EQ_F_MIN, EQ_F_MAX);
                    changed = true;
                }
            }
            // Clique direito troca o tipo da banda: bell -> shelf graves -> shelf agudos.
            if resp.secondary_clicked() {
                p.eq_kind[i] = (p.eq_kind[i] + 1) % 3;
                changed = true;
            }
            // Roda do mouse sobre a banda de médios muda o Q (largura do bell).
            if resp.hovered() && i == 1 {
                let dy = ui.input(|inp| inp.smooth_scroll_delta.y);
                if dy != 0.0 {
                    p.eq_q = (p.eq_q * (1.0 + dy * 0.002)).clamp(0.2, 12.0);
                    changed = true;
                }
            }
            p.eq_freq[i] = freq as f32;

            if resp.double_clicked() {
                *gain = 0.0;
                changed = true;
            }
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            let fill = if resp.hovered() || resp.dragged() { Color32::WHITE } else { ACCENT };
            painter.circle_filled(center, 5.0, fill);
        }
        ui.weak(format!(
            "graves {:+.1} dB | médios {:+.1} dB | agudos {:+.1} dB",
            p.eq_low_db, p.eq_mid_db, p.eq_high_db
        ));
        changed
    }

    /// Mini-editor do pad selecionado: attack, release, pan, tom, EQ de 3 bandas
    /// e stretch só deste slice. Mudanças vão direto para a thread de áudio.
/// Encaixa uma coordenada na grade de 10 px (posição dos blocos).
fn snap_grid(v: f32) -> f32 {
    (v / 10.0).round() * 10.0
}

/// Knob giratório: arrasta para cima/baixo para girar, duplo clique volta ao mínimo.
fn knob(ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, label: &str) -> bool {
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(64.0, 74.0), Sense::click_and_drag());
    let mut changed = false;
    if resp.dragged() {
        let dy = ui.input(|i| i.pointer.delta().y);
        *v = (*v - dy * (hi - lo) / 200.0).clamp(lo, hi);
        changed = true;
    }
    if resp.double_clicked() {
        *v = lo;
        changed = true;
    }
    let t = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
    let c = rect.min + Vec2::new(32.0, 30.0);
    let r = 24.0;
    let painter = ui.painter();
    painter.circle_filled(c, r, Color32::from_rgb(40, 48, 56));
    painter.circle_stroke(c, r, Stroke::new(1.5, Color32::from_gray(90)));
    // Arco de 135° (inferior esquerdo) a 405° (inferior direito), passando por cima.
    let ang = std::f32::consts::PI * (0.75 + 1.5 * t);
    let tip = c + Vec2::new(ang.cos(), ang.sin()) * (r * 0.8);
    painter.line_segment([c, tip], Stroke::new(2.5, ACCENT));
    painter.text(
        rect.min + Vec2::new(32.0, 60.0),
        egui::Align2::CENTER_TOP,
        format!("{label} {:.0}", *v),
        egui::FontId::proportional(11.0),
        Color32::from_gray(180),
    );
    changed
}

    fn draw_pad_editor_if_visible(&mut self, ui: &mut Ui) {
        if self.shared.module_visible("editor") {
            self.draw_pad_editor(ui);
        }
    }

    fn draw_pad_editor(&mut self, ui: &mut Ui) {
        ui.separator();
        // Sempre mostra o bloco do editor, com uma dica quando não há nada para editar.
        let Some(bank) = self.bank.clone() else {
            ui.weak("Editor de pad: abra um arquivo para editar os pads aqui.");
            return;
        };
        let Some(sel) = self.selected.filter(|&s| s < bank.slices.len()) else {
            ui.weak("Editor de pad: clique num pad ou num slice da waveform para editar aqui.");
            return;
        };
        let mut p = self.shared.pad_params(sel);
        let mut changed = false;
        ui.label(format!("Pad {} - ajustes", sel + 1));
        ui.horizontal(|ui| {
            ui.label("Saida");
            let out_label = if p.out == 0 { "Geral".to_string() } else { format!("Saida {}", p.out) };
            egui::ComboBox::from_id_salt(("pad_out", sel))
                .selected_text(out_label)
                .show_ui(ui, |ui| {
                    for o in 0..=mp4_to_timeline_core::sampler::AUX_OUTS as u8 {
                        let name = if o == 0 { "Geral".to_string() } else { format!("Saida {o}") };
                        if ui.selectable_value(&mut p.out, o, name).changed() {
                            changed = true;
                        }
                    }
                })
                .response
                .on_hover_text("Cada saida vira uma porta do plugin no host: ligue-a a um canal do mixer.");
            ui.label("Cor");
            let mut c = self.shared.pad_color(sel).unwrap_or([45, 55, 65]);
            if ui.color_edit_button_srgb(&mut c).changed() {
                self.shared.set_pad_color(sel, Some(c));
            }
            changed |= ui.checkbox(&mut p.loop_on, "Loop").changed();
            // Carregar sample pelo seletor de arquivos (não depende de arrastar do FL).
            if ui.small_button("Carregar sample...").clicked() {
                if let Some(src) = rfd::FileDialog::new()
                    .add_filter("Audio", &["wav", "mp3", "m4a", "aac", "flac", "ogg", "aif", "aiff"])
                    .pick_file()
                {
                    match copy_pad_sample(&src, sel) {
                        Ok(dest) => {
                            self.shared.set_pad_sample(sel, Some(dest.display().to_string()));
                            load_pad_sample(&dest, sel, &self.shared);
                            self.shared.set_status(format!("sample carregado no pad {}", sel + 1));
                        }
                        Err(e) => self.shared.set_status(format!("erro ao carregar sample: {e}")),
                    }
                }
            }
            // Colar sample: pega o arquivo de áudio copiado (Ctrl+C no Explorer ou no FL) e põe no pad.
            if ui
                .small_button("Colar sample")
                .on_hover_text("Copie um arquivo de áudio (Ctrl+C) no Explorer ou no browser do FL e clique aqui")
                .clicked()
            {
                let audio = ["wav", "mp3", "m4a", "aac", "flac", "ogg", "aif", "aiff"];
                let found = crate::clipboard::copied_files().into_iter().find(|p| {
                    p.extension().and_then(|e| e.to_str()).map_or(false, |e| audio.iter().any(|x| x.eq_ignore_ascii_case(e)))
                });
                match found {
                    Some(src) => match copy_pad_sample(&src, sel) {
                        Ok(dest) => {
                            self.shared.set_pad_sample(sel, Some(dest.display().to_string()));
                            load_pad_sample(&dest, sel, &self.shared);
                            self.shared.set_status(format!("sample colado no pad {}", sel + 1));
                        }
                        Err(e) => self.shared.set_status(format!("erro ao colar sample: {e}")),
                    },
                    None => self.shared.set_status("nenhum arquivo de áudio copiado (Ctrl+C no Explorer primeiro)"),
                }
            }
            // Exporta o sample do pad como WAV, para arrastar do Explorer para o FL/timeline.
            if ui.small_button("Exportar WAV...").clicked() {
                match mp4_to_timeline_core::sampler::pad_bank(sel) {
                    Some(bank) => {
                        if let Some(out) = rfd::FileDialog::new()
                            .set_file_name(format!("pad{:02}.wav", sel + 1))
                            .add_filter("WAV", &["wav"])
                            .save_file()
                        {
                            match mp4_to_timeline_core::audio_extract::write_trimmed_wav(
                                &out,
                                &bank.samples[..],
                                bank.channels,
                                bank.sample_rate,
                            ) {
                                Ok(()) => self.shared.set_status(format!("pad {} exportado: {}", sel + 1, out.display())),
                                Err(e) => self.shared.set_status(format!("erro ao exportar: {e}")),
                            }
                        }
                    }
                    None => self.shared.set_status("este pad nao tem sample proprio para exportar"),
                }
            }
            if ui.small_button("Padrao").clicked() {
                self.shared.set_pad_color(sel, None);
            }
            if let Some(path) = self.shared.pad_sample(sel) {
                let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                ui.weak(format!("sample: {name}"));
                if ui.small_button("Remover sample").on_hover_text("Volta a tocar o trecho picotado deste pad").clicked() {
                    self.shared.set_pad_sample(sel, None);
                    mp4_to_timeline_core::sampler::set_pad_bank(sel, None);
                    self.shared.set_pad_trim(sel, [0.0, 1.0]);
                    let _ = std::fs::remove_file(&path);
                    self.shared.set_status(format!("sample do pad {} removido", sel + 1));
                }
            }
        });
        egui::Grid::new("pad_editor").num_columns(2).show(ui, |ui| {
            ui.label("Pan");
            changed |= ui.add(egui::Slider::new(&mut p.pan, -1.0..=1.0)).changed();
            ui.end_row();
            ui.label("Tom");
            changed |= ui.add(egui::Slider::new(&mut p.pitch_st, -12.0..=12.0).suffix(" st")).changed();
            ui.end_row();
            ui.label("Grupo de corte");
            egui::ComboBox::from_id_salt("pad_group")
                .selected_text(if p.group == 0 { "sem grupo".to_string() } else { format!("grupo {}", p.group) })
                .show_ui(ui, |ui| {
                    for g in 0..=8u8 {
                        let label = if g == 0 { "sem grupo".to_string() } else { format!("grupo {g}") };
                        changed |= ui.selectable_value(&mut p.group, g, label).changed();
                    }
                });
            ui.end_row();
        });
        ui.label("EQ 3 bandas (arraste as bolinhas; duplo clique zera)");
        changed |= self.draw_eq_curve(ui, &mut p);
        if changed {
            self.shared.set_pad_params(sel, p);
        }

        // Envelope visual: ataque (subida), sustain e release (queda).
        let (env, _) = ui.allocate_exact_size(Vec2::new(240.0, 56.0), Sense::hover());
        let painter = ui.painter_at(env);
        painter.rect_filled(env, 4.0, Color32::from_gray(24));
        let (l, r, top, bot) = (env.left(), env.right(), env.top() + 6.0, env.bottom() - 4.0);
        let w = r - l;
        let a_x = l + w * (0.02 + 0.38 * (p.attack_ms / 500.0).clamp(0.0, 1.0));
        let s_x = l + w * 0.6;
        let rel_x = (s_x + w * 0.35 * (p.release_ms / 2000.0).clamp(0.0, 1.0)).min(r);
        painter.add(egui::Shape::line(
            vec![Pos2::new(l, bot), Pos2::new(a_x, top), Pos2::new(s_x, top), Pos2::new(rel_x, bot)],
            Stroke::new(1.5, ACCENT),
        ));
        ui.label("Ataque e release (arraste os sliders acima)");

        // Cortar o sample proprio: inicio e fim (a parte fora fica sombreada).
        if self.shared.pad_sample(sel).is_some() {
            let mut trim = self.shared.pad_trim(sel);
            let before = trim;
            ui.horizontal(|ui| {
                ui.label("Cortar sample");
                ui.add(egui::Slider::new(&mut trim[0], 0.0..=1.0).text("inicio").fixed_decimals(3));
                ui.add(egui::Slider::new(&mut trim[1], 0.0..=1.0).text("fim").fixed_decimals(3));
            });
            if trim[1] < trim[0] + 0.002 {
                if trim[0] != before[0] {
                    trim[0] = (trim[1] - 0.002).max(0.0);
                } else {
                    trim[1] = (trim[0] + 0.002).min(1.0);
                }
            }
            if let Some(ob) = mp4_to_timeline_core::sampler::pad_bank(sel) {
                let (pr, _) = ui.allocate_exact_size(Vec2::new(240.0, 40.0), Sense::hover());
                let painter = ui.painter_at(pr);
                painter.rect_filled(pr, 4.0, Color32::from_gray(24));
                let (ch, frames) = (ob.channels.max(1), ob.total_frames());
                let peaks = column_peaks(&ob.samples, ch, 0, frames, 120, frames);
                let (mid, hh) = (pr.center().y, pr.height() * 0.45);
                for (c, pk) in peaks.iter().enumerate() {
                    let x = pr.left() + (c as f32 + 0.5) / 120.0 * pr.width();
                    painter.line_segment([Pos2::new(x, mid - pk * hh), Pos2::new(x, mid + pk * hh)], Stroke::new(1.5, ACCENT));
                }
                let (x0, x1) = (pr.left() + trim[0] * pr.width(), pr.left() + trim[1] * pr.width());
                let shade = Color32::from_rgba_unmultiplied(0, 0, 0, 170);
                painter.rect_filled(Rect::from_min_max(pr.left_top(), Pos2::new(x0, pr.bottom())), 0.0, shade);
                painter.rect_filled(Rect::from_min_max(Pos2::new(x1, pr.top()), pr.right_bottom()), 0.0, shade);
                painter.line_segment([Pos2::new(x0, pr.top()), Pos2::new(x0, pr.bottom())], Stroke::new(1.5, MARKER));
                painter.line_segment([Pos2::new(x1, pr.top()), Pos2::new(x1, pr.bottom())], Stroke::new(1.5, MARKER));
            }
            if trim != before {
                self.shared.set_pad_trim(sel, trim);
                mp4_to_timeline_core::sampler::set_pad_trim(sel, trim[0], trim[1]);
            }
        }

        // Ouvir a sample inteira deste pad (sai pelo FL, como um toque).
        ui.horizontal(|ui| {
            if ui.button("Ouvir sample").clicked() {
                self.shared.pad_press(BASE_NOTE + sel as u8);
            }
        });

        // Stretch só deste pad, com o mesmo algoritmo e duração do painel geral.
        let beats = if self.stretch_preset == PRESETS.len() {
            stretch::custom_beats(self.custom_bars, self.custom_beats)
        } else {
            PRESETS[self.stretch_preset].1
        };
        ui.horizontal(|ui| {
            if ui.button("Esticar este pad").clicked() {
                self.apply_slice_stretch(&bank, sel, beats);
            }
        });
    }

    /// Estica só o slice `idx` para `beats` batidas. Thread própria.
    fn apply_slice_stretch(&self, bank: &Arc<SampleBank>, idx: usize, beats: f64) {
        let bpm = self.shared.host_bpm().or(self.shared.sample_bpm()).unwrap_or(120.0);
        let target = stretch::target_frames(beats, bpm, bank.sample_rate);
        if target == 0 {
            self.shared.set_status("duracao invalida");
            return;
        }
        let markers = slicer::markers_from_slices(&bank.slices);
        let samples = bank.samples.clone();
        let (channels, sr, algo) = (bank.channels, bank.sample_rate, self.stretch_algo);
        let shared = self.shared.clone();
        self.shared.set_status("esticando pad...");
        std::thread::spawn(move || {
            match stretch::stretch_slice(&samples[..], channels, sr, &markers, idx, algo, target) {
                Some(edited) => {
                    shared.replace_audio(edited.samples, &edited.markers, None);
                    shared.set_status("pad esticado");
                }
                None => shared.set_status("nao foi possivel esticar este pad"),
            }
        });
    }

    fn draw_settings(&mut self, ui: &mut Ui) {
        let mut st = self.shared.settings();
        let before = st;
        ui.horizontal(|ui| {
            ui.label("Volume");
            ui.add(egui::Slider::new(&mut st.gain_db, -24.0..=12.0).suffix(" dB").fixed_decimals(1));
        });
        ui.horizontal(|ui| {
            ui.label("Tom   ");
            ui.add(egui::Slider::new(&mut st.pitch_st, -12.0..=12.0).suffix(" st").fixed_decimals(1));
        });
        ui.horizontal(|ui| {
            ui.radio_value(&mut st.gate, false, "Slice inteiro");
            ui.radio_value(&mut st.gate, true, "Segurar nota");
        });
        if st.gate {
            ui.horizontal(|ui| {
                ui.label("Release");
                ui.add(egui::Slider::new(&mut st.release_ms, 1.0..=500.0).suffix(" ms").logarithmic(true));
            });
        }
        if st != before {
            self.shared.apply_settings(&st);
        }

        ui.add_space(8.0);
        if let (Some(bank), Some(sel)) = (&self.bank, self.selected) {
            if let Some(sl) = bank.slices.get(sel) {
                ui.label(format!(
                    "Slice {}  |  nota {}  |  {:.2} s",
                    sel + 1,
                    note_name(BASE_NOTE + sel as u8),
                    sl.len() as f64 / bank.sample_rate.max(1) as f64
                ));
            }
        }
        ui.add_space(4.0);
        ui.weak(format!("Cada slice é uma nota MIDI, a partir de {} ({}).", note_name(BASE_NOTE), BASE_NOTE));
        ui.weak("Desenhe as notas no piano roll do FL para montar o beat.");
        ui.weak("O áudio sai pela saída do plugin no mixer do FL.");
    }
}

/// Um pico (valor absoluto máximo) por coluna, com amostragem em passos para
/// janelas enormes não travarem a interface.
fn column_peaks(samples: &[f32], ch: usize, f_start: usize, f_len: usize, cols: usize, total: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; cols];
    if cols == 0 || f_len == 0 {
        return out;
    }
    for (c, slot) in out.iter_mut().enumerate() {
        let f0 = f_start + c * f_len / cols;
        let f1 = (f_start + (c + 1) * f_len / cols).max(f0 + 1).min(total);
        let stride = (f1.saturating_sub(f0) / 256).max(1);
        let mut peak = 0.0f32;
        let mut f = f0;
        while f < f1 {
            for k in 0..ch {
                if let Some(s) = samples.get(f * ch + k) {
                    peak = peak.max(s.abs());
                }
            }
            f += stride;
        }
        *slot = peak;
    }
    out
}

/// Abre o Explorer com o WAV selecionado.
pub fn reveal_in_explorer(path: &Path) {
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
}

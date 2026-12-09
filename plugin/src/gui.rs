//! Edison-style editor: video preview on top, waveform + trim handles below.
//! Minimalist on purpose — no toolbars, no extra panels. Pure egui drawing
//! code — no plugin-framework types leak in here, so this file stays easy
//! to reason about even though it can't be unit-tested headlessly (egui
//! needs a `Context` with an active frame).

use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use mp4_to_timeline_core::trim::TrimRange;

const MIN_VISIBLE_FRAMES: usize = 512; // deepest zoom: ~10ms window at 48kHz
const ZOOM_STEP: f32 = 1.15; // per mouse-wheel notch

pub struct EditorState {
    pub samples: Vec<f32>,
    pub channels: usize,
    pub sample_rate: u32,
    pub selection: Option<TrimRange>,
    pub playhead_frame: usize,
    pub video_path: Option<std::path::PathBuf>,
    pub video_thumb: Option<egui::TextureHandle>,
    /// The WAV last written for the current selection (see `lib.rs`), ready
    /// to be handed to the OS as a native file drag the moment the user
    /// drags the selected region out.
    pub last_export_path: Option<std::path::PathBuf>,

    // Zoom window, in frames. `view_end` is exclusive, like `TrimRange`.
    view_start: usize,
    view_end: usize,

    dragging_handle: Option<DragHandle>,
    /// Picos por coluna de pixel, guardados para não recalcular o áudio
    /// inteiro a cada quadro (era isso que travava a seleção).
    pub peak_cache: Option<((usize, usize, usize, usize), Vec<f32>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum DragHandle {
    Start,
    End,
}

/// What happened in the editor this frame, for `lib.rs` to act on.
#[derive(Default)]
pub struct WaveformEvents {
    pub selection_changed: bool,
    /// The user pressed and dragged on the already-selected region (not a
    /// handle) — this is the "pick it up and throw it at the timeline"
    /// gesture. `lib.rs` responds by starting the native OS file drag.
    pub export_drag_started: bool,
}

impl EditorState {
    pub fn new() -> Self {
        Self {
            samples: Vec::new(),
            channels: 2,
            sample_rate: 48_000,
            selection: None,
            playhead_frame: 0,
            video_path: None,
            video_thumb: None,
            last_export_path: None,
            view_start: 0,
            view_end: 0,
            dragging_handle: None,
            peak_cache: None,
        }
    }

    pub fn total_frames(&self) -> usize {
        mp4_to_timeline_core::trim::frame_count(&self.samples, self.channels.max(1))
    }

    /// Um pico por coluna de pixel da janela visível. Calculado uma vez por
    /// zoom/tamanho e reaproveitado nos quadros seguintes. Função livre (e não
    /// método) para o desenho poder usar os outros campos ao mesmo tempo.
    fn compute_peaks(
        samples: &[f32],
        cache: &mut Option<((usize, usize, usize, usize), Vec<f32>)>,
        view_start: usize,
        view_len: usize,
        px_w: usize,
        total: usize,
        channels: usize,
    ) -> Vec<f32> {
        let key = (view_start, view_len, px_w, total);
        if let Some((k, v)) = cache.as_ref() {
            if *k == key {
                return v.clone();
            }
        }
        let mut out = vec![0.0f32; px_w];
        for px in 0..px_w {
            let f0 = view_start + (px as f32 / px_w as f32 * view_len as f32) as usize;
            let f1 = view_start + (((px + 1) as f32 / px_w as f32) * view_len as f32) as usize;
            let f1 = f1.max(f0 + 1).min(total);
            let mut peak = 0.0f32;
            for f in f0..f1 {
                let base = f * channels;
                for c in 0..channels {
                    if let Some(s) = samples.get(base + c) {
                        peak = peak.max(s.abs());
                    }
                }
            }
            out[px] = peak;
        }
        *cache = Some((key, out.clone()));
        out
    }

    /// Call once right after loading a new video's audio, so the zoom
    /// window starts showing the whole waveform.
    pub fn reset_view_to_full(&mut self) {
        self.view_start = 0;
        self.view_end = self.total_frames().max(1);
    }

    pub fn draw_video_strip(&self, ui: &mut Ui, rect: Rect) {
        ui.painter().rect_filled(rect, 4.0, Color32::from_gray(18));
        if let Some(tex) = &self.video_thumb {
            ui.painter().image(
                tex.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "arraste um MP4 local aqui",
                egui::FontId::proportional(14.0),
                Color32::from_gray(140),
            );
        }
    }

    /// Draws the waveform (within the current zoom window) and trim
    /// handles, handles mouse-wheel zoom centered on the cursor, and
    /// reports what happened this frame via `WaveformEvents`.
    pub fn draw_waveform(&mut self, ui: &mut Ui, rect: Rect) -> WaveformEvents {
        let mut events = WaveformEvents::default();
        let total = self.total_frames().max(1);
        if self.view_end == 0 {
            self.reset_view_to_full();
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, Color32::from_gray(24));

        // --- Mouse-wheel zoom, centered on the cursor position ---
        let hover_pos = ui.ctx().pointer_hover_pos();
        let is_hovering_waveform = hover_pos.map(|p| rect.contains(p)).unwrap_or(false);
        if is_hovering_waveform {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.0 {
                let pos = hover_pos.unwrap();
                let view_len = (self.view_end - self.view_start).max(1);
                let anchor_frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                let anchor_frame = self.view_start + (anchor_frac * view_len as f32) as usize;

                let zoom_in = scroll > 0.0;
                let new_len = if zoom_in {
                    ((view_len as f32 / ZOOM_STEP) as usize).max(MIN_VISIBLE_FRAMES)
                } else {
                    ((view_len as f32 * ZOOM_STEP) as usize).min(total)
                };

                // Keep the frame under the cursor fixed in place while the
                // window grows/shrinks around it.
                let new_start = anchor_frame.saturating_sub((anchor_frac * new_len as f32) as usize);
                let new_start = new_start.min(total.saturating_sub(new_len));
                self.view_start = new_start;
                self.view_end = (new_start + new_len).min(total);
            }
        }

        let view_len = (self.view_end - self.view_start).max(1) as f32;
        let frame_to_x = |frame: usize| -> f32 {
            rect.left() + ((frame.saturating_sub(self.view_start)) as f32 / view_len) * rect.width()
        };
        let x_to_frame = |x: f32| -> usize {
            self.view_start
                + (((x - rect.left()) / rect.width()).clamp(0.0, 1.0) * view_len) as usize
        };

        // --- Waveform: one min/max peak pair per horizontal pixel, drawn
        // only for the visible (zoomed) window, so it stays detailed no
        // matter how far in you scroll. ---
        if !self.samples.is_empty() {
            let channels = self.channels.max(1);
            let mid_y = rect.center().y;
            let half_h = rect.height() * 0.45;
            let px_w = rect.width().max(1.0) as usize;
            let peaks = Self::compute_peaks(
                &self.samples,
                &mut self.peak_cache,
                self.view_start,
                (self.view_end - self.view_start).max(1),
                px_w,
                total,
                channels,
            );
            for px in 0..px_w {
                let peak = peaks[px];
                let x = rect.left() + px as f32;
                painter.line_segment(
                    [Pos2::new(x, mid_y - peak * half_h), Pos2::new(x, mid_y + peak * half_h)],
                    Stroke::new(1.0, Color32::from_rgb(90, 200, 230)),
                );
            }
        }

        // Arrastar no fundo não exporta mais: o arrasto direto do plugin
        // derrubava o host. Use o ícone ≡ (abre o Explorer com o WAV).


        // Ícone de arrastar no canto: segure aqui e arraste para a timeline.
        let grip = Rect::from_min_size(
            Pos2::new(rect.right() - 40.0, rect.top() + 6.0),
            Vec2::new(34.0, 24.0),
        );
        painter.rect_filled(grip, 6.0, Color32::from_rgba_unmultiplied(90, 200, 230, 110));
        draw_drag_icon(&painter, grip);
        // Ícone de arrastar: a parte de baixo do desenho (abaixo).



        // --- Selection overlay + handles + the "drag this out" body ---
        if let Some(sel) = self.selection {
            let x0 = frame_to_x(sel.start).max(rect.left());
            let x1 = frame_to_x(sel.end).min(rect.right());
            let sel_rect = Rect::from_min_max(Pos2::new(x0, rect.top()), Pos2::new(x1, rect.bottom()));
            painter.rect_filled(sel_rect, 0.0, Color32::from_rgba_unmultiplied(90, 200, 230, 40));

            let handle_w = 6.0;
            let start_rect = Rect::from_center_size(Pos2::new(x0, rect.center().y), Vec2::new(handle_w, rect.height()));
            let end_rect = Rect::from_center_size(Pos2::new(x1, rect.center().y), Vec2::new(handle_w, rect.height()));
            painter.rect_filled(start_rect, 2.0, Color32::WHITE);
            painter.rect_filled(end_rect, 2.0, Color32::WHITE);

            // Área de clique bem maior que o desenho, para pegar fácil.
            let hit = Vec2::new(16.0, rect.height());
            let start_hit = Rect::from_center_size(start_rect.center(), hit);
            let end_hit = Rect::from_center_size(end_rect.center(), hit);
            let start_resp = ui.interact(start_hit, ui.id().with("trim_start"), Sense::drag());
            let end_resp = ui.interact(end_hit, ui.id().with("trim_end"), Sense::drag());
            // The body is everything inside the selection, minus the two
            // handle strips: dragging it means "pick up this cut and throw
            // it at the timeline", not "resize the selection".
            let body_rect = sel_rect.shrink2(Vec2::new(hit.x / 2.0, 0.0));
            let body_resp = ui.interact(body_rect, ui.id().with("trim_body"), Sense::drag());

            if start_resp.dragged() {
                self.dragging_handle = Some(DragHandle::Start);
            }
            if end_resp.dragged() {
                self.dragging_handle = Some(DragHandle::End);
            }
            if start_resp.drag_stopped() || end_resp.drag_stopped() {
                self.dragging_handle = None;
            }

            if let Some(pos) = ui.ctx().pointer_latest_pos() {
                match self.dragging_handle {
                    Some(DragHandle::Start) => {
                        let new_start = x_to_frame(pos.x);
                        self.selection = Some(TrimRange::new_clamped(new_start, sel.end, total));
                        events.selection_changed = true;
                    }
                    Some(DragHandle::End) => {
                        let new_end = x_to_frame(pos.x);
                        self.selection = Some(TrimRange::new_clamped(sel.start, new_end, total));
                        events.selection_changed = true;
                    }
                    None => {}
                }
            }

            // Arrastar o corpo da seleção exporta o trecho cortado para a timeline.
            if body_resp.drag_started() {
                events.export_drag_started = true;
            }
        }

        // Ícone de arrastar por último: fica por cima da seleção, que cobre o canto.
        let grip_resp = ui.interact(grip, ui.id().with("export_grip"), Sense::click_and_drag());
        if grip_resp.drag_started() {
            events.export_drag_started = true;
        }
        if grip_resp.clicked() {
            if let Some(path) = self.last_export_path.clone() {
                reveal_in_explorer(&path);
            }
        }

        events
    }
}

/// Abre o Explorer com o WAV selecionado. Você arrasta de lá para a timeline:
/// arrasto vindo do Explorer é o caminho que o FL aceita sem derrubar o host.
pub fn reveal_in_explorer(path: &std::path::Path) {
    let _ = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();
}

/// Desenha o ícone de arrastar: arquivo de vídeo → seta → mini timeline.
/// Formas simples (sem imagens), no estilo do Windows 7.
fn draw_drag_icon(painter: &egui::Painter, r: Rect) {
    use egui::{Shape, Stroke, StrokeKind};
    let white = Color32::WHITE;
    let line = Stroke::new(1.2, white);
    let cx = r.center().x;
    let cy = r.center().y;

    // Arquivo de vídeo (esquerda) com triângulo de play.
    let file = Rect::from_center_size(Pos2::new(cx - 9.0, cy), Vec2::new(10.0, 13.0));
    painter.rect_stroke(file, 1.5, line, StrokeKind::Inside);
    let p = file.center();
    painter.add(Shape::convex_polygon(
        vec![
            Pos2::new(p.x - 1.5, p.y - 3.0),
            Pos2::new(p.x - 1.5, p.y + 3.0),
            Pos2::new(p.x + 3.0, p.y),
        ],
        white,
        Stroke::NONE,
    ));

    // Seta (meio).
    painter.line_segment([Pos2::new(cx - 3.0, cy), Pos2::new(cx + 3.0, cy)], line);
    painter.add(Shape::convex_polygon(
        vec![
            Pos2::new(cx + 3.0, cy - 3.0),
            Pos2::new(cx + 6.0, cy),
            Pos2::new(cx + 3.0, cy + 3.0),
        ],
        white,
        Stroke::NONE,
    ));

    // Mini timeline (direita) com três faixas.
    let tl = Rect::from_center_size(Pos2::new(cx + 11.0, cy), Vec2::new(10.0, 13.0));
    painter.rect_stroke(tl, 1.0, line, StrokeKind::Inside);
    for (i, frac) in [0.8f32, 0.5, 0.65].iter().enumerate() {
        let y = tl.top() + 3.5 + i as f32 * 3.5;
        let x1 = tl.left() + 1.5;
        let x2 = x1 + (tl.width() - 3.0) * frac;
        painter.line_segment([Pos2::new(x1, y), Pos2::new(x2, y)], Stroke::new(1.5, white));
    }
}

impl Default for EditorState {
    fn default() -> Self {
        Self::new()
    }
}

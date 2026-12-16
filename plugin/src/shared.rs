//! Estado compartilhado entre a interface (thread da GUI), o carregador
//! (thread de fundo) e o áudio (thread de tempo real do host).
//!
//! Regra de ouro: a thread de áudio NUNCA espera. Ela só lê átomos e usa
//! `try_lock`; se a GUI estiver mexendo, tenta de novo no próximo bloco.

use mp4_to_timeline_core::dsp::PadParams;
use mp4_to_timeline_core::sampler::{SampleBank, VoiceParams, BASE_NOTE};
use mp4_to_timeline_core::slicer;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Quantidade de pads que a GUI pode disparar (= máximo de slices).
pub const PAD_COUNT: usize = slicer::MAX_SLICES;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub gain_db: f32,
    /// Transposição em semitons (muda velocidade e tom juntos).
    pub pitch_st: f32,
    pub release_ms: f32,
    /// `false`: toca o slice inteiro. `true`: a duração da nota manda.
    pub gate: bool,
    /// Smart BPM: ajusta a velocidade ao andamento do projeto do FL.
    pub sync: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { gain_db: 0.0, pitch_st: 0.0, release_ms: 12.0, gate: false, sync: false }
    }
}

/// O que o FL Studio guarda dentro do projeto (.flp).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistState {
    /// WAV extraído (cópia fixa em %LOCALAPPDATA%), recarregado ao abrir o projeto.
    pub sample_wav: Option<String>,
    pub source_name: Option<String>,
    pub markers: Vec<usize>,
    pub sample_bpm: Option<f64>,
    pub settings: Settings,
    /// Tecla do teclado de cada pad (nome do egui, "" = nenhuma). Vazio = padrão.
    pub pad_keys: Vec<String>,
    /// Escala da interface (0 = padrão 1.0).
    pub ui_scale: f32,
    /// Ajustes individuais de cada pad (volume, pan, pitch, attack/release, EQ).
    pub pad_params: Vec<PadParams>,
    /// Cor de cada pad (None = padrão da interface).
    pub pad_color: Vec<Option<[u8; 3]>>,
    /// Número de insert do mixer guardado para cada pad (0 = nenhum).
    pub pad_insert: Vec<u8>,
    /// Módulos escondidos no layout: "wave", "ajustes", "editor", "pads".
    pub layout_hidden: Vec<String>,
    /// Ordem dos pads na tela: posição -> slice. Vazio = ordem original.
    pub pad_order: Vec<usize>,
    /// Módulos nos slots do layout: [esquerda-cima, esquerda-baixo, direita].
    pub layout_slots: Vec<String>,
    /// Posição e tamanho de cada bloco do layout (nome, [x, y, largura, altura]).
    pub block_rects: Vec<(String, [f32; 4])>,
    /// Sample próprio de cada pad (caminho do arquivo copiado), None = usa o picotado.
    pub pad_sample: Vec<Option<String>>,
    /// Encaixe magnético desligado (padrão: ligado).
    pub layout_loose: bool,
    /// Layouts salvos pelo usuário, por escala (%): posições relativas à área dos blocos.
    pub layout_presets: Vec<(u32, [[f32; 4]; 4])>,
    /// Corte do sample proprio de cada pad: [inicio, fim] de 0.0 a 1.0 (vazio = inteiro).
    pub pad_trim: Vec<[f32; 2]>,
}

/// Estado anterior ao último stretch (um nível de desfazer).
pub struct Undo {
    pub bank: Arc<SampleBank>,
    pub wav: Option<String>,
    pub markers: Vec<usize>,
    pub bpm: Option<f64>,
}

struct AtomicF32(AtomicU32);
impl AtomicF32 {
    fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
}

struct AtomicF64(AtomicU64);
impl AtomicF64 {
    fn new(v: f64) -> Self {
        Self(AtomicU64::new(v.to_bits()))
    }
    fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
    fn set(&self, v: f64) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
}

pub struct Shared {
    /// Mesmo `Arc` que o parâmetro persistente do plugin.
    pub persist: Arc<Mutex<PersistState>>,
    bank: Mutex<Option<Arc<SampleBank>>>,
    bank_version: AtomicU64,
    status: Mutex<String>,

    gain_db: AtomicF32,
    pitch_st: AtomicF32,
    release_ms: AtomicF32,
    gate: AtomicBool,
    sync: AtomicBool,
    sample_bpm: AtomicF64, // 0 = desconhecido
    host_bpm: AtomicF64,   // 0 = o host não informou

    pad_down: Vec<AtomicBool>,
    pad_up: Vec<AtomicBool>,

    /// Ajustes por pad: a thread de áudio pega o `Arc` com `try_lock`.
    pads: Mutex<Arc<Vec<PadParams>>>,
    pads_version: AtomicU64,
    undo: Mutex<Option<Undo>>,
}

impl Shared {
    pub fn new(persist: Arc<Mutex<PersistState>>) -> Arc<Self> {
        let flags = || (0..PAD_COUNT).map(|_| AtomicBool::new(false)).collect::<Vec<_>>();
        let s = Arc::new(Self {
            persist,
            bank: Mutex::new(None),
            bank_version: AtomicU64::new(0),
            status: Mutex::new("Abra um MP4 para começar.".into()),
            gain_db: AtomicF32::new(0.0),
            pitch_st: AtomicF32::new(0.0),
            release_ms: AtomicF32::new(12.0),
            gate: AtomicBool::new(false),
            sync: AtomicBool::new(false),
            sample_bpm: AtomicF64::new(0.0),
            host_bpm: AtomicF64::new(0.0),
            pad_down: flags(),
            pad_up: flags(),
            pads: Mutex::new(Arc::new(vec![PadParams::default(); PAD_COUNT])),
            pads_version: AtomicU64::new(0),
            undo: Mutex::new(None),
        });
        s.load_from_persist();
        s
    }

    fn lock_persist(&self) -> std::sync::MutexGuard<'_, PersistState> {
        self.persist.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Copia o que o host restaurou do projeto para os átomos do áudio.
    pub fn load_from_persist(&self) {
        let p = self.lock_persist().clone();
        self.store_settings(&p.settings);
        self.sample_bpm.set(p.sample_bpm.unwrap_or(0.0));
        let mut pads = p.pad_params.clone();
        pads.resize(PAD_COUNT, PadParams::default());
        *self.pads.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(pads);
        self.pads_version.fetch_add(1, Ordering::Release);
    }

    // ---------- ajustes por pad ----------
    pub fn pads_version(&self) -> u64 {
        self.pads_version.load(Ordering::Acquire)
    }
    /// Para a thread de áudio: nunca bloqueia. `None` = ocupado, tente depois.
    pub fn try_pads(&self) -> Option<Arc<Vec<PadParams>>> {
        self.pads.try_lock().ok().map(|g| g.clone())
    }
    pub fn pad_params(&self, idx: usize) -> PadParams {
        self.pads.lock().unwrap_or_else(|e| e.into_inner()).get(idx).copied().unwrap_or_default()
    }
    pub fn set_pad_params(&self, idx: usize, p: PadParams) {
        if idx >= PAD_COUNT {
            return;
        }
        let list = {
            let mut g = self.pads.lock().unwrap_or_else(|e| e.into_inner());
            let mut v: Vec<PadParams> = (**g).clone();
            v.resize(PAD_COUNT, PadParams::default());
            v[idx] = p;
            *g = Arc::new(v.clone());
            v
        };
        self.lock_persist().pad_params = list;
        self.pads_version.fetch_add(1, Ordering::Release);
    }

    // ---------- troca de áudio (stretch) com desfazer ----------
    /// Troca os samples e os marcadores. Guarda o estado anterior para `undo_audio`.
    pub fn replace_audio(&self, samples: Vec<f32>, markers: &[usize], wav: Option<String>) {
        let Some(old) = self.bank() else { return };
        let total = samples.len() / old.channels.max(1);
        let slices = slicer::slices_from_markers(markers, total);
        let final_markers = slicer::markers_from_slices(&slices);
        {
            let p = self.lock_persist();
            *self.undo.lock().unwrap_or_else(|e| e.into_inner()) = Some(Undo {
                bank: old.clone(),
                wav: p.sample_wav.clone(),
                markers: p.markers.clone(),
                bpm: p.sample_bpm,
            });
        }
        self.publish_bank(Some(Arc::new(SampleBank {
            samples: Arc::new(samples),
            channels: old.channels,
            sample_rate: old.sample_rate,
            slices,
        })));
        let mut p = self.lock_persist();
        p.markers = final_markers;
        if wav.is_some() {
            p.sample_wav = wav;
        }
    }
    pub fn can_undo(&self) -> bool {
        self.undo.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
    /// Volta ao áudio de antes do último stretch. `true` se desfez algo.
    pub fn undo_audio(&self) -> bool {
        let Some(u) = self.undo.lock().unwrap_or_else(|e| e.into_inner()).take() else { return false };
        self.publish_bank(Some(u.bank));
        {
            let mut p = self.lock_persist();
            p.markers = u.markers;
            p.sample_wav = u.wav;
        }
        self.set_sample_bpm(u.bpm);
        true
    }

    fn store_settings(&self, s: &Settings) {
        self.gain_db.set(s.gain_db);
        self.pitch_st.set(s.pitch_st);
        self.release_ms.set(s.release_ms);
        self.gate.store(s.gate, Ordering::Relaxed);
        self.sync.store(s.sync, Ordering::Relaxed);
    }

    // ---------- status ----------
    pub fn set_status(&self, msg: impl Into<String>) {
        *self.status.lock().unwrap_or_else(|p| p.into_inner()) = msg.into();
    }
    pub fn status(&self) -> String {
        self.status.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    // ---------- configurações ----------
    pub fn settings(&self) -> Settings {
        Settings {
            gain_db: self.gain_db.get(),
            pitch_st: self.pitch_st.get(),
            release_ms: self.release_ms.get(),
            gate: self.gate.load(Ordering::Relaxed),
            sync: self.sync.load(Ordering::Relaxed),
        }
    }
    pub fn apply_settings(&self, s: &Settings) {
        self.store_settings(s);
        self.lock_persist().settings = *s;
    }

    // ---------- BPM ----------
    pub fn sample_bpm(&self) -> Option<f64> {
        let v = self.sample_bpm.get();
        (v > 0.0).then_some(v)
    }
    pub fn set_sample_bpm(&self, bpm: Option<f64>) {
        self.sample_bpm.set(bpm.unwrap_or(0.0));
        self.lock_persist().sample_bpm = bpm;
    }
    pub fn host_bpm(&self) -> Option<f64> {
        let v = self.host_bpm.get();
        (v > 0.0).then_some(v)
    }
    /// Chamado pela thread de áudio com o andamento do projeto.
    pub fn set_host_bpm(&self, bpm: f64) {
        if bpm.is_finite() && bpm > 0.0 {
            self.host_bpm.set(bpm);
        }
    }
    /// Razão de velocidade do Smart BPM (1.0 = desligado ou sem dados).
    pub fn sync_ratio(&self) -> f64 {
        if self.sync.load(Ordering::Relaxed) {
            match (self.host_bpm(), self.sample_bpm()) {
                (Some(h), Some(s)) => (h / s).clamp(0.25, 4.0),
                _ => 1.0,
            }
        } else {
            1.0
        }
    }

    /// Parâmetros de voz para a thread de áudio (só lê átomos).
    pub fn voice_params(&self, host_sr: f32) -> VoiceParams {
        VoiceParams {
            gain: 10f32.powf(self.gain_db.get() / 20.0),
            rate_ratio: self.sync_ratio() * 2f64.powf(self.pitch_st.get() as f64 / 12.0),
            gate: self.gate.load(Ordering::Relaxed),
            release_frames: self.release_ms.get().max(1.0) * 0.001 * host_sr,
        }
    }

    // ---------- banco de samples ----------
    pub fn bank_version(&self) -> u64 {
        self.bank_version.load(Ordering::Acquire)
    }
    pub fn bank(&self) -> Option<Arc<SampleBank>> {
        self.bank.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
    /// Para a thread de áudio: nunca bloqueia. `None` = ocupado, tente depois.
    pub fn try_bank(&self) -> Option<Option<Arc<SampleBank>>> {
        self.bank.try_lock().ok().map(|g| g.clone())
    }
    pub fn publish_bank(&self, bank: Option<Arc<SampleBank>>) {
        *self.bank.lock().unwrap_or_else(|p| p.into_inner()) = bank;
        self.bank_version.fetch_add(1, Ordering::Release);
    }

    /// Troca só os marcadores (os samples ficam). Devolve os slices finais.
    pub fn apply_markers(&self, markers: &[usize]) {
        let Some(old) = self.bank() else { return };
        let total = old.total_frames();
        let slices = slicer::slices_from_markers(markers, total);
        let final_markers = slicer::markers_from_slices(&slices);
        self.publish_bank(Some(Arc::new(SampleBank {
            samples: old.samples.clone(),
            channels: old.channels,
            sample_rate: old.sample_rate,
            slices,
        })));
        self.lock_persist().markers = final_markers;
    }

    // ---------- escala da interface ----------
    /// Módulo visível no layout (padrão: todos).
    pub fn module_visible(&self, name: &str) -> bool {
        !self.lock_persist().layout_hidden.iter().any(|m| m == name)
    }
    /// Mostra ou esconde um módulo do layout (fica salvo no projeto).
    pub fn set_module_visible(&self, name: &str, visible: bool) {
        let mut p = self.lock_persist();
        p.layout_hidden.retain(|m| m != name);
        if !visible {
            p.layout_hidden.push(name.to_string());
        }
    }
    pub fn ui_scale(&self) -> f32 {
        let s = self.lock_persist().ui_scale;
        if s > 0.0 { s.clamp(0.6, 2.5) } else { 1.0 }
    }
    pub fn set_ui_scale(&self, s: f32) {
        self.lock_persist().ui_scale = s.clamp(0.6, 2.5);
    }

    // ---------- teclas dos pads ----------
    /// Teclas atuais (padrão estilo Koala nos 9 primeiros: Q W E / A S D / Z X C).
    /// Cor do pad (None = padrao).
    pub fn pad_color(&self, idx: usize) -> Option<[u8; 3]> {
        self.lock_persist().pad_color.get(idx).copied().flatten()
    }
    pub fn set_pad_color(&self, idx: usize, c: Option<[u8; 3]>) {
        if idx >= PAD_COUNT {
            return;
        }
        let mut p = self.lock_persist();
        p.pad_color.resize(PAD_COUNT, None);
        p.pad_color[idx] = c;
    }
    /// Insert do mixer guardado para o pad (0 = nenhum, 1..=125).
    pub fn pad_insert(&self, idx: usize) -> u8 {
        self.lock_persist().pad_insert.get(idx).copied().unwrap_or(0)
    }
    pub fn set_pad_insert(&self, idx: usize, v: u8) {
        if idx >= PAD_COUNT {
            return;
        }
        let mut p = self.lock_persist();
        p.pad_insert.resize(PAD_COUNT, 0);
        p.pad_insert[idx] = v.min(125);
    }
    /// Módulos nos slots do layout (padrão: wave | ajustes | pads).
    /// Retângulo de cada bloco do layout: [x, y, largura, altura] (salvo no projeto).
    pub fn pad_sample(&self, idx: usize) -> Option<String> {
        self.lock_persist().pad_sample.get(idx).cloned().flatten()
    }
    pub fn set_pad_sample(&self, idx: usize, path: Option<String>) {
        if idx >= PAD_COUNT {
            return;
        }
        let mut p = self.lock_persist();
        p.pad_sample.resize(PAD_COUNT, None);
        p.pad_sample[idx] = path;
    }
    /// Retângulo de cada bloco do layout: [x, y, largura, altura] (salvo no projeto).
    pub fn layout_snap(&self) -> bool {
        !self.lock_persist().layout_loose
    }
    /// Layout salvo pelo usuário para uma escala (chave = escala em %), posições relativas à área dos blocos.
    pub fn layout_preset_for(&self, key: u32) -> Option<[[f32; 4]; 4]> {
        self.lock_persist().layout_presets.iter().find(|(k, _)| *k == key).map(|(_, r)| *r)
    }
    pub fn save_layout_preset(&self, key: u32, r: [[f32; 4]; 4]) {
        let mut p = self.lock_persist();
        p.layout_presets.retain(|(k, _)| *k != key);
        p.layout_presets.push((key, r));
    }
    pub fn clear_layout_preset(&self, key: u32) {
        self.lock_persist().layout_presets.retain(|(k, _)| *k != key);
    }
    pub fn set_layout_snap(&self, on: bool) {
        self.lock_persist().layout_loose = !on;
    }
    pub fn block_rect(&self, name: &str) -> Option<[f32; 4]> {
        self.lock_persist().block_rects.iter().find(|(n, _)| n == name).map(|(_, r)| *r)
    }
    pub fn set_block_rect(&self, name: &str, r: [f32; 4]) {
        let mut p = self.lock_persist();
        match p.block_rects.iter_mut().find(|(n, _)| n == name) {
            Some(entry) => entry.1 = r,
            None => p.block_rects.push((name.to_string(), r)),
        }
    }
    pub fn layout_slots(&self) -> Vec<String> {
        let s = self.lock_persist().layout_slots.clone();
        if s.len() == 3 { s } else { vec!["wave".into(), "ajustes".into(), "pads".into()] }
    }
    /// Troca dois módulos de slot (o que estava em `a` vai para `b` e vice-versa).
    pub fn swap_layout_slots(&self, a: usize, b: usize) {
        if a >= 3 || b >= 3 {
            return;
        }
        let mut s = self.layout_slots();
        s.swap(a, b);
        self.lock_persist().layout_slots = s;
    }
    // ---------- ordem dos pads (posição na tela -> slice) ----------
    /// Ordem atual: posição -> slice (identidade se nunca foi reordenado).
    pub fn pad_order(&self) -> Vec<usize> {
        let o = self.lock_persist().pad_order.clone();
        if o.len() == PAD_COUNT { o } else { (0..PAD_COUNT).collect() }
    }
    /// Slice que está na posição `pos` da tela.
    pub fn slice_for_pos(&self, pos: usize) -> usize {
        self.pad_order().get(pos).copied().unwrap_or(pos)
    }
    /// Troca de lugar dois pads na tela (o som vai junto).
    pub fn swap_pad_positions(&self, a: usize, b: usize) {
        if a >= PAD_COUNT || b >= PAD_COUNT {
            return;
        }
        let mut o = self.pad_order();
        o.swap(a, b);
        self.lock_persist().pad_order = o;
    }
    /// Tecla (nota) de uma posição -> nota do slice que está ali.
    pub fn remap_key(&self, key: u8) -> u8 {
        match key.checked_sub(BASE_NOTE).map(|i| i as usize).filter(|&i| i < PAD_COUNT) {
            Some(pos) => BASE_NOTE + self.slice_for_pos(pos) as u8,
            None => key,
        }
    }

    pub fn pad_keys(&self) -> Vec<String> {
        const DEFAULT: [&str; 9] = ["Z", "X", "C", "A", "S", "D", "Q", "W", "E"];
        let mut keys = self.lock_persist().pad_keys.clone();
        if keys.is_empty() {
            keys = DEFAULT.iter().map(|s| s.to_string()).collect();
        }
        keys.resize(PAD_COUNT, String::new());
        keys
    }
    /// Associa uma tecla ao pad (`""` limpa). Remove a mesma tecla de outro pad.
    pub fn set_pad_key(&self, idx: usize, key: &str) {
        if idx >= PAD_COUNT {
            return;
        }
        let mut keys = self.pad_keys();
        if !key.is_empty() {
            for k in keys.iter_mut().filter(|k| k.as_str() == key) {
                k.clear();
            }
        }
        keys[idx] = key.to_string();
        self.lock_persist().pad_keys = keys;
    }

    // ---------- pads (GUI -> áudio, sem trava) ----------
    fn pad_index(key: u8) -> Option<usize> {
        key.checked_sub(BASE_NOTE).map(|i| i as usize).filter(|&i| i < PAD_COUNT)
    }
    pub fn pad_press(&self, key: u8) {
        if let Some(i) = Self::pad_index(key) {
            self.pad_down[i].store(true, Ordering::Release);
        }
    }
    pub fn pad_release(&self, key: u8) {
        if let Some(i) = Self::pad_index(key) {
            self.pad_up[i].store(true, Ordering::Release);
        }
    }
    /// Esvazia os pedidos de pad. `f(key, apertou)`.
    pub fn drain_pads(&self, mut f: impl FnMut(u8, bool)) {
        for i in 0..PAD_COUNT {
            let key = self.remap_key(BASE_NOTE + i as u8);
            if self.pad_down[i].swap(false, Ordering::Acquire) {
                f(key, true);
            }
            if self.pad_up[i].swap(false, Ordering::Acquire) {
                f(key, false);
            }
        }
    }
}

impl Shared {
    /// Corte do sample proprio do pad: [inicio, fim] em 0.0..=1.0.
    pub fn pad_trim(&self, idx: usize) -> [f32; 2] {
        self.lock_persist().pad_trim.get(idx).copied().unwrap_or([0.0, 1.0])
    }
    pub fn set_pad_trim(&self, idx: usize, t: [f32; 2]) {
        if idx >= PAD_COUNT {
            return;
        }
        let mut p = self.lock_persist();
        if p.pad_trim.len() < PAD_COUNT {
            p.pad_trim.resize(PAD_COUNT, [0.0, 1.0]);
        }
        p.pad_trim[idx] = t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> Arc<Shared> {
        Shared::new(Arc::new(Mutex::new(PersistState::default())))
    }

    #[test]
    fn persist_roundtrips_through_json() {
        let mut p = PersistState::default();
        p.markers = vec![0, 1000, 5000];
        p.sample_bpm = Some(93.5);
        p.settings.sync = true;
        let json = serde_json::to_string(&p).unwrap();
        let back: PersistState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.markers, p.markers);
        assert_eq!(back.sample_bpm, Some(93.5));
        assert!(back.settings.sync);
    }

    #[test]
    fn old_or_partial_state_still_loads() {
        let back: PersistState = serde_json::from_str("{}").unwrap();
        assert!(back.sample_wav.is_none());
        assert_eq!(back.settings, Settings::default());
    }

    #[test]
    fn smart_bpm_ratio_needs_all_three_pieces() {
        let s = shared();
        s.set_sample_bpm(Some(100.0));
        s.set_host_bpm(120.0);
        assert_eq!(s.sync_ratio(), 1.0, "sync desligado");
        let mut st = s.settings();
        st.sync = true;
        s.apply_settings(&st);
        assert!((s.sync_ratio() - 1.2).abs() < 1e-9);
        s.set_sample_bpm(None);
        assert_eq!(s.sync_ratio(), 1.0, "sem BPM da amostra");
    }

    #[test]
    fn pitch_twelve_semitones_doubles_the_rate() {
        let s = shared();
        let mut st = s.settings();
        st.pitch_st = 12.0;
        s.apply_settings(&st);
        assert!((s.voice_params(48_000.0).rate_ratio - 2.0).abs() < 1e-9);
    }

    #[test]
    fn pad_requests_are_delivered_once() {
        let s = shared();
        s.pad_press(BASE_NOTE + 3);
        s.pad_release(BASE_NOTE + 3);
        s.pad_press(10); // fora do mapa: ignorado
        let mut got = Vec::new();
        s.drain_pads(|k, d| got.push((k, d)));
        assert_eq!(got, vec![(BASE_NOTE + 3, true), (BASE_NOTE + 3, false)]);
        let mut again = 0;
        s.drain_pads(|_, _| again += 1);
        assert_eq!(again, 0);
    }

    #[test]
    fn apply_markers_rebuilds_slices_and_persists() {
        let s = shared();
        s.publish_bank(Some(Arc::new(SampleBank {
            samples: Arc::new(vec![0.0; 10_000]),
            channels: 1,
            sample_rate: 48_000,
            slices: vec![],
        })));
        s.apply_markers(&[3000, 6000]);
        assert_eq!(s.bank().unwrap().slices.len(), 3);
        assert_eq!(s.lock_persist().markers, vec![0, 3000, 6000]);
    }
}

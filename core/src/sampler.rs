//! Motor de sampler: cada nota MIDI toca um slice. Sem alocação durante o
//! `render`, então é seguro de chamar na thread de áudio do host.

use crate::dsp::{Eq3Coefs, Eq3State, PadParams};
use crate::slicer::Slice;
use std::sync::Arc;

/// Nota MIDI do primeiro slice (36 = C3 no FL Studio, onde 60 = C5).
pub const BASE_NOTE: u8 = 36;
pub const MAX_VOICES: usize = 32;
/// Saidas extras do plugin (alem da principal). Cada pad escolhe uma.
pub const AUX_OUTS: usize = 8;
const BUS_COUNT: usize = 1 + AUX_OUTS;
const DEFAULT_CAP: usize = 4096;

const FADE_IN_FRAMES: f32 = 48.0;
const END_FADE_FRAMES: f32 = 96.0;
const CHOKE_FRAMES: f32 = 64.0;

/// Áudio carregado + slices. Imutável: para editar, cria-se outro `SampleBank`
/// (barato: os samples ficam num `Arc`).
#[derive(Clone)]
pub struct SampleBank {
    pub samples: Arc<Vec<f32>>, // intercalado
    pub channels: usize,
    pub sample_rate: u32,
    pub slices: Vec<Slice>,
}

impl SampleBank {
    pub fn total_frames(&self) -> usize {
        self.samples.len() / self.channels.max(1)
    }

    /// Onda de cada slice para desenhar nos pads do celular: `cols` valores por
    /// slice, normalizados para 0..=255 (cada slice usa o próprio pico como 255).
    pub fn slice_peaks(&self, cols: usize) -> Vec<Vec<u8>> {
        let ch = self.channels.max(1);
        let total = self.total_frames().max(1);
        let cols = cols.max(1);
        self.slices
            .iter()
            .map(|sl| {
                let len = sl.end.saturating_sub(sl.start);
                let mut peaks: Vec<f32> = (0..cols)
                    .map(|c| {
                        let f0 = sl.start + c * len / cols;
                        let f1 = (sl.start + (c + 1) * len / cols).max(f0 + 1).min(total);
                        let stride = (f1.saturating_sub(f0) / 256).max(1);
                        let mut peak = 0.0f32;
                        let mut f = f0;
                        while f < f1 {
                            for k in 0..ch {
                                if let Some(s) = self.samples.get(f * ch + k) {
                                    peak = peak.max(s.abs());
                                }
                            }
                            f += stride;
                        }
                        peak
                    })
                    .collect();
                let max = peaks.iter().cloned().fold(0.001f32, f32::max);
                for p in peaks.iter_mut() {
                    *p = *p / max;
                }
                peaks.iter().map(|p| (p.clamp(0.0, 1.0) * 255.0).round() as u8).collect()
            })
            .collect()
    }
}

/// Nome da nota no padrão do FL (60 = C5).
pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[(note % 12) as usize], note / 12)
}

#[derive(Clone, Copy, Debug)]
pub struct VoiceParams {
    /// Ganho linear já com dB convertido.
    pub gain: f32,
    /// Razão de reprodução extra (sincronia de BPM × transposição).
    pub rate_ratio: f64,
    /// `true`: nota-off corta o slice (com release). `false`: toca o slice inteiro.
    pub gate: bool,
    pub release_frames: f32,
}

impl Default for VoiceParams {
    fn default() -> Self {
        Self { gain: 1.0, rate_ratio: 1.0, gate: false, release_frames: 480.0 }
    }
}

#[derive(Clone)]
struct Voice {
    active: bool,
    key: u8,
    end: usize,
    pos: f64,
    rate: f64,
    gain: f32,
    age: f32,
    releasing: bool,
    rel_len: f32,
    rel_pos: f32,
    serial: u64,
    // --- ajustes do pad, fixados no note_on ---
    pan_l: f32,
    pan_r: f32,
    attack: f32,
    end_len: f32,
    gate_rel: f32, // 0 = usa o release global
    eq_on: bool,
    eq: Eq3Coefs,
    eq_l: Eq3State,
    eq_r: Eq3State,
    group: u8,
    /// Saida: 0 = principal, 1..=AUX_OUTS = extra.
    out: u8,
    /// Loop: ao chegar no fim, volta para `start` em vez de parar.
    looping: bool,
    start: usize,
    /// Sample próprio do pad (None = toca o picotado).
    src: Option<Arc<SampleBank>>,
}

impl Voice {
    const IDLE: Voice = Voice {
        pan_l: 1.0,
        pan_r: 1.0,
        attack: FADE_IN_FRAMES,
        end_len: END_FADE_FRAMES,
        gate_rel: 0.0,
        eq_on: false,
        eq: Eq3Coefs::PASS,
        eq_l: Eq3State::ZERO,
        eq_r: Eq3State::ZERO,
        group: 0,
        out: 0,
        looping: false,
        start: 0,
        src: None,
        active: false,
        key: 0,
        end: 0,
        pos: 0.0,
        rate: 1.0,
        gain: 0.0,
        age: 0.0,
        releasing: false,
        rel_len: 0.0,
        rel_pos: 0.0,
        serial: 0,
    };

    fn start_release(&mut self, frames: f32) {
        if !self.releasing {
            self.releasing = true;
            self.rel_len = frames.max(1.0);
            self.rel_pos = 0.0;
        }
    }
}

/// Samples próprios dos pads, por slice. Preenchidos pela interface, lidos pelo áudio.
static PAD_BANKS: std::sync::Mutex<Vec<Option<Arc<SampleBank>>>> = std::sync::Mutex::new(Vec::new());

/// Sample próprio do slice `slot`, se houver.
pub fn pad_bank(slot: usize) -> Option<Arc<SampleBank>> {
    PAD_BANKS.lock().ok().and_then(|v| v.get(slot).cloned().flatten())
}

/// Guarda (ou limpa, com None) o sample próprio do slice `slot`.
pub fn set_pad_bank(slot: usize, b: Option<Arc<SampleBank>>) {
    if let Ok(mut v) = PAD_BANKS.lock() {
        if v.len() <= slot {
            v.resize(slot + 1, None);
        }
        v[slot] = b;
    }
}

/// Limita o sample proprio do pad `slot` ao trecho `[start, end]` (0.0..=1.0 do arquivo).
/// Os samples sao compartilhados; so o slice muda.
pub fn set_pad_trim(slot: usize, start: f32, end: f32) {
    let Some(old) = pad_bank(slot) else { return };
    let frames = old.total_frames();
    if frames == 0 {
        return;
    }
    let a = ((start.clamp(0.0, 1.0) as f64) * frames as f64) as usize;
    let b = ((end.clamp(0.0, 1.0) as f64) * frames as f64) as usize;
    let (a, b) = (a.min(frames - 1), b.clamp(a + 1, frames));
    set_pad_bank(
        slot,
        Some(Arc::new(SampleBank {
            samples: old.samples.clone(),
            channels: old.channels,
            sample_rate: old.sample_rate,
            slices: vec![Slice { start: a, end: b }],
        })),
    );
}

pub struct Sampler {
    voices: [Voice; MAX_VOICES],
    /// Sample próprio a usar no próximo `note_on_pad` (ver `note_on_own`).
    pending_src: Option<Arc<SampleBank>>,
    serial: u64,
    /// Buffers por saida (0 = principal), usados por ender_buses.
    bus_l: Vec<Vec<f32>>,
    bus_r: Vec<Vec<f32>>,
    cap: usize,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            voices: [Voice::IDLE; MAX_VOICES],
            pending_src: None,
            serial: 0,
            bus_l: (0..BUS_COUNT).map(|_| vec![0.0; DEFAULT_CAP]).collect(),
            bus_r: (0..BUS_COUNT).map(|_| vec![0.0; DEFAULT_CAP]).collect(),
            cap: DEFAULT_CAP,
        }
    }

    pub fn kill_all(&mut self) {
        for v in self.voices.iter_mut() {
            v.active = false;
        }
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active).count()
    }

    /// Dispara o slice ligado à nota `key` com os ajustes padrão do pad.
    pub fn note_on(&mut self, bank: &SampleBank, key: u8, velocity: f32, host_sr: f32, p: &VoiceParams) {
        self.note_on_pad(bank, key, velocity, host_sr, p, &PadParams::default());
    }

    /// Dispara o slice ligado à nota `key`. Notas fora do mapa são ignoradas.
    pub fn note_on_pad(
        &mut self,
        bank: &SampleBank,
        key: u8,
        velocity: f32,
        host_sr: f32,
        p: &VoiceParams,
        pad: &PadParams,
    ) {
        let Some(idx) = key.checked_sub(BASE_NOTE) else { return };
        let Some(slice) = bank.slices.get(idx as usize) else { return };
        if slice.is_empty() || host_sr <= 0.0 {
            return;
        }
        // Mesmo pad de novo: corta o anterior rapidinho (como pad de bateria).
        for v in self.voices.iter_mut().filter(|v| v.active && v.key == key) {
            v.start_release(CHOKE_FRAMES);
        }
        // Grupo de corte: outro pad do mesmo grupo é cortado (monofônico por grupo).
        if pad.group != 0 {
            for v in self.voices.iter_mut().filter(|v| v.active && v.group == pad.group && v.key != key) {
                v.start_release(CHOKE_FRAMES);
            }
        }
        let slot = self
            .voices
            .iter()
            .position(|v| !v.active)
            .or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.serial).map(|(i, _)| i))
            .unwrap_or(0);
        self.serial += 1;
        let rate = (bank.sample_rate as f64 / host_sr as f64 * p.rate_ratio * 2f64.powf(pad.pitch_st as f64 / 12.0)).max(0.01);
        let pan = pad.pan.clamp(-1.0, 1.0);
        let attack = if pad.attack_ms > 0.0 { (pad.attack_ms * 0.001 * host_sr).max(1.0) } else { FADE_IN_FRAMES };
        let pad_rel = if pad.release_ms > 0.0 { (pad.release_ms * 0.001 * host_sr).max(1.0) } else { 0.0 };
        // O fade do fim nunca passa de metade do slice (senão ele nunca chega ao volume cheio).
        let out_frames = (slice.end - slice.start) as f32 / rate as f32;
        let end_len = if pad_rel > 0.0 { pad_rel } else { END_FADE_FRAMES }.min(out_frames * 0.5).max(1.0);
        let eq_on = pad.eq_active();
        // Loop liga/desliga: se já está tocando em loop, este toque para.
        if pad.loop_on {
            if let Some(v) = self.voices.iter_mut().find(|v| v.active && v.looping && v.key == key) {
                v.start_release(if v.gate_rel > 0.0 { v.gate_rel } else { p.release_frames });
                return;
            }
        }
        self.voices[slot] = Voice {
            active: true,
            key,
            end: slice.end,
            pos: slice.start as f64,
            rate,
            gain: p.gain * 10f32.powf(pad.gain_db / 20.0) * velocity.clamp(0.0, 1.0),
            age: 0.0,
            releasing: false,
            rel_len: 0.0,
            rel_pos: 0.0,
            serial: self.serial,
            pan_l: (1.0 - pan).min(1.0),
            pan_r: (1.0 + pan).min(1.0),
            attack,
            end_len,
            gate_rel: pad_rel,
            eq_on,
            eq: if eq_on { Eq3Coefs::new(host_sr, pad) } else { Eq3Coefs::PASS },
            eq_l: Eq3State::ZERO,
            eq_r: Eq3State::ZERO,
            group: pad.group,
            out: pad.out.min(AUX_OUTS as u8),
            looping: pad.loop_on,
            start: slice.start,
            src: self.pending_src.take(),
        };
    }

    /// Solta a nota. No modo "slice inteiro" (`gate = false`) é ignorado.
    pub fn note_off(&mut self, key: u8, p: &VoiceParams) {
        if !p.gate {
            return;
        }
        // Em loop, quem para é o próximo toque (note_on), não a soltura.
        for v in self.voices.iter_mut().filter(|v| v.active && v.key == key && !v.looping) {
            v.start_release(if v.gate_rel > 0.0 { v.gate_rel } else { p.release_frames });
        }
    }

    /// Soma as vozes ativas em `out_l`/`out_r` (não zera antes).
    /// Toca o sample próprio de um pad (`own`: um único slice com o arquivo inteiro).
    /// Liga/desliga do loop funciona igual ao `note_on_pad`.
    pub fn note_on_own(
        &mut self,
        own: Arc<SampleBank>,
        key: u8,
        velocity: f32,
        host_sr: f32,
        p: &VoiceParams,
        pad: &PadParams,
    ) {
        if pad.loop_on {
            if let Some(v) = self.voices.iter_mut().find(|v| v.active && v.looping && v.key == key) {
                v.start_release(if v.gate_rel > 0.0 { v.gate_rel } else { p.release_frames });
                return;
            }
        }
        self.pending_src = Some(own.clone());
        self.note_on_pad(&own, BASE_NOTE, velocity, host_sr, p, pad);
        self.pending_src = None;
        if let Some(v) = self.voices.iter_mut().find(|v| v.active && v.src.is_some() && v.key == BASE_NOTE) {
            v.key = key;
        }
    }

    /// Aloca os buffers das saidas para blocos de ate `max_frames` (chamar fora da thread de audio).
    pub fn prepare(&mut self, max_frames: usize) {
        let cap = max_frames.max(DEFAULT_CAP);
        if cap != self.cap {
            self.bus_l = (0..BUS_COUNT).map(|_| vec![0.0; cap]).collect();
            self.bus_r = (0..BUS_COUNT).map(|_| vec![0.0; cap]).collect();
            self.cap = cap;
        }
    }

    /// Maior bloco que `render_buses` aceita de uma vez.
    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Resultado de `render_buses` para a saida `b` (0 = principal, 1..=AUX_OUTS = extras).
    pub fn bus(&self, b: usize) -> (&[f32], &[f32]) {
        let b = b.min(BUS_COUNT - 1);
        (&self.bus_l[b], &self.bus_r[b])
    }

    /// Soma tudo (principal + extras) em `out_l`/`out_r` (nao zera antes).
    pub fn render(&mut self, bank: &SampleBank, out_l: &mut [f32], out_r: &mut [f32]) {
        let n = out_l.len().min(out_r.len());
        let mut pos = 0;
        while pos < n {
            let m = (n - pos).min(self.cap);
            self.render_buses(bank, m);
            for b in 0..BUS_COUNT {
                for i in 0..m {
                    out_l[pos + i] += self.bus_l[b][i];
                    out_r[pos + i] += self.bus_r[b][i];
                }
            }
            pos += m;
        }
    }

    /// Renderiza `frames` (no maximo `capacity()`) separando cada voz na sua saida.
    pub fn render_buses(&mut self, bank: &SampleBank, frames: usize) {
        let n = frames.min(self.cap);
        for b in 0..BUS_COUNT {
            self.bus_l[b][..n].fill(0.0);
            self.bus_r[b][..n].fill(0.0);
        }
        let Self { voices, bus_l, bus_r, .. } = self;
        for v in voices.iter_mut().filter(|v| v.active) {
            // Cada voz lê do próprio sample (se tiver) ou do picotado.
            let own = v.src.clone();
            let vb: &SampleBank = own.as_deref().unwrap_or(bank);
            let ch = vb.channels.max(1);
            let total = vb.total_frames();
            let data = &vb.samples;
            let end = v.end.min(total);
            for i in 0..n {
                if v.looping && v.pos >= end as f64 {
                    v.pos = v.start as f64;
                }
                if v.pos < 0.0 || v.pos >= end as f64 {
                    v.active = false;
                    break;
                }
                let p0 = v.pos as usize;
                let frac = (v.pos - p0 as f64) as f32;
                let p1 = (p0 + 1).min(total - 1);
                let fetch = |frame: usize, c: usize| data[frame * ch + c.min(ch - 1)];
                let mut l = fetch(p0, 0) * (1.0 - frac) + fetch(p1, 0) * frac;
                let mut r = if ch > 1 {
                    fetch(p0, 1) * (1.0 - frac) + fetch(p1, 1) * frac
                } else {
                    l
                };
                if v.eq_on {
                    l = v.eq_l.process(&v.eq, l);
                    r = v.eq_r.process(&v.eq, r);
                }

                let fade_in = (v.age / v.attack).min(1.0);
                let remaining = ((end as f64 - v.pos) / v.rate) as f32;
                let end_fade = if v.looping { 1.0 } else { (remaining / v.end_len).min(1.0) };
                let mut g = v.gain * fade_in * end_fade;
                if v.releasing {
                    g *= 1.0 - v.rel_pos / v.rel_len;
                    v.rel_pos += 1.0;
                    if v.rel_pos >= v.rel_len {
                        v.active = false;
                    }
                }
                let o = (v.out as usize).min(BUS_COUNT - 1);
                bus_l[o][i] += l * g * v.pan_l;
                bus_r[o][i] += r * g * v.pan_r;
                v.pos += v.rate;
                v.age += 1.0;
                if !v.active {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank_const(frames: usize, slices: Vec<Slice>) -> SampleBank {
        SampleBank { samples: Arc::new(vec![1.0; frames]), channels: 1, sample_rate: 48_000, slices }
    }

    fn run(s: &mut Sampler, b: &SampleBank, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let mut l = vec![0.0; frames];
        let mut r = vec![0.0; frames];
        s.render(b, &mut l, &mut r);
        (l, r)
    }

    #[test]
    fn trimming_a_pad_sample_limits_its_slice() {
        let b = SampleBank { samples: Arc::new(vec![1.0; 1000]), channels: 1, sample_rate: 48_000, slices: vec![Slice { start: 0, end: 1000 }] };
        set_pad_bank(63, Some(Arc::new(b)));
        set_pad_trim(63, 0.25, 0.75);
        let t = pad_bank(63).unwrap();
        assert_eq!(t.slices[0], Slice { start: 250, end: 750 });
        set_pad_trim(63, 0.9, 0.1); // invertido: nunca fica vazio
        assert!(pad_bank(63).unwrap().slices[0].len() >= 1);
        set_pad_bank(63, None);
    }

    #[test]
    fn note_names_follow_fl_convention() {
        assert_eq!(note_name(60), "C5");
        assert_eq!(note_name(36), "C3");
        assert_eq!(note_name(49), "C#4");
    }

    #[test]
    fn plays_exactly_the_slice_then_silence() {
        let b = bank_const(5000, vec![Slice { start: 100, end: 1000 }, Slice { start: 1000, end: 5000 }]);
        let mut s = Sampler::new();
        s.note_on(&b, BASE_NOTE, 1.0, 48_000.0, &VoiceParams::default());
        let (l, r) = run(&mut s, &b, 2000);
        assert!((l[450] - 1.0).abs() < 1e-4, "meio do slice deveria ser 1.0, veio {}", l[450]);
        assert_eq!(l[450], r[450]); // mono vai para os dois lados
        assert!(l[0] < 0.1, "fade-in tira o clique do começo");
        assert!(l[899] < 0.1, "fade-out tira o clique do fim");
        assert!(l[900..].iter().all(|&x| x == 0.0), "depois do slice é silêncio");
        assert_eq!(s.active_voices(), 0);
    }

    #[test]
    fn second_note_plays_the_second_slice() {
        // slice 0 = 0.25, slice 1 = 0.75
        let mut data = vec![0.25f32; 1000];
        data.extend(vec![0.75f32; 1000]);
        let b = SampleBank {
            samples: Arc::new(data),
            channels: 1,
            sample_rate: 48_000,
            slices: vec![Slice { start: 0, end: 1000 }, Slice { start: 1000, end: 2000 }],
        };
        let mut s = Sampler::new();
        s.note_on(&b, BASE_NOTE + 1, 1.0, 48_000.0, &VoiceParams::default());
        let (l, _) = run(&mut s, &b, 600);
        assert!((l[300] - 0.75).abs() < 1e-4);
    }

    #[test]
    fn rate_two_plays_twice_as_fast() {
        let b = bank_const(2000, vec![Slice { start: 0, end: 1000 }]);
        let mut s = Sampler::new();
        let p = VoiceParams { rate_ratio: 2.0, ..VoiceParams::default() };
        s.note_on(&b, BASE_NOTE, 1.0, 48_000.0, &p);
        let (l, _) = run(&mut s, &b, 1000);
        assert!(l[200] > 0.9);
        assert!(l[510..].iter().all(|&x| x == 0.0), "terminou em ~500 frames");
    }

    #[test]
    fn resamples_when_host_rate_differs() {
        // amostra a 24 kHz tocada num host de 48 kHz => 2x mais frames de saída
        let b = SampleBank { sample_rate: 24_000, ..bank_const(2000, vec![Slice { start: 0, end: 1000 }]) };
        let mut s = Sampler::new();
        s.note_on(&b, BASE_NOTE, 1.0, 48_000.0, &VoiceParams::default());
        let (l, _) = run(&mut s, &b, 3000);
        assert!(l[1900] > 0.9);
        assert!(l[2010..].iter().all(|&x| x == 0.0));
    }

    #[test]
    fn gate_mode_releases_on_note_off() {
        let b = bank_const(48_000, vec![Slice { start: 0, end: 48_000 }]);
        let mut s = Sampler::new();
        let p = VoiceParams { gate: true, release_frames: 100.0, ..VoiceParams::default() };
        s.note_on(&b, BASE_NOTE, 1.0, 48_000.0, &p);
        run(&mut s, &b, 1000);
        s.note_off(BASE_NOTE, &p);
        let (l, _) = run(&mut s, &b, 300);
        assert!(l[0] > 0.9 && l[50] < 0.6 && l[50] > 0.4, "release linear");
        assert!(l[150..].iter().all(|&x| x == 0.0));
        assert_eq!(s.active_voices(), 0);
    }

    #[test]
    fn one_shot_ignores_note_off() {
        let b = bank_const(48_000, vec![Slice { start: 0, end: 48_000 }]);
        let mut s = Sampler::new();
        let p = VoiceParams { gate: false, ..VoiceParams::default() };
        s.note_on(&b, BASE_NOTE, 1.0, 48_000.0, &p);
        run(&mut s, &b, 500);
        s.note_off(BASE_NOTE, &p);
        let (l, _) = run(&mut s, &b, 500);
        assert!(l.iter().all(|&x| x > 0.9));
    }

    #[test]
    fn retrigger_chokes_the_previous_voice() {
        let b = bank_const(48_000, vec![Slice { start: 0, end: 48_000 }]);
        let mut s = Sampler::new();
        let p = VoiceParams::default();
        s.note_on(&b, BASE_NOTE, 1.0, 48_000.0, &p);
        run(&mut s, &b, 200);
        s.note_on(&b, BASE_NOTE, 1.0, 48_000.0, &p);
        assert_eq!(s.active_voices(), 2);
        run(&mut s, &b, 200);
        assert_eq!(s.active_voices(), 1, "a voz antiga terminou o fade e saiu");
    }

    #[test]
    fn notes_outside_the_map_do_nothing() {
        let b = bank_const(1000, vec![Slice { start: 0, end: 1000 }]);
        let mut s = Sampler::new();
        s.note_on(&b, BASE_NOTE - 1, 1.0, 48_000.0, &VoiceParams::default());
        s.note_on(&b, BASE_NOTE + 1, 1.0, 48_000.0, &VoiceParams::default());
        assert_eq!(s.active_voices(), 0);
    }

    #[test]
    fn stereo_channels_stay_separate() {
        let mut data = Vec::new();
        for _ in 0..1000 {
            data.push(0.2);
            data.push(0.6);
        }
        let b = SampleBank {
            samples: Arc::new(data),
            channels: 2,
            sample_rate: 48_000,
            slices: vec![Slice { start: 0, end: 1000 }],
        };
        let mut s = Sampler::new();
        s.note_on(&b, BASE_NOTE, 1.0, 48_000.0, &VoiceParams::default());
        let (l, r) = run(&mut s, &b, 500);
        assert!((l[250] - 0.2).abs() < 1e-4 && (r[250] - 0.6).abs() < 1e-4);
    }

    #[test]
    fn pad_gain_pan_and_pitch_shape_the_voice() {
        let b = bank_const(4000, vec![Slice { start: 0, end: 2000 }]);
        let vp = VoiceParams::default();

        let mut s = Sampler::new();
        s.note_on_pad(&b, BASE_NOTE, 1.0, 48_000.0, &vp, &PadParams { gain_db: -6.0206, ..PadParams::default() });
        let (l, _) = run(&mut s, &b, 1000);
        assert!((l[500] - 0.5).abs() < 0.01, "-6 dB = metade, veio {}", l[500]);

        let mut s = Sampler::new();
        s.note_on_pad(&b, BASE_NOTE, 1.0, 48_000.0, &vp, &PadParams { pan: 1.0, ..PadParams::default() });
        let (l, r) = run(&mut s, &b, 1000);
        assert!(l[500].abs() < 1e-6 && (r[500] - 1.0).abs() < 1e-4, "pan total à direita");

        let mut s = Sampler::new();
        s.note_on_pad(&b, BASE_NOTE, 1.0, 48_000.0, &vp, &PadParams { pitch_st: 12.0, ..PadParams::default() });
        let (l, _) = run(&mut s, &b, 2000);
        assert!(l[500] > 0.9 && l[1100..].iter().all(|&x| x == 0.0), "+12 st toca em metade do tempo");
    }

    #[test]
    fn pad_attack_ramps_up_slowly() {
        let b = bank_const(48_000, vec![Slice { start: 0, end: 48_000 }]);
        let mut s = Sampler::new();
        let pad = PadParams { attack_ms: 10.0, ..PadParams::default() }; // 480 frames
        s.note_on_pad(&b, BASE_NOTE, 1.0, 48_000.0, &VoiceParams::default(), &pad);
        let (l, _) = run(&mut s, &b, 1000);
        assert!((l[240] - 0.5).abs() < 0.02, "meio do attack, veio {}", l[240]);
        assert!(l[700] > 0.99);
    }

    #[test]
    fn pad_release_overrides_the_global_one_in_gate_mode() {
        let b = bank_const(48_000, vec![Slice { start: 0, end: 48_000 }]);
        let mut s = Sampler::new();
        let vp = VoiceParams { gate: true, release_frames: 100.0, ..VoiceParams::default() };
        let pad = PadParams { release_ms: 10.0, ..PadParams::default() }; // 480 frames
        s.note_on_pad(&b, BASE_NOTE, 1.0, 48_000.0, &vp, &pad);
        run(&mut s, &b, 1000);
        s.note_off(BASE_NOTE, &vp);
        let (l, _) = run(&mut s, &b, 600);
        assert!(l[300] > 0.2, "ainda soando com release longo, veio {}", l[300]);
        assert!(l[500..].iter().all(|&x| x == 0.0));
    }

    #[test]
    fn pad_eq_changes_the_sound_and_flat_eq_does_not() {
        // seno grave de 40 Hz: o shelf de grave deve levantar o nível
        let data: Vec<f32> = (0..48_000).map(|i| (2.0 * std::f32::consts::PI * 40.0 * i as f32 / 48_000.0).sin() * 0.2).collect();
        let b = SampleBank { samples: Arc::new(data), channels: 1, sample_rate: 48_000, slices: vec![Slice { start: 0, end: 48_000 }] };
        let peak = |pad: PadParams| {
            let mut s = Sampler::new();
            s.note_on_pad(&b, BASE_NOTE, 1.0, 48_000.0, &VoiceParams::default(), &pad);
            let (l, _) = run(&mut s, &b, 24_000);
            l[12_000..].iter().fold(0.0f32, |m, x| m.max(x.abs()))
        };
        let flat = peak(PadParams::default());
        let boosted = peak(PadParams { eq_low_db: 12.0, ..PadParams::default() });
        assert!(boosted > flat * 3.0, "EQ grave +12 dB: {flat} -> {boosted}");
    }

    #[test]
    fn each_pad_can_go_to_its_own_output() {
        let b = bank_const(2000, vec![Slice { start: 0, end: 1000 }, Slice { start: 1000, end: 2000 }]);
        let mut s = Sampler::new();
        let vp = VoiceParams::default();
        s.note_on_pad(&b, BASE_NOTE, 1.0, 48_000.0, &vp, &PadParams::default());
        s.note_on_pad(&b, BASE_NOTE + 1, 1.0, 48_000.0, &vp, &PadParams { out: 2, ..PadParams::default() });
        s.render_buses(&b, 500);
        assert!(s.bus(0).0[250] > 0.9, "pad 1 na saida geral");
        assert!(s.bus(2).0[250] > 0.9, "pad 2 na saida 2");
        assert_eq!(s.bus(1).0[250], 0.0, "saida 1 vazia");
        // render() soma tudo na principal (hosts sem saidas extras).
        let mut s2 = Sampler::new();
        s2.note_on_pad(&b, BASE_NOTE + 1, 1.0, 48_000.0, &vp, &PadParams { out: 5, ..PadParams::default() });
        let (l, _) = run(&mut s2, &b, 500);
        assert!(l[250] > 0.9);
    }

    #[test]
    fn voice_stealing_never_exceeds_the_limit() {
        let slices: Vec<Slice> = (0..64).map(|i| Slice { start: i * 100, end: i * 100 + 100 }).collect();
        let b = bank_const(6400, slices);
        let mut s = Sampler::new();
        for k in 0..64u8 {
            s.note_on(&b, BASE_NOTE + k, 1.0, 48_000.0, &VoiceParams::default());
        }
        assert!(s.active_voices() <= MAX_VOICES);
    }
}

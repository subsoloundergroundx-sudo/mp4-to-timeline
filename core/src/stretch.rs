//! Time-stretch offline (roda em thread de fundo, nunca na de áudio).
//!
//! `ratio` = duração de saída / duração de entrada (2.0 = o dobro, mais lento).
//! Todos os algoritmos devolvem EXATAMENTE `round(frames * ratio)` frames.
//!
//! * Modern: WSOLA (sobreposição com busca de fase). Boa para música em geral.
//! * Retro:  granular sem alinhamento de fase. Som "de sampler antigo".
//! * Beat:   mantém cada ataque intacto; esticar abre espaço, encurtar corta o fim.
//! * Pitch:  reamostragem (tom e velocidade mudam juntos, como disco de vinil).
//! * Cyclic: ciclo a ciclo (PSOLA simplificado). Bom para sons periódicos/vocais.

use crate::slicer::{self, MIN_SLICE_FRAMES};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

pub const MIN_RATIO: f64 = 0.1;
pub const MAX_RATIO: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Algo {
    Modern,
    Retro,
    Beat,
    Pitch,
    Cyclic,
}

impl Algo {
    pub const ALL: [Algo; 5] = [Algo::Modern, Algo::Retro, Algo::Beat, Algo::Pitch, Algo::Cyclic];

    pub fn name(self) -> &'static str {
        match self {
            Algo::Modern => "Modern",
            Algo::Retro => "Retro",
            Algo::Beat => "Beat",
            Algo::Pitch => "Pitch",
            Algo::Cyclic => "Cyclic",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Algo::Modern => "Mantém o tom. Melhor opção geral para música e loops.",
            Algo::Retro => "Granular, sem alinhamento de fase: textura lo-fi de sampler antigo.",
            Algo::Beat => "Preserva os ataques (bateria, percussão). Esticar deixa espaço, encurtar corta o fim.",
            Algo::Pitch => "Muda o tom junto com a velocidade, como disco de vinil.",
            Algo::Cyclic => "Repete/remove ciclos da onda. Bom para sons periódicos, vocais e baixos.",
        }
    }
}

/// Durações prontas do pop-up (em batidas; 1 compasso = 4 batidas).
pub const PRESETS: [(&str, f64); 7] = [
    ("1 beat", 1.0),
    ("2 beats", 2.0),
    ("1 bar", 4.0),
    ("2 bar", 8.0),
    ("4 bar", 16.0),
    ("8 bar", 32.0),
    ("16 bar", 64.0),
];

/// "Custom": compassos + batidas.
pub fn custom_beats(bars: u32, beats: f64) -> f64 {
    bars as f64 * 4.0 + beats.max(0.0)
}

/// Frames que `beats` batidas ocupam no andamento `bpm`.
pub fn target_frames(beats: f64, bpm: f64, sample_rate: u32) -> usize {
    if bpm <= 0.0 || beats <= 0.0 || sample_rate == 0 {
        return 0;
    }
    (beats * 60.0 / bpm * sample_rate as f64).round() as usize
}

/// Razão para ir de `current` até `target` frames (limitada a MIN_RATIO..=MAX_RATIO).
pub fn ratio_for(current: usize, target: usize) -> f64 {
    if current == 0 || target == 0 {
        return 1.0;
    }
    (target as f64 / current as f64).clamp(MIN_RATIO, MAX_RATIO)
}

pub fn ratio_is_clamped(current: usize, target: usize) -> bool {
    if current == 0 || target == 0 {
        return false;
    }
    let r = target as f64 / current as f64;
    !(MIN_RATIO..=MAX_RATIO).contains(&r)
}

// ---------------------------------------------------------------------------

/// Estica `samples` (intercalado). Devolve intercalado com `round(frames*ratio)` frames.
pub fn stretch(samples: &[f32], channels: usize, sample_rate: u32, algo: Algo, ratio: f64) -> Vec<f32> {
    let ch = channels.max(1);
    let n = samples.len() / ch;
    let ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
    let out_len = (n as f64 * ratio).round() as usize;
    if n < 2 || out_len == 0 {
        return samples.to_vec();
    }
    let chans = deinterleave(samples, ch);
    let mono = mono_mix(&chans);
    let scale = sample_rate.max(8_000) as f64 / 48_000.0;
    let out = match algo {
        Algo::Modern => wsola(&chans, &mono, ratio, out_len, even(2048.0 * scale), (256.0 * scale) as usize),
        Algo::Retro => wsola(&chans, &mono, ratio, out_len, even(3072.0 * scale), 0),
        Algo::Pitch => resample(&chans, out_len, ratio),
        Algo::Beat => beat(&chans, samples, ch, sample_rate, ratio, out_len),
        Algo::Cyclic => cyclic(&chans, &mono, sample_rate, ratio, out_len),
    };
    interleave(&out, out_len)
}

fn even(v: f64) -> usize {
    ((v as usize).max(256)) & !1
}

fn deinterleave(samples: &[f32], ch: usize) -> Vec<Vec<f32>> {
    let n = samples.len() / ch;
    (0..ch).map(|c| (0..n).map(|f| samples[f * ch + c]).collect()).collect()
}

fn mono_mix(chans: &[Vec<f32>]) -> Vec<f32> {
    let n = chans[0].len();
    let k = chans.len() as f32;
    (0..n).map(|i| chans.iter().map(|c| c[i]).sum::<f32>() / k).collect()
}

fn interleave(chans: &[Vec<f32>], frames: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * chans.len());
    for f in 0..frames {
        for c in chans {
            out.push(c.get(f).copied().unwrap_or(0.0));
        }
    }
    out
}

#[inline]
fn at(x: &[f32], i: isize) -> f32 {
    if i < 0 || i as usize >= x.len() {
        0.0
    } else {
        x[i as usize]
    }
}

// ----------------------------- WSOLA / granular ----------------------------

fn wsola(chans: &[Vec<f32>], mono: &[f32], ratio: f64, out_len: usize, win: usize, search: usize) -> Vec<Vec<f32>> {
    let hop_s = win / 2;
    let hann: Vec<f32> = (0..win).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / win as f64).cos()) as f32).collect();
    let total_out = out_len + win;
    let mut out = vec![vec![0.0f32; total_out]; chans.len()];
    let mut norm = vec![0.0f32; total_out];
    let mut prev_start: Option<isize> = None;

    let mut k = 0usize;
    loop {
        // O primeiro quadro começa em -hop_s para o início já sair normalizado.
        let out_pos = k as isize * hop_s as isize - hop_s as isize;
        if out_pos >= out_len as isize {
            break;
        }
        let nominal = (out_pos as f64 / ratio).round() as isize;
        let start = match prev_start {
            Some(ps) if search > 0 => {
                let target = ps + hop_s as isize; // continuação natural do quadro anterior
                let mut best = nominal;
                let mut best_score = f32::MIN;
                let mut d = -(search as isize);
                while d <= search as isize {
                    let cand = nominal + d;
                    let mut dot = 0.0f32;
                    let mut en = 1e-6f32;
                    let mut i = 0usize;
                    while i < hop_s {
                        let a = at(mono, cand + i as isize);
                        dot += a * at(mono, target + i as isize);
                        en += a * a;
                        i += 4;
                    }
                    let score = dot / en.sqrt();
                    if score > best_score {
                        best_score = score;
                        best = cand;
                    }
                    d += 2;
                }
                best
            }
            _ => nominal,
        };
        prev_start = Some(start);

        for i in 0..win {
            let dst = out_pos + i as isize;
            if dst < 0 || dst as usize >= total_out {
                continue;
            }
            let src = start + i as isize;
            let w = hann[i];
            for (c, ch) in chans.iter().enumerate() {
                out[c][dst as usize] += at(ch, src) * w;
            }
            norm[dst as usize] += w;
        }
        k += 1;
    }

    for c in out.iter_mut() {
        for i in 0..out_len {
            c[i] = if norm[i] > 1e-3 { c[i] / norm[i] } else { 0.0 };
        }
        c.truncate(out_len);
    }
    out
}

// --------------------------------- Pitch -----------------------------------

fn hermite(y: &[f32], pos: f64) -> f32 {
    let i = pos.floor() as isize;
    let t = (pos - i as f64) as f32;
    let y0 = at(y, i - 1);
    let y1 = at(y, i);
    let y2 = at(y, i + 1);
    let y3 = at(y, i + 2);
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + y1
}

fn resample(chans: &[Vec<f32>], out_len: usize, ratio: f64) -> Vec<Vec<f32>> {
    let step = 1.0 / ratio;
    chans.iter().map(|ch| (0..out_len).map(|i| hermite(ch, i as f64 * step)).collect()).collect()
}

// ---------------------------------- Beat -----------------------------------

fn beat(chans: &[Vec<f32>], interleaved: &[f32], ch: usize, sr: u32, ratio: f64, out_len: usize) -> Vec<Vec<f32>> {
    let n = chans[0].len();
    let markers = slicer::transient_markers(interleaved, ch, sr, 0.6, 50.0);
    // O marcador pode vir alguns ms DEPOIS do ataque; começar um pouco antes
    // evita cortar o ataque e deixar um pedaço dele no fim do segmento anterior.
    let preroll = sr.max(8_000) as usize * 10 / 1000;
    let mut starts: Vec<usize> = vec![0];
    for &m in markers.iter().skip(1) {
        let s = m.saturating_sub(preroll);
        if s > *starts.last().unwrap_or(&0) {
            starts.push(s);
        }
    }
    let markers = starts;
    let mut out = vec![vec![0.0f32; out_len]; chans.len()];
    for (i, &s) in markers.iter().enumerate() {
        let e = markers.get(i + 1).copied().unwrap_or(n).min(n);
        if e <= s {
            continue;
        }
        let ns = ((s as f64 * ratio).round() as usize).min(out_len);
        let ne = ((e as f64 * ratio).round() as usize).min(out_len);
        let len = (e - s).min(ne.saturating_sub(ns));
        if len == 0 {
            continue;
        }
        let fade = (len / 8).clamp(1, 128);
        for (c, src) in chans.iter().enumerate() {
            for j in 0..len {
                let g = if j + fade >= len { (len - j) as f32 / fade as f32 } else { 1.0 };
                out[c][ns + j] = src[s + j] * g;
            }
        }
    }
    out
}

// --------------------------------- Cyclic ----------------------------------

/// Correlação normalizada entre `x[a..a+w]` e `x[a+lag..a+lag+w]`.
fn norm_corr(x: &[f32], a: isize, lag: isize, w: usize) -> f32 {
    let (mut dot, mut e1, mut e2) = (0.0f32, 1e-9f32, 1e-9f32);
    for i in 0..w as isize {
        let p = at(x, a + i);
        let q = at(x, a + lag + i);
        dot += p * q;
        e1 += p * p;
        e2 += q * q;
    }
    dot / (e1 * e2).sqrt()
}

const DEC: usize = 4;

/// Período (em frames) do som em torno de `ta`. Busca grossa decimada + refino.
fn period_at(mono: &[f32], dec: &[f32], ta: isize, min_p: usize, max_p: usize, fallback: usize) -> usize {
    let ca = ta / DEC as isize;
    let lo = (min_p / DEC).max(2);
    let hi = (max_p / DEC).max(lo + 1);
    let w = hi * 2;
    let mut scores: Vec<f32> = Vec::with_capacity(hi - lo + 1);
    let mut rmax = f32::MIN;
    for lag in lo..=hi {
        let r = norm_corr(dec, ca - hi as isize, lag as isize, w);
        rmax = rmax.max(r);
        scores.push(r);
    }
    if rmax < 0.15 {
        return fallback;
    }
    // Menor lag quase tão bom quanto o melhor: evita erro de oitava.
    let coarse = scores.iter().position(|&r| r >= 0.9 * rmax).map(|i| i + lo).unwrap_or(lo) * DEC;
    let (mut best, mut best_r) = (coarse, f32::MIN);
    for lag in coarse.saturating_sub(DEC)..=(coarse + DEC) {
        if lag < min_p || lag > max_p {
            continue;
        }
        let r = norm_corr(mono, ta - lag as isize, lag as isize, lag * 2);
        if r > best_r {
            best_r = r;
            best = lag;
        }
    }
    best
}

fn cyclic(chans: &[Vec<f32>], mono: &[f32], sr: u32, ratio: f64, out_len: usize) -> Vec<Vec<f32>> {
    let scale = sr.max(8_000) as f64 / 48_000.0;
    let min_p = ((48.0 * scale) as usize).max(8);
    let max_p = ((700.0 * scale) as usize).max(min_p + 8);
    let fallback = (256.0 * scale) as usize;
    let dec: Vec<f32> = mono.chunks(DEC).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();

    let off = max_p as isize;
    let buf_len = out_len + 2 * max_p + 8;
    let mut out = vec![vec![0.0f32; buf_len]; chans.len()];
    let mut norm = vec![0.0f32; buf_len];

    // Marcas de análise separadas por ciclos INTEIROS: avançar repete ou pula
    // ciclos sem quebrar a fase entre grãos vizinhos (é o que faz o PSOLA soar liso).
    let mut ta: isize = 0;
    let mut p = period_at(mono, &dec, ta, min_p, max_p, fallback);
    let mut t_s = 0.0f64;
    while (t_s as usize) < out_len + max_p {
        let target = t_s / ratio;
        while ((ta + p as isize) as f64 - target) < (target - ta as f64) && (ta as usize) < mono.len() {
            ta += p as isize;
            p = period_at(mono, &dec, ta, min_p, max_p, fallback);
        }
        let pi = p as isize;
        let center = t_s.round() as isize + off;
        for i in -pi..pi {
            let idx = center + i;
            if idx < 0 || idx as usize >= buf_len {
                continue;
            }
            let w = (0.5 + 0.5 * (PI * i as f64 / p as f64).cos()) as f32;
            for (c, src) in chans.iter().enumerate() {
                out[c][idx as usize] += at(src, ta + i) * w;
            }
            norm[idx as usize] += w;
        }
        t_s += p as f64;
    }

    out.iter()
        .map(|c| {
            (0..out_len)
                .map(|i| {
                    let j = i + off as usize;
                    if norm[j] > 1e-3 {
                        c[j] / norm[j]
                    } else {
                        0.0
                    }
                })
                .collect()
        })
        .collect()
}

// ------------------------- edição do banco de samples -----------------------

pub struct Edited {
    pub samples: Vec<f32>,
    pub markers: Vec<usize>,
}

/// Estica o áudio todo; os marcadores acompanham a nova escala de tempo.
pub fn stretch_all(samples: &[f32], channels: usize, sample_rate: u32, markers: &[usize], algo: Algo, ratio: f64) -> Edited {
    let ch = channels.max(1);
    let old_total = samples.len() / ch;
    let out = stretch(samples, ch, sample_rate, algo, ratio);
    let new_total = out.len() / ch;
    let real = if old_total > 0 { new_total as f64 / old_total as f64 } else { 1.0 };
    let scaled: Vec<usize> = markers.iter().map(|&m| (m as f64 * real).round() as usize).collect();
    Edited { markers: slicer::normalize_markers(&scaled, new_total), samples: out }
}

/// Estica só o slice `idx` até `target_frames`; os marcadores seguintes se deslocam.
pub fn stretch_slice(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    markers: &[usize],
    idx: usize,
    algo: Algo,
    target_frames: usize,
) -> Option<Edited> {
    let ch = channels.max(1);
    let total = samples.len() / ch;
    let slices = slicer::slices_from_markers(markers, total);
    let sl = *slices.get(idx)?;
    if sl.is_empty() {
        return None;
    }
    let ratio = ratio_for(sl.len(), target_frames.max(MIN_SLICE_FRAMES));
    let region = &samples[sl.start * ch..sl.end * ch];
    let st = stretch(region, ch, sample_rate, algo, ratio);
    let new_len = st.len() / ch;
    if new_len == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(samples.len() - region.len() + st.len());
    out.extend_from_slice(&samples[..sl.start * ch]);
    out.extend_from_slice(&st);
    out.extend_from_slice(&samples[sl.end * ch..]);
    let delta = new_len as isize - sl.len() as isize;
    let moved: Vec<usize> = slices
        .iter()
        .enumerate()
        .map(|(i, s)| if i <= idx { s.start } else { (s.start as isize + delta).max(0) as usize })
        .collect();
    let new_total = out.len() / ch;
    Some(Edited { markers: slicer::normalize_markers(&moved, new_total), samples: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    fn sine(freq: f32, frames: usize, ch: usize) -> Vec<f32> {
        let mut v = Vec::with_capacity(frames * ch);
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * freq * i as f32 / SR as f32).sin() * 0.8;
            for _ in 0..ch {
                v.push(s);
            }
        }
        v
    }

    /// Frequência estimada pelos cruzamentos por zero (só o canal 0).
    fn freq_of(x: &[f32], ch: usize, from: usize, to: usize) -> f32 {
        let mono: Vec<f32> = (from..to).map(|f| x[f * ch]).collect();
        let crossings = mono.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        crossings as f32 / (mono.len() as f32 / SR as f32)
    }

    #[test]
    fn helpers_convert_beats_to_frames_and_clamp() {
        assert_eq!(target_frames(4.0, 120.0, 48_000), 96_000);
        assert_eq!(custom_beats(2, 1.5), 9.5);
        assert_eq!(PRESETS[2], ("1 bar", 4.0));
        assert_eq!(ratio_for(1000, 2000), 2.0);
        assert_eq!(ratio_for(1000, 1_000_000), MAX_RATIO);
        assert!(ratio_is_clamped(1000, 1_000_000));
        assert!(!ratio_is_clamped(1000, 2000));
        assert_eq!(target_frames(4.0, 0.0, 48_000), 0);
    }

    #[test]
    fn every_algorithm_returns_exactly_the_requested_length() {
        let x = sine(440.0, 48_000, 2);
        for algo in Algo::ALL {
            for ratio in [0.5, 1.0, 1.5, 2.0] {
                let y = stretch(&x, 2, SR, algo, ratio);
                assert_eq!(y.len() / 2, (48_000.0 * ratio).round() as usize, "{:?} x{ratio}", algo);
                assert_eq!(y.len() % 2, 0);
            }
        }
    }

    #[test]
    fn modern_keeps_the_pitch() {
        let x = sine(440.0, 48_000, 2);
        let y = stretch(&x, 2, SR, Algo::Modern, 1.5);
        let n = y.len() / 2;
        let f = freq_of(&y, 2, n / 5, n * 4 / 5);
        assert!((f - 440.0).abs() < 440.0 * 0.03, "veio {f} Hz");
    }

    #[test]
    fn cyclic_keeps_the_pitch_of_a_periodic_tone() {
        let x = sine(220.0, 48_000, 1);
        let y = stretch(&x, 1, SR, Algo::Cyclic, 1.7);
        let n = y.len();
        let f = freq_of(&y, 1, n / 5, n * 4 / 5);
        assert!((f - 220.0).abs() < 220.0 * 0.06, "veio {f} Hz");
    }

    #[test]
    fn pitch_algorithm_shifts_pitch_with_length() {
        let x = sine(440.0, 48_000, 1);
        let y = stretch(&x, 1, SR, Algo::Pitch, 2.0);
        let f = freq_of(&y, 1, 10_000, 80_000);
        assert!((f - 220.0).abs() < 220.0 * 0.03, "veio {f} Hz");
    }

    #[test]
    fn retro_produces_sound() {
        let x = sine(440.0, 48_000, 2);
        let y = stretch(&x, 2, SR, Algo::Retro, 1.5);
        let rms = (y.iter().map(|v| v * v).sum::<f32>() / y.len() as f32).sqrt();
        assert!(rms > 0.2, "rms {rms}");
    }

    #[test]
    fn beat_keeps_attacks_sharp_at_scaled_positions() {
        let mut v = vec![0.0f32; SR as usize * 3];
        let hits = [SR as usize / 2, SR as usize, SR as usize * 3 / 2, SR as usize * 2];
        let mut seed = 7u32;
        for &h in &hits {
            for i in 0..2400 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = (seed >> 9) as f32 / (1u32 << 23) as f32 * 2.0 - 1.0;
                v[h + i] = noise * (-(i as f32) / 600.0).exp() * 0.8;
            }
        }
        let y = stretch(&v, 1, SR, Algo::Beat, 2.0);
        assert_eq!(y.len(), SR as usize * 6);
        for &h in &hits {
            // O ataque cai até ~20 ms antes da posição escalada (pré-roll do Beat).
            let around = &y[2 * h - 2000..2 * h + 3000];
            let peak = around.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(peak > 0.3, "ataque perdido perto de {}: pico {peak}", 2 * h);
            let gap = &y[2 * h + 6000..2 * h + 40_000];
            assert!(gap.iter().all(|s| s.abs() < 1e-3), "deveria haver silêncio depois do ataque");
        }
    }

    #[test]
    fn stretching_a_slice_shifts_the_following_markers() {
        let samples: Vec<f32> = (0..10_000).map(|i| (i as f32 * 0.01).sin()).collect();
        let e = stretch_slice(&samples, 1, SR, &[0, 2000, 6000], 1, Algo::Pitch, 8000).unwrap();
        assert_eq!(e.samples.len(), 14_000);
        assert_eq!(e.markers, vec![0, 2000, 10_000]);
        assert!(stretch_slice(&samples, 1, SR, &[0, 2000, 6000], 9, Algo::Pitch, 8000).is_none());
    }

    #[test]
    fn stretching_everything_rescales_the_markers() {
        let samples = sine(440.0, 20_000, 1);
        let e = stretch_all(&samples, 1, SR, &[0, 5000, 10_000], Algo::Pitch, 2.0);
        assert_eq!(e.samples.len(), 40_000);
        assert_eq!(e.markers, vec![0, 10_000, 20_000]);
    }
}

//! Fatiamento do áudio: cada slice vira uma nota MIDI no sampler.
//!
//! Um "marcador" é o frame onde um slice COMEÇA; o slice termina onde o
//! próximo começa (o último vai até o fim do áudio). O primeiro marcador é
//! sempre o frame 0.

use crate::bpm::onset_flux;

/// Menor slice permitido (~5 ms a 48 kHz): evita micro-slices inúteis.
pub const MIN_SLICE_FRAMES: usize = 256;
/// Máximo de slices (= 64 notas = 4 páginas de 16 pads).
pub const MAX_SLICES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    pub start: usize,
    pub end: usize,
}

impl Slice {
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Ordena, remove duplicados/muito próximos e garante o marcador 0.
pub fn normalize_markers(markers: &[usize], total: usize) -> Vec<usize> {
    if total == 0 {
        return Vec::new();
    }
    let mut v: Vec<usize> = markers.iter().copied().filter(|&m| m < total).collect();
    v.push(0);
    v.sort_unstable();
    v.dedup();
    let mut out: Vec<usize> = Vec::with_capacity(v.len());
    for m in v {
        let far_from_prev = out.last().map_or(true, |&l| m - l >= MIN_SLICE_FRAMES);
        let far_from_end = m == 0 || m + MIN_SLICE_FRAMES <= total;
        if far_from_prev && far_from_end {
            out.push(m);
        }
    }
    out.truncate(MAX_SLICES);
    out
}

pub fn slices_from_markers(markers: &[usize], total: usize) -> Vec<Slice> {
    let m = normalize_markers(markers, total);
    m.iter()
        .enumerate()
        .map(|(i, &start)| Slice {
            start,
            end: m.get(i + 1).copied().unwrap_or(total),
        })
        .collect()
}

pub fn markers_from_slices(slices: &[Slice]) -> Vec<usize> {
    slices.iter().map(|s| s.start).collect()
}

/// Índice do slice que contém `frame`.
pub fn slice_at(slices: &[Slice], frame: usize) -> Option<usize> {
    slices.iter().position(|s| frame >= s.start && frame < s.end)
}

/// `n` slices de tamanho igual.
pub fn even_markers(total: usize, n: usize) -> Vec<usize> {
    let n = n.clamp(1, MAX_SLICES);
    normalize_markers(&(0..n).map(|i| i * total / n).collect::<Vec<_>>(), total)
}

/// Grade pelo BPM: um slice a cada `beats_per_slice` batidas (0.25 = 1/16),
/// começando em `offset` frames.
pub fn grid_markers(total: usize, sample_rate: u32, bpm: f64, beats_per_slice: f64, offset: usize) -> Vec<usize> {
    if bpm <= 0.0 || beats_per_slice <= 0.0 || sample_rate == 0 {
        return normalize_markers(&[0], total);
    }
    let step = 60.0 / bpm * sample_rate as f64 * beats_per_slice;
    if step < MIN_SLICE_FRAMES as f64 {
        return normalize_markers(&[0], total);
    }
    let mut out = vec![0usize];
    let mut k = 0.0f64;
    loop {
        let pos = offset as f64 + k * step;
        if pos as usize >= total || out.len() > MAX_SLICES * 2 {
            break;
        }
        out.push(pos as usize);
        k += 1.0;
    }
    normalize_markers(&out, total)
}

/// Move `frame` para o cruzamento por zero mais próximo (até `radius`
/// frames), para o corte não estalar.
pub fn snap_to_zero_crossing(samples: &[f32], channels: usize, frame: usize, radius: usize) -> usize {
    let ch = channels.max(1);
    let total = samples.len() / ch;
    if total < 2 {
        return frame;
    }
    let mono = |f: usize| -> f32 {
        let mut s = 0.0;
        for c in 0..ch {
            s += samples[f * ch + c];
        }
        s / ch as f32
    };
    let frame = frame.min(total - 1);
    for d in 0..=radius {
        for cand in [frame.saturating_sub(d), (frame + d).min(total - 1)] {
            if cand + 1 < total && mono(cand).signum() != mono(cand + 1).signum() {
                return cand;
            }
        }
    }
    frame
}

/// Marcadores nos ataques do áudio. `sensitivity` 0.0 (poucos) ..= 1.0 (muitos).
pub fn transient_markers(samples: &[f32], channels: usize, sample_rate: u32, sensitivity: f32, min_gap_ms: f32) -> Vec<usize> {
    let ch = channels.max(1);
    let total = samples.len() / ch;
    let hop = 128usize;
    let win = 256usize;
    let flux = onset_flux(samples, ch, hop, win);
    if flux.len() < 16 {
        return normalize_markers(&[0], total);
    }
    let n = flux.len() as f32;
    let mean = flux.iter().sum::<f32>() / n;
    let var = flux.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n;
    let k = 3.0 - 2.5 * sensitivity.clamp(0.0, 1.0);
    let thr = (mean + k * var.sqrt()).max(0.5);
    let min_gap = ((min_gap_ms.max(1.0) / 1000.0 * sample_rate as f32) / hop as f32).ceil() as usize;

    let mut picks: Vec<usize> = Vec::new();
    let mut last: Option<usize> = None;
    for i in 0..flux.len() {
        if flux[i] < thr {
            continue;
        }
        let lo = i.saturating_sub(4);
        let hi = (i + 4).min(flux.len() - 1);
        if flux[lo..=hi].iter().any(|&v| v > flux[i]) {
            continue;
        }
        if last.map_or(false, |l| i - l < min_gap) {
            continue;
        }
        last = Some(i);
        // A janela `i` acabou de incluir o ataque: ele está no começo dela.
        let frame = i * hop + hop;
        picks.push(snap_to_zero_crossing(samples, ch, frame, 64));
    }
    normalize_markers(&picks, total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_sorted_deduped_and_start_at_zero() {
        let m = normalize_markers(&[5000, 1000, 1000, 1100, 9_999_999], 10_000);
        assert_eq!(m, vec![0, 1000, 5000]);
    }

    #[test]
    fn drops_marker_too_close_to_the_end() {
        let m = normalize_markers(&[9_900], 10_000);
        assert_eq!(m, vec![0]);
    }

    #[test]
    fn slices_cover_everything_without_gaps() {
        let s = slices_from_markers(&[0, 1000, 4000], 10_000);
        assert_eq!(
            s,
            vec![
                Slice { start: 0, end: 1000 },
                Slice { start: 1000, end: 4000 },
                Slice { start: 4000, end: 10_000 },
            ]
        );
        assert_eq!(slice_at(&s, 3999), Some(1));
        assert_eq!(slice_at(&s, 4000), Some(2));
        assert_eq!(slice_at(&s, 10_000), None);
    }

    #[test]
    fn even_split_makes_n_equal_parts() {
        let m = even_markers(16_000, 4);
        assert_eq!(m, vec![0, 4000, 8000, 12_000]);
    }

    #[test]
    fn grid_follows_bpm() {
        // 120 BPM a 48 kHz: 1 batida = 24000 frames; 1/4 de batida = 6000.
        let m = grid_markers(48_000 * 2, 48_000, 120.0, 0.25, 0);
        assert_eq!(&m[..4], &[0, 6000, 12_000, 18_000]);
        assert_eq!(m.len(), 16);
    }

    #[test]
    fn grid_with_offset_keeps_leading_slice() {
        let m = grid_markers(48_000 * 2, 48_000, 120.0, 1.0, 1000);
        assert_eq!(&m[..3], &[0, 1000, 25_000]);
    }

    #[test]
    fn grid_with_bad_bpm_is_one_slice() {
        assert_eq!(grid_markers(10_000, 48_000, 0.0, 1.0, 0), vec![0]);
    }

    #[test]
    fn zero_crossing_snap_finds_the_sign_change() {
        let mut s = vec![0.5f32; 100];
        for v in s.iter_mut().skip(53) {
            *v = -0.5;
        }
        // mudança de sinal entre os frames 52 e 53 => devolve 52
        assert_eq!(snap_to_zero_crossing(&s, 1, 60, 20), 52);
        // longe demais: mantém o frame original
        assert_eq!(snap_to_zero_crossing(&s, 1, 10, 5), 10);
    }

    #[test]
    fn transients_find_each_burst() {
        let sr = 48_000u32;
        let mut v = vec![0.0f32; sr as usize * 3];
        let hits = [sr as usize / 2, sr as usize, sr as usize * 3 / 2, sr as usize * 2];
        let mut seed = 7u32;
        for &h in &hits {
            for i in 0..2400 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = (seed >> 9) as f32 / (1u32 << 23) as f32 * 2.0 - 1.0;
                v[h + i] = noise * (-(i as f32) / 600.0).exp() * 0.8;
            }
        }
        let m = transient_markers(&v, 1, sr, 0.5, 40.0);
        assert_eq!(m.len(), 5, "marcadores: {m:?}");
        assert_eq!(m[0], 0);
        for (found, &real) in m[1..].iter().zip(hits.iter()) {
            let d = *found as i64 - real as i64;
            assert!((-500..=100).contains(&d), "marcador {found} longe do ataque {real}");
        }
    }

    #[test]
    fn transients_on_silence_is_a_single_slice() {
        let m = transient_markers(&vec![0.0; 48_000 * 2], 1, 48_000, 0.5, 40.0);
        assert_eq!(m, vec![0]);
    }
}

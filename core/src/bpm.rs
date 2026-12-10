//! Detecção de BPM e função de "onset" (início de ataque) compartilhada com o
//! fatiador. Tudo em Rust puro, sem FFT: roda e testa em qualquer sistema.

/// Resultado da detecção.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BpmEstimate {
    pub bpm: f64,
    /// 0.0..=1.0 — o quão periódico o áudio é (baixo = chute).
    pub confidence: f32,
}

const MIN_BPM: f64 = 70.0;
const MAX_BPM: f64 = 180.0;
const PRIOR_CENTER_BPM: f64 = 120.0;
const PRIOR_SIGMA_OCTAVES: f64 = 0.8;

/// Fluxo de energia em escala log: um valor por janela, alto onde o volume
/// sobe de repente (ataque de bateria, nota, etc.). A janela `i` cobre os
/// frames `[i*hop, i*hop+win)`.
pub fn onset_flux(samples: &[f32], channels: usize, hop: usize, win: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let frames = samples.len() / ch;
    if frames < win || hop == 0 || win == 0 {
        return Vec::new();
    }
    let n = (frames - win) / hop + 1;
    let mut level = Vec::with_capacity(n);
    for i in 0..n {
        let start = i * hop;
        let mut acc = 0.0f64;
        for f in start..start + win {
            let mut m = 0.0f32;
            for c in 0..ch {
                m += samples[f * ch + c];
            }
            m /= ch as f32;
            acc += (m * m) as f64;
        }
        let rms = (acc / win as f64).sqrt() as f32;
        level.push((1.0 + 1000.0 * rms).ln());
    }
    let mut flux = vec![0.0f32; n];
    for i in 1..n {
        flux[i] = (level[i] - level[i - 1]).max(0.0);
    }
    flux
}

/// Estima o BPM por autocorrelação do fluxo de energia, com preferência
/// suave por andamentos perto de 120 BPM (para não confundir com a metade
/// ou o dobro do andamento real).
pub fn detect_bpm(samples: &[f32], channels: usize, sample_rate: u32) -> Option<BpmEstimate> {
    if sample_rate == 0 {
        return None;
    }
    let hop = 256usize;
    let win = 512usize;
    let flux = onset_flux(samples, channels, hop, win);
    let env_rate = sample_rate as f64 / hop as f64;
    // Precisa de pelo menos ~4 s para enxergar repetição.
    if (flux.len() as f64) < env_rate * 4.0 {
        return None;
    }

    let mean = flux.iter().sum::<f32>() / flux.len() as f32;
    let o: Vec<f32> = flux.iter().map(|v| v - mean).collect();
    let n = o.len();

    let min_lag = (60.0 / MAX_BPM * env_rate).floor() as usize;
    let max_lag = (60.0 / MIN_BPM * env_rate).ceil() as usize;
    let top_lag = (max_lag * 4).min(n.saturating_sub(2));
    if min_lag < 2 || top_lag <= max_lag {
        return None;
    }

    // Autocorrelação normalizada pelo número de pares somados.
    let mut r = vec![0.0f32; top_lag + 2];
    for lag in 0..=top_lag + 1 {
        if lag >= n {
            break;
        }
        let mut s = 0.0f64;
        for i in 0..n - lag {
            s += (o[i] * o[i + lag]) as f64;
        }
        r[lag] = (s / (n - lag) as f64) as f32;
    }
    let r0 = r[0];
    if r0 <= 1e-9 {
        return None;
    }
    for v in r.iter_mut() {
        *v /= r0;
    }

    let mut best_lag = 0usize;
    let mut best_score = f32::MIN;
    for lag in min_lag..=max_lag.min(top_lag / 2) {
        let bpm = 60.0 * env_rate / lag as f64;
        let prior = (-0.5 * ((bpm / PRIOR_CENTER_BPM).log2() / PRIOR_SIGMA_OCTAVES).powi(2)).exp() as f32;
        let mut score = r[lag];
        if lag * 2 <= top_lag {
            score += 0.5 * r[lag * 2];
        }
        if lag * 4 <= top_lag {
            score += 0.25 * r[lag * 4];
        }
        let score = score * prior;
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }
    if best_lag == 0 {
        return None;
    }

    // Interpolação parabólica do pico para ter precisão menor que 1 lag.
    let lag_f = if best_lag > 1 && best_lag + 1 < r.len() {
        let (a, b, c) = (r[best_lag - 1], r[best_lag], r[best_lag + 1]);
        let denom = a - 2.0 * b + c;
        if denom.abs() > 1e-9 {
            best_lag as f64 + 0.5 * ((a - c) / denom) as f64
        } else {
            best_lag as f64
        }
    } else {
        best_lag as f64
    };

    Some(BpmEstimate {
        bpm: 60.0 * env_rate / lag_f,
        confidence: r[best_lag].clamp(0.0, 1.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Faixa de cliques (ruído com decaimento rápido) a `bpm`, mono.
    pub fn click_track(bpm: f64, seconds: f64, sr: u32) -> Vec<f32> {
        let total = (seconds * sr as f64) as usize;
        let mut v = vec![0.0f32; total];
        let beat = 60.0 / bpm * sr as f64;
        let mut seed = 12345u32;
        let mut k = 0.0;
        loop {
            let start = (k * beat) as usize;
            if start >= total {
                break;
            }
            for i in 0..(0.03 * sr as f64) as usize {
                if start + i >= total {
                    break;
                }
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = (seed >> 9) as f32 / (1u32 << 23) as f32 * 2.0 - 1.0;
                let env = (-(i as f32) / (0.006 * sr as f32)).exp();
                v[start + i] = noise * env * 0.8;
            }
            k += 1.0;
        }
        v
    }

    fn assert_near(actual: f64, expected: f64, tol: f64) {
        assert!(
            (actual - expected).abs() <= tol,
            "BPM detectado {actual:.2}, esperado {expected} (±{tol})"
        );
    }

    #[test]
    fn detects_128_bpm() {
        let est = detect_bpm(&click_track(128.0, 20.0, 44100), 1, 44100).unwrap();
        assert_near(est.bpm, 128.0, 1.0);
        assert!(est.confidence > 0.3);
    }

    #[test]
    fn detects_90_bpm() {
        let est = detect_bpm(&click_track(90.0, 24.0, 48000), 1, 48000).unwrap();
        assert_near(est.bpm, 90.0, 1.0);
    }

    #[test]
    fn detects_150_bpm_not_half() {
        let est = detect_bpm(&click_track(150.0, 20.0, 44100), 1, 44100).unwrap();
        assert_near(est.bpm, 150.0, 1.5);
    }

    #[test]
    fn works_on_interleaved_stereo() {
        let mono = click_track(110.0, 20.0, 44100);
        let stereo: Vec<f32> = mono.iter().flat_map(|&s| [s, s * 0.5]).collect();
        let est = detect_bpm(&stereo, 2, 44100).unwrap();
        assert_near(est.bpm, 110.0, 1.0);
    }

    #[test]
    fn too_short_or_silent_gives_none() {
        assert!(detect_bpm(&vec![0.0; 44100], 1, 44100).is_none());
        assert!(detect_bpm(&vec![0.0; 44100 * 10], 1, 44100).is_none());
    }
}

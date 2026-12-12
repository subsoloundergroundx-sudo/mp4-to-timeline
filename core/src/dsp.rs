//! DSP por pad: parâmetros de mix/envelope e EQ de 3 bandas (filtros biquad
//! do "Audio EQ Cookbook" de R. Bristow-Johnson). Sem alocação: seguro para
//! a thread de áudio.

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

pub const EQ_LOW_HZ: f64 = 250.0;
pub const EQ_MID_HZ: f64 = 1000.0;
pub const EQ_HIGH_HZ: f64 = 4000.0;
pub const EQ_MAX_DB: f32 = 12.0;

/// Ajustes individuais de cada pad (mini-editor). Tudo em zero = som original.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PadParams {
    pub gain_db: f32,
    /// -1.0 (esquerda) ..= 1.0 (direita).
    pub pan: f32,
    /// Transposição em semitons (muda velocidade e tom juntos).
    pub pitch_st: f32,
    /// Fade-in em ms. 0 = padrão (~1 ms, só para tirar o clique).
    pub attack_ms: f32,
    /// Fade-out em ms. 0 = automático (curto no fim do slice, o global no modo "segurar nota").
    pub release_ms: f32,
    pub eq_low_db: f32,
    pub eq_mid_db: f32,
    pub eq_high_db: f32,
    /// Frequência de cada banda (Hz): graves, médios, agudos.
    pub eq_freq: [f32; 3],
    /// Q da banda de médios (só afeta bell).
    pub eq_q: f32,
    /// Tipo de cada banda: 0 = bell, 1 = shelf de graves, 2 = shelf de agudos.
    pub eq_kind: [u8; 3],
    /// Grupo de corte: pads do mesmo grupo se cortam (0 = sem grupo).
    pub group: u8,
    /// Loop liga/desliga: toque começa o loop, outro toque para (como o Koala, modo Hold).
    pub loop_on: bool,
    /// Saida de audio do pad: 0 = geral (principal), 1..=8 = saida extra do plugin.
    pub out: u8,
}

impl Default for PadParams {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            pan: 0.0,
            pitch_st: 0.0,
            attack_ms: 0.0,
            release_ms: 0.0,
            eq_low_db: 0.0,
            eq_mid_db: 0.0,
            eq_high_db: 0.0,
            eq_freq: [EQ_LOW_HZ as f32, EQ_MID_HZ as f32, EQ_HIGH_HZ as f32],
            eq_q: 0.7,
            eq_kind: [1, 0, 2],
            group: 0,
            loop_on: false,
            out: 0,
        }
    }
}

impl PadParams {
    pub fn eq_active(&self) -> bool {
        self.eq_low_db.abs() > 0.05 || self.eq_mid_db.abs() > 0.05 || self.eq_high_db.abs() > 0.05
    }

    /// Só o EQ volta ao zero.
    pub fn reset_eq(&mut self) {
        self.eq_low_db = 0.0;
        self.eq_mid_db = 0.0;
        self.eq_high_db = 0.0;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BiquadCoef {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoef {
    pub const PASS: BiquadCoef = BiquadCoef { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    fn normalized(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0: (b0 / a0) as f32,
            b1: (b1 / a0) as f32,
            b2: (b2 / a0) as f32,
            a1: (a1 / a0) as f32,
            a2: (a2 / a0) as f32,
        }
    }

    pub fn low_shelf(sr: f32, f0: f64, gain_db: f32) -> Self {
        if gain_db.abs() < 0.05 || sr <= 0.0 {
            return Self::PASS;
        }
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let w0 = 2.0 * PI * f0.min(sr as f64 * 0.45) / sr as f64;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / 2.0 * 2f64.sqrt(); // S = 1
        let sa = 2.0 * a.sqrt() * alpha;
        Self::normalized(
            a * ((a + 1.0) - (a - 1.0) * cos + sa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - sa),
            (a + 1.0) + (a - 1.0) * cos + sa,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - sa,
        )
    }

    pub fn high_shelf(sr: f32, f0: f64, gain_db: f32) -> Self {
        if gain_db.abs() < 0.05 || sr <= 0.0 {
            return Self::PASS;
        }
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let w0 = 2.0 * PI * f0.min(sr as f64 * 0.45) / sr as f64;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / 2.0 * 2f64.sqrt();
        let sa = 2.0 * a.sqrt() * alpha;
        Self::normalized(
            a * ((a + 1.0) + (a - 1.0) * cos + sa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
            a * ((a + 1.0) + (a - 1.0) * cos - sa),
            (a + 1.0) - (a - 1.0) * cos + sa,
            2.0 * ((a - 1.0) - (a + 1.0) * cos),
            (a + 1.0) - (a - 1.0) * cos - sa,
        )
    }

    pub fn peaking(sr: f32, f0: f64, gain_db: f32, q: f64) -> Self {
        if gain_db.abs() < 0.05 || sr <= 0.0 {
            return Self::PASS;
        }
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let w0 = 2.0 * PI * f0.min(sr as f64 * 0.45) / sr as f64;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        Self::normalized(
            1.0 + alpha * a,
            -2.0 * cos,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos,
            1.0 - alpha / a,
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BiquadState {
    z1: f32,
    z2: f32,
}

impl BiquadState {
    pub const ZERO: BiquadState = BiquadState { z1: 0.0, z2: 0.0 };

    /// Forma transposta direta II.
    #[inline]
    pub fn process(&mut self, c: &BiquadCoef, x: f32) -> f32 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }
}

/// Filtro de uma banda do EQ: 0 = bell, 1 = shelf de graves, 2 = shelf de agudos.
fn band(sr: f32, kind: u8, f0: f64, gain_db: f32, q: f64) -> BiquadCoef {
    match kind {
        1 => BiquadCoef::low_shelf(sr, f0, gain_db),
        2 => BiquadCoef::high_shelf(sr, f0, gain_db),
        _ => BiquadCoef::peaking(sr, f0, gain_db, q),
    }
}

/// Coeficientes do EQ (iguais para os dois canais).
#[derive(Clone, Copy, Debug)]
pub struct Eq3Coefs {
    low: BiquadCoef,
    mid: BiquadCoef,
    high: BiquadCoef,
}

impl Eq3Coefs {
    pub const PASS: Eq3Coefs = Eq3Coefs { low: BiquadCoef::PASS, mid: BiquadCoef::PASS, high: BiquadCoef::PASS };

    pub fn new(sr: f32, p: &PadParams) -> Self {
        let lim = |v: f32| v.clamp(-EQ_MAX_DB, EQ_MAX_DB);
        Self {
                low: band(sr, p.eq_kind[0], p.eq_freq[0] as f64, lim(p.eq_low_db), 0.7),
                mid: band(sr, p.eq_kind[1], p.eq_freq[1] as f64, lim(p.eq_mid_db), p.eq_q as f64),
                high: band(sr, p.eq_kind[2], p.eq_freq[2] as f64, lim(p.eq_high_db), 0.7),
        }
    }
}

/// Memória do filtro de UM canal.
#[derive(Clone, Copy, Debug)]
pub struct Eq3State {
    low: BiquadState,
    mid: BiquadState,
    high: BiquadState,
}

impl Eq3State {
    pub const ZERO: Eq3State = Eq3State { low: BiquadState::ZERO, mid: BiquadState::ZERO, high: BiquadState::ZERO };

    #[inline]
    pub fn process(&mut self, c: &Eq3Coefs, x: f32) -> f32 {
        let y = self.low.process(&c.low, x);
        let y = self.mid.process(&c.mid, y);
        self.high.process(&c.high, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// Ganho (razão de RMS) do EQ para um seno de `freq` Hz.
    fn gain_at(p: &PadParams, freq: f32) -> f32 {
        let c = Eq3Coefs::new(SR, p);
        let mut st = Eq3State::ZERO;
        let n = 48_000;
        let (mut e_in, mut e_out) = (0.0f64, 0.0f64);
        for i in 0..n {
            let x = (2.0 * std::f32::consts::PI * freq * i as f32 / SR).sin();
            let y = st.process(&c, x);
            if i > n / 2 {
                e_in += (x * x) as f64;
                e_out += (y * y) as f64;
            }
        }
        (e_out / e_in).sqrt() as f32
    }

    #[test]
    fn flat_eq_is_transparent() {
        let p = PadParams::default();
        assert!(!p.eq_active());
        assert!((gain_at(&p, 440.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn low_shelf_boosts_lows_and_leaves_highs() {
        let p = PadParams { eq_low_db: 12.0, ..PadParams::default() };
        assert!(p.eq_active());
        let low = gain_at(&p, 40.0);
        let high = gain_at(&p, 8000.0);
        assert!(low > 3.0 && low < 4.4, "grave +12 dB ~ x3.98, veio {low}");
        assert!((high - 1.0).abs() < 0.1, "agudo intacto, veio {high}");
    }

    #[test]
    fn mid_peak_hits_its_center_only() {
        let p = PadParams { eq_mid_db: 12.0, ..PadParams::default() };
        let mid = gain_at(&p, 1000.0);
        assert!(mid > 3.7 && mid < 4.2, "meio +12 dB em 1 kHz, veio {mid}");
        assert!((gain_at(&p, 60.0) - 1.0).abs() < 0.1);
        assert!((gain_at(&p, 12_000.0) - 1.0).abs() < 0.1);
    }

    #[test]
    fn high_shelf_cuts_highs() {
        let p = PadParams { eq_high_db: -12.0, ..PadParams::default() };
        let high = gain_at(&p, 14_000.0);
        assert!(high < 0.3 && high > 0.2, "agudo -12 dB ~ x0.25, veio {high}");
        assert!((gain_at(&p, 100.0) - 1.0).abs() < 0.1);
    }
}

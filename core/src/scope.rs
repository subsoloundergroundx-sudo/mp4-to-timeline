//! Buffer de áudio para o visualizador (FFT) da interface.
//!
//! A thread de áudio escreve o sinal de saída aqui, e a interface lê uma cópia recente.
//! Tudo é atômico, sem lock, então a thread de áudio nunca espera pela interface.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// Quantidade de amostras guardadas (mono). Potência de 2.
pub const SCOPE_LEN: usize = 2048;

static BUF: [AtomicU32; SCOPE_LEN] = [const { AtomicU32::new(0) }; SCOPE_LEN];
static POS: AtomicUsize = AtomicUsize::new(0);

/// Chamado pela thread de áudio com o bloco já renderizado (esquerda e direita).
pub fn push_block(left: &[f32], right: &[f32]) {
    let mut pos = POS.load(Ordering::Relaxed);
    for (l, r) in left.iter().zip(right.iter()) {
        let mono = 0.5 * (l + r);
        BUF[pos & (SCOPE_LEN - 1)].store(mono.to_bits(), Ordering::Relaxed);
        pos = pos.wrapping_add(1);
    }
    POS.store(pos, Ordering::Release);
}

/// Copia as últimas `out.len()` amostras (ordem cronológica) para `out`.
pub fn snapshot(out: &mut [f32]) {
    let n = out.len().min(SCOPE_LEN);
    let end = POS.load(Ordering::Acquire);
    for (i, o) in out.iter_mut().take(n).enumerate() {
        let idx = end.wrapping_sub(n).wrapping_add(i) & (SCOPE_LEN - 1);
        *o = f32::from_bits(BUF[idx].load(Ordering::Relaxed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_latest_samples_in_order() {
        let l: Vec<f32> = (0..10).map(|i| i as f32).collect();
        push_block(&l, &l);
        let mut out = [0.0f32; 4];
        snapshot(&mut out);
        assert_eq!(out[3], 9.0 * 1.0);
        assert_eq!(out[0], 6.0);
    }
}

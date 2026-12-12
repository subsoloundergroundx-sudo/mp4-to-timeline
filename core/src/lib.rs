//! Framework-independent core of MP4 to Timeline: ffmpeg audio extraction,
//! BPM detection, slicing and the sampler engine. No egui, no nice-plug, no
//! `windows` crate in this crate on purpose — it must compile and test on
//! plain Linux, so every regression here is caught on every push, not just on
//! the Windows CI run.

pub mod audio_extract;
pub mod bpm;
pub mod dsp;
pub mod phone_link;
pub mod sampler;
pub mod scope;
pub mod slicer;
pub mod stretch;
pub mod trim;

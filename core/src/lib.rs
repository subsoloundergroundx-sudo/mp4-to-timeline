//! Framework-independent core of MP4 to Timeline: trim math and ffmpeg-based
//! audio extraction. No egui, no nice-plug, no `windows` crate in this
//! crate on purpose — it must compile and test on plain Linux, so every
//! regression here is caught on every push, not just on the Windows CI run.

pub mod audio_extract;
pub mod trim;
pub mod phone_link;

//! Lane L5's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L5.
//!
//! A new L5 module is declared here (`pub(crate) mod <name>;`, file `lanes/l5/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l5::<name>`, for example from a command path in
//! `commands/l5.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

pub(crate) mod hooks;

// L5-WP02: the capability registry core, its tests and a GGUF header writer they share.
#[cfg(test)]
pub(crate) mod gguf_fixture;
pub(crate) mod gguf_meta;
#[cfg(test)]
mod gguf_meta_tests;
pub(crate) mod model_caps;
#[cfg(test)]
mod model_caps_tests;

// L5-WP05: the vendor capability table and the listed-model rule.
pub(crate) mod model_caps_vendor;
#[cfg(test)]
mod model_caps_vendor_tests;

// L5-WP04: the licence gate, the acceptance record and the download preflight.
pub(crate) mod model_license;
#[cfg(test)]
mod model_license_tests;

// L5-WP06: the capability list over every reachable model, its commands and event.
pub(crate) mod model_caps_ipc;
#[cfg(test)]
mod model_caps_ipc_tests;

// L5-WP07: the pinned vision projectors of the onboarding models and their download.
pub(crate) mod model_companion;
#[cfg(test)]
mod model_companion_tests;

// L5-WP11b: voice in. Settings, the in-memory push-to-talk buffer, the engine choice, and the
// bundled whisper-server's launch plan and request (the microphone is wired after core #1328).
pub(crate) mod voice;
pub(crate) mod voice_stt;
#[cfg(test)]
mod voice_stt_tests;
#[cfg(test)]
mod voice_tests;

// L5-WP08m: an image or video model is never served as the chat model.
pub(crate) mod chat_model;
#[cfg(test)]
mod chat_model_tests;

// L5-WP08: an image made for the chat (the image_generate tool body) over the media routes.
pub(crate) mod media_chat;
#[cfg(test)]
mod media_chat_tests;

// L5-WP16a: the eval runner's core side (held-out pin, adapter stamp, scorecards beside the
// adapter for the gate).
pub(crate) mod lora_eval;
#[cfg(test)]
mod lora_eval_tests;
// L5-WP16b part 2: the eval-only llama-server and its completion command.
pub(crate) mod lora_eval_serve;
#[cfg(test)]
mod lora_eval_serve_tests;

// L5-WP17: LoRAFactory reads, the adapter manifest checks and the honest library states.
pub(crate) mod lora_factory;
#[cfg(test)]
mod lora_factory_tests;
// L5-WP13: adapter serving (load authorization, the content-addressed store, restart with --lora,
// re-apply and base switch), moved out of fl_rounds.rs; fl_rounds re-exports it.
pub(crate) mod adapter_serve;
#[cfg(test)]
mod adapter_serve_tests;
// L5-WP12: voice out on the system's own voices (lead decision Q4).
pub(crate) mod voice_tts;
#[cfg(test)]
mod voice_tts_tests;

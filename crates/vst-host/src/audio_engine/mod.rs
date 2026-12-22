pub mod callback_diagnostics;
mod channel_scan;
mod comparison;
pub mod core;
mod deferred_drop;
pub mod devices;
pub mod editors;
pub mod frame_timing;
pub(crate) mod gain_ramp;
pub mod latency_measure;
pub mod loopback_probe;
pub mod plugins;
pub(crate) mod process_capture;
pub mod processing_watch;
pub mod queue_diagnostics;
pub mod resampling;
pub mod test_tone;
pub mod voice_check;

pub mod loudness;

pub mod auto_gain;
mod auto_gain_preview;
pub mod builtin;
pub mod deesser;
pub mod history;
pub(crate) mod restoration;
pub mod singing;

pub mod reverb;

pub mod live_modes;
pub mod mode_silence;
pub(crate) mod stop_fade;

pub mod queue_recovery;

pub mod singing_proposal;

pub mod live_output;

pub mod mixing;
pub(crate) mod post_mix;
pub(crate) mod split_monitor;

pub mod noise_candidate;

pub mod pass_through_test;
pub mod peak_protection;
pub(crate) mod plugin_health;
pub mod true_peak_limiter;

use std::collections::VecDeque;
use std::time::Duration;

/// Session-wide token and cache accounting accumulated across all turns.
///
/// Grouped out of [`super::App`] to keep the cohesive token/cache totals together. The
/// `total_*` fields accumulate over the whole session; the `last_*` fields hold
/// the most recently reported per-turn values used for cache TTL display.
#[derive(Clone, Debug, Default)]
pub(super) struct TokenAccounting {
    // Total session token usage (accumulated across all turns)
    pub(super) total_input_tokens: u64,
    pub(super) total_output_tokens: u64,
    // Recent streaming-output (tokens, elapsed) windows, one per completed
    // turn, capped at [`TokenAccounting::MAX_STREAM_WINDOWS`]: the Overview's
    // avg tok/s row averages over this rolling window, not the whole session.
    pub(super) recent_stream_windows: VecDeque<(u64, Duration)>,
    // Total session KV cache usage for turns where the provider reported cache telemetry.
    pub(super) total_cache_reported_input_tokens: u64,
    pub(super) total_cache_prompt_tokens: u64,
    pub(super) total_cache_read_tokens: u64,
    pub(super) total_cache_creation_tokens: u64,
    pub(super) total_cache_optimal_input_tokens: u64,
    pub(super) last_cache_reported_input_tokens: Option<u64>,
    pub(super) last_cache_prompt_tokens: Option<u64>,
    pub(super) last_cache_read_tokens: Option<u64>,
    pub(super) last_cache_creation_tokens: Option<u64>,
    pub(super) last_cache_optimal_input_tokens: Option<u64>,
    pub(super) cache_next_optimal_input_tokens: Option<u64>,
}

impl TokenAccounting {
    /// Turns the Overview's avg tok/s row averages over.
    const MAX_STREAM_WINDOWS: usize = 10;

    /// Record one completed turn's observed streaming window and keep only
    /// the most recent turns. A turn that streamed nothing is not a rate
    /// sample, so it does not consume a slot.
    pub(super) fn record_stream_window(&mut self, tokens: u64, elapsed: Duration) {
        if tokens == 0 || elapsed.is_zero() {
            return;
        }
        self.recent_stream_windows.push_back((tokens, elapsed));
        while self.recent_stream_windows.len() > Self::MAX_STREAM_WINDOWS {
            self.recent_stream_windows.pop_front();
        }
    }

    /// Average output tok/s across the recent-turn window, or `None` until
    /// a completed turn reported a usable streaming window.
    pub(super) fn avg_tokens_per_second(&self) -> Option<f32> {
        let tokens: u64 = self
            .recent_stream_windows
            .iter()
            .map(|(tokens, _)| *tokens)
            .sum();
        let secs: f32 = self
            .recent_stream_windows
            .iter()
            .map(|(_, elapsed)| elapsed.as_secs_f32())
            .sum();
        (secs > 0.1 && tokens > 0).then_some(tokens as f32 / secs)
    }
}

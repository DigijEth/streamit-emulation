//! Observing a transfer.

/// Where a load is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FetchState {
    /// Bytes are being fetched.
    Fetching,
    /// Every byte is present and the image is being hashed. For a disc image
    /// this takes noticeable time, which is why it is reported.
    Verifying,
    /// Present and verified.
    Complete,
    /// Stopped by an error.
    Failed,
    /// Stopped by [`crate::ProgressiveRom::cancel`]. What arrived is kept.
    Cancelled,
}

/// One observation of a transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchProgress {
    pub rom_id: String,
    pub file_name: String,
    pub state: FetchState,
    /// Bytes present locally, including any carried over from an earlier,
    /// interrupted attempt.
    pub fetched_bytes: u64,
    pub total_bytes: u64,
}

impl FetchProgress {
    /// Fraction present, `0.0..=1.0`. An empty image counts as complete.
    pub fn fraction(&self) -> f64 {
        if self.total_bytes == 0 {
            1.0
        } else {
            self.fetched_bytes as f64 / self.total_bytes as f64
        }
    }
}

/// Receives progress reports.
///
/// Called from the fetch thread, never with a lock held. It must not block:
/// a slow sink slows the download. Any `Fn(&FetchProgress) + Send + Sync`
/// closure is a sink.
pub trait ProgressSink: Send + Sync {
    fn report(&self, progress: &FetchProgress);
}

impl<F> ProgressSink for F
where
    F: Fn(&FetchProgress) + Send + Sync,
{
    fn report(&self, progress: &FetchProgress) {
        self(progress)
    }
}

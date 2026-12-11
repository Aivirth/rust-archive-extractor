pub mod checksums;
pub mod path;
#[cfg(feature = "rar")]
pub mod rar;
pub mod sevenz;
pub mod sink;
pub mod stream;
pub mod tar;
pub mod zip;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use sink::{BeginFile, EntrySink, FilePlan, SinkError, SinkStats, SinkSummary};

/// Shared pause/stop state for a run.
#[derive(Debug, Default)]
pub struct RunControl {
    stop: AtomicBool,
    pause: AtomicBool,
}

impl RunControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pause(&self) {
        self.pause.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.pause.store(false, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.pause.store(false, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Block while paused and report whether the run should stop.
    pub fn checkpoint(&self) -> bool {
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return true;
            }
            if !self.pause.load(Ordering::SeqCst) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// What a backend reports about verification and archive-level errors.
#[derive(Debug, Clone, Default)]
pub struct BackendReport {
    /// Whether the format's verification evidence actually passed.
    pub verification_complete: bool,
    /// An archive-level error, when the archive ended early.
    pub error: Option<String>,
}

/// True for an I/O error caused by a full disk or quota.
pub fn is_storage_full(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::StorageFull {
        return true;
    }
    #[cfg(unix)]
    {
        // ENOSPC
        if error.raw_os_error() == Some(28) {
            return true;
        }
    }
    #[cfg(windows)]
    {
        // ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL
        if matches!(error.raw_os_error(), Some(112) | Some(39)) {
            return true;
        }
    }
    false
}

/// Render a path for logs, reports, and skip entries using `/` separators.
pub fn display_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

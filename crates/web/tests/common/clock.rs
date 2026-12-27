use beep_web::config::Limits;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// Limits with a clock the test moves, and the setter of its milliseconds.
pub fn clocked() -> (Limits, Arc<AtomicU64>) {
    let ahead = Arc::new(AtomicU64::new(0));
    let (start, read) = (Instant::now(), ahead.clone());
    let limits = Limits {
        setup_delay: Duration::from_millis(50),
        clock: Arc::new(move || start + Duration::from_millis(read.load(Ordering::SeqCst))),
        ..Limits::default()
    };

    (limits, ahead)
}

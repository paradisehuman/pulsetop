//! A background thread that takes readings, so that a slow one never holds up
//! a key press.

use crate::model::Snapshot;
use crate::rates;
use crate::source::Source;
use std::io;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

/// Rates need two readings. The second follows quickly so the first screen
/// does not take a whole interval to appear.
const FIRST_WAIT: Duration = Duration::from_millis(200);

/// Handle to the thread. Dropping it stops the thread.
pub struct Sampler {
    control: Sender<Duration>,
}

impl Sampler {
    /// Starts taking readings. `deliver` gets each result and returns false
    /// when nobody is listening any more.
    pub fn spawn(
        mut source: Box<dyn Source>,
        mut interval: Duration,
        deliver: impl Fn(io::Result<Snapshot>) -> bool + Send + 'static,
    ) -> io::Result<Self> {
        let (control, changes) = mpsc::channel();
        thread::Builder::new()
            .name("sampler".into())
            .spawn(move || {
                let mut prev = None;
                loop {
                    let began = Instant::now();
                    let first = prev.is_none();
                    match source.sample() {
                        Ok(cur) => {
                            if let Some(prev) = &prev {
                                if !deliver(Ok(rates::snapshot(prev, cur.clone()))) {
                                    return;
                                }
                            }
                            prev = Some(cur);
                        }
                        Err(e) => {
                            if !deliver(Err(e)) {
                                return;
                            }
                        }
                    }
                    // Measured from the start of the last reading, so that the time
                    // a reading takes does not stretch the interval.
                    let mut wait = if first {
                        FIRST_WAIT.min(interval)
                    } else {
                        interval
                    };
                    loop {
                        match changes.recv_timeout(wait.saturating_sub(began.elapsed())) {
                            Ok(new) => {
                                interval = new;
                                wait = new;
                            }
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                }
            })?;
        Ok(Self { control })
    }

    pub fn set_interval(&self, interval: Duration) {
        // The thread only ends when this handle or the receiver is dropped.
        let _ = self.control.send(interval);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::demo::Demo;
    use std::sync::mpsc::Receiver;

    const LONG: Duration = Duration::from_secs(60);
    const SOON: Duration = Duration::from_secs(5);

    fn start(interval: Duration) -> (Sampler, Receiver<io::Result<Snapshot>>) {
        let (tx, rx) = mpsc::channel();
        let source = Box::new(Demo::default());
        let sampler = Sampler::spawn(source, interval, move |s| tx.send(s).is_ok()).unwrap();
        (sampler, rx)
    }

    #[test]
    fn the_first_snapshot_does_not_wait_a_whole_interval() {
        let (_sampler, rx) = start(LONG);
        assert!(rx.recv_timeout(SOON).is_ok());
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
    }

    #[test]
    fn a_new_interval_applies_at_once() {
        let (sampler, rx) = start(LONG);
        rx.recv_timeout(SOON).unwrap().unwrap();
        sampler.set_interval(Duration::from_millis(10));
        for _ in 0..3 {
            rx.recv_timeout(SOON).unwrap().unwrap();
        }
    }

    #[test]
    fn dropping_the_handle_stops_the_thread() {
        let (sampler, rx) = start(LONG);
        rx.recv_timeout(SOON).unwrap().unwrap();
        drop(sampler);
        // The thread owns the only sender, so this ends when the thread does.
        let end = rx.recv_timeout(SOON);
        assert!(matches!(end, Err(RecvTimeoutError::Disconnected)));
    }

    #[test]
    fn a_failed_reading_is_reported_and_followed_by_another() {
        struct Flaky(Demo, u32);
        impl Source for Flaky {
            fn sample(&mut self) -> io::Result<crate::model::RawSample> {
                self.1 += 1;
                if self.1 == 2 {
                    return Err(io::Error::other("no luck"));
                }
                self.0.sample()
            }
        }
        let (tx, rx) = mpsc::channel();
        let source = Box::new(Flaky(Demo::default(), 0));
        let every = Duration::from_millis(10);
        let _sampler = Sampler::spawn(source, every, move |s| tx.send(s).is_ok()).unwrap();
        assert!(rx.recv_timeout(SOON).unwrap().is_err());
        assert!(rx.recv_timeout(SOON).unwrap().is_ok());
    }
}

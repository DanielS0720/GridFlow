//! The bridge between the Slint UI thread and Tokio: work runs on a small multi-thread runtime and
//! its result comes back to the UI thread through `slint::invoke_from_event_loop`.

use std::future::Future;
use std::io;

use tokio::runtime::{Builder, Runtime};
use tokio::task::JoinHandle;

/// The number of Tokio worker threads: HTTP calls and the embedded API share them.
const WORKERS: usize = 2;

/// The Tokio runtime of the app.
#[derive(Debug)]
pub struct Bridge {
    rt: Runtime,
}

impl Bridge {
    /// A multi-thread runtime with two workers, timers and sockets enabled.
    pub fn new() -> io::Result<Bridge> {
        let rt = Builder::new_multi_thread()
            .worker_threads(WORKERS)
            .thread_name("gridflow-io")
            .enable_all()
            .build()?;
        Ok(Bridge { rt })
    }

    /// Runs `work` on Tokio, then `done` with its result on the UI thread. When the event loop is
    /// gone (the app is closing) `done` is dropped without running. The handle finishes once
    /// `work` has and `done` was queued; awaiting it is how the app waits for the work at exit.
    pub fn spawn_ui<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        done: impl FnOnce(T) + Send + 'static,
    ) -> JoinHandle<()> {
        self.rt.spawn(async move {
            let value = work.await;
            if let Err(error) = slint::invoke_from_event_loop(move || done(value)) {
                tracing::debug!(%error, "the UI is gone: a result was dropped");
            }
        })
    }

    /// Runs `work` to completion on the calling thread, which must not be a Tokio thread. For the
    /// app's last steps after the window closed, such as stopping the embedded API.
    pub fn block_on<F: Future>(&self, work: F) -> F::Output {
        self.rt.block_on(work)
    }
}

//! The bridge between the Slint UI thread and Tokio: work runs on a small multi-thread runtime and
//! its result comes back to the UI thread through `slint::invoke_from_event_loop`.

use std::future::Future;
use std::io;
use std::sync::{Mutex, PoisonError};

use tokio::runtime::{Builder, Handle, Runtime};
use tokio::task::JoinHandle;

/// The number of Tokio worker threads: HTTP calls and the embedded API share them.
const WORKERS: usize = 2;

/// The Tokio runtime of the app.
#[derive(Debug)]
pub struct Bridge {
    handle: Handle,
    /// `None` once [`Bridge::end`] or [`Bridge::abandon`] ran.
    rt: Mutex<Option<Runtime>>,
}

impl Bridge {
    /// A multi-thread runtime with two workers, timers and sockets enabled.
    pub fn new() -> io::Result<Bridge> {
        let rt = Builder::new_multi_thread()
            .worker_threads(WORKERS)
            .thread_name("gridflow-io")
            .enable_all()
            .build()?;
        Ok(Bridge {
            handle: rt.handle().clone(),
            rt: Mutex::new(Some(rt)),
        })
    }

    /// Runs `work` on Tokio, then `done` with its result on the UI thread. When the event loop is
    /// gone (the app is closing) `done` is dropped without running. The handle finishes once
    /// `work` has and `done` was queued; awaiting it is how the app waits for the work at exit.
    pub fn spawn_ui<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        done: impl FnOnce(T) + Send + 'static,
    ) -> JoinHandle<()> {
        self.handle.spawn(async move {
            let value = work.await;
            if let Err(error) = slint::invoke_from_event_loop(move || done(value)) {
                tracing::debug!(%error, "the UI is gone: a result was dropped");
            }
        })
    }

    /// Runs `work` to completion on the calling thread, which must not be a Tokio thread. For the
    /// app's last steps after the window closed, such as stopping the embedded API.
    pub fn block_on<F: Future>(&self, work: F) -> F::Output {
        self.handle.block_on(work)
    }

    /// Ends the runtime: waits for the blocking work that is running (a file being written) and
    /// drops the rest. Not from a Tokio thread; nothing runs on the bridge afterwards.
    ///
    /// The app calls it before `main` returns, whoever still has the bridge. An answer that came
    /// after the event loop ended stays in its queue, with a controller and so with the bridge,
    /// until the thread-locals of the main thread are dropped. On Windows the process has already
    /// lost its other threads then, and a runtime that ended there would abort the program or hang.
    /// That also happens with `std::process::exit`.
    pub fn end(&self) {
        drop(self.take());
    }

    /// [`Bridge::end`] without waiting for the blocking work: what is still running is lost when
    /// the program ends, which has to be soon.
    pub fn abandon(&self) {
        if let Some(runtime) = self.take() {
            runtime.shutdown_background();
        }
    }

    fn take(&self) -> Option<Runtime> {
        self.rt
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

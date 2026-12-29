//! A slow browser scan must not queue editor or arrangement requests behind
//! it. There are four lazy workers at most, including the legacy raw reader.
//! A one-slot reply applies backpressure until the UI polls the next group.
use super::*;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};

pub(super) enum Job {
    Legacy(Request),
    Views(views::Batch),
}

struct Pending {
    job: Job,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct Slots {
    request: Mutex<Option<Pending>>,
    pub(super) reply: Mutex<Option<String>>,
}

pub(super) struct Worker {
    pub(super) slots: Arc<Slots>,
    wake: SyncSender<()>,
    active: Option<(Scope, Arc<AtomicBool>)>,
}

impl Worker {
    fn spawn(cache: Arc<Cache>) -> Result<Self, String> {
        let (wake, wait) = sync_channel(1);
        let slots = Arc::new(Slots::default());
        let shared = Arc::clone(&slots);
        std::thread::Builder::new()
            .name("wave-preview".into())
            .spawn(move || {
                let mut continuation = None;
                while wait.recv().is_ok() {
                    // Neither lock spans verification, reading or serialization.
                    let new = shared.request.lock().unwrap().take();
                    let Some(Pending { job, cancelled }) = new.or(continuation.take()) else {
                        continue;
                    };
                    if cancelled.load(Ordering::Acquire) {
                        continue;
                    }
                    // A wake can be coalesced with the wake for a replacement.
                    if shared.reply.lock().unwrap().is_some() {
                        continuation = Some(Pending { job, cancelled });
                        continue;
                    }
                    let payload = match job {
                        Job::Legacy(request) => request.render(&cache, &cancelled),
                        Job::Views(mut batch) => {
                            let payload = batch.render(&cache, &cancelled);
                            if !batch.done() {
                                continuation = Some(Pending {
                                    job: Job::Views(batch),
                                    cancelled: Arc::clone(&cancelled),
                                });
                            }
                            payload
                        }
                    };
                    let mut reply = shared.reply.lock().unwrap();
                    if !cancelled.load(Ordering::Acquire) {
                        *reply = Some(payload);
                    }
                }
            })
            .map_err(|_| "Aperçu audio indisponible")?;
        Ok(Self {
            slots,
            wake,
            active: None,
        })
    }

    pub(super) fn cancel(&mut self) {
        if let Some((_, flag)) = self.active.take() {
            flag.store(true, Ordering::Release);
            *self.slots.request.lock().unwrap() = None;
            *self.slots.reply.lock().unwrap() = None;
            let _ = self.wake.try_send(());
        }
    }

    pub(super) fn submit(
        slot: &mut Option<Self>,
        cache: &Arc<Cache>,
        scope: Scope,
        job: Job,
    ) -> Result<(), String> {
        if slot.is_none() {
            *slot = Some(Self::spawn(Arc::clone(cache))?);
        }
        let worker = slot.as_mut().unwrap();
        worker.cancel();
        let cancelled = Arc::new(AtomicBool::new(false));
        worker.active = Some((scope, Arc::clone(&cancelled)));
        *worker.slots.request.lock().unwrap() = Some(Pending { job, cancelled });
        // Full means another wake already covers the new request.
        if let Err(TrySendError::Disconnected(_)) = worker.wake.try_send(()) {
            *slot = None;
            return Err("Aperçu audio interrompu".into());
        }
        Ok(())
    }

    pub(super) fn take(&mut self, scope: Scope) -> Option<String> {
        if self.active.as_ref()?.0 != scope {
            self.cancel();
            return None;
        }
        let reply = self.slots.reply.try_lock().ok()?.take()?;
        let _ = self.wake.try_send(());
        Some(reply)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
    }
}

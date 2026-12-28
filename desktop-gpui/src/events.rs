use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};

use omp_core::host::{Event, EventSink};

pub type Waker = Arc<dyn Fn() + Send + Sync>;
type WakerSlot = Mutex<Option<Weak<dyn Fn() + Send + Sync>>>;

static EVENTS: OnceLock<Sender<Event>> = OnceLock::new();
static RECEIVER: OnceLock<Mutex<Receiver<Event>>> = OnceLock::new();
/// 全局只弱持有唤醒回调：会话拆除后它自然失效，不会把 worker 留活。
static WAKER: LazyLock<WakerSlot> = LazyLock::new(|| Mutex::new(None));

struct ChannelEvents;

impl EventSink for ChannelEvents {
    fn emit(&self, event: Event) {
        if let Some(sender) = EVENTS.get() {
            if sender.send(event).is_ok() {
                wake();
            }
        }
    }
}

pub fn set_waker(waker: &Waker) {
    if let Ok(mut current) = WAKER.lock() {
        *current = Some(Arc::downgrade(waker));
    }
}

fn wake_slot(slot: &WakerSlot) {
    let waker = slot
        .lock()
        .ok()
        .and_then(|current| current.as_ref().and_then(Weak::upgrade));
    if let Some(waker) = waker {
        waker();
    }
}

fn wake() {
    wake_slot(&WAKER);
}

pub fn install() {
    let (sender, receiver) = mpsc::channel();
    let _ = EVENTS.set(sender);
    let _ = RECEIVER.set(Mutex::new(receiver));
}

pub fn drain() -> Vec<Event> {
    RECEIVER
        .get()
        .and_then(|receiver| receiver.lock().ok())
        .map(|receiver| receiver.try_iter().collect())
        .unwrap_or_default()
}

pub fn sink() -> Arc<dyn EventSink> {
    Arc::new(ChannelEvents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn weak_waker_runs_and_stops_after_owner_drops() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let waker: Waker = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let slot: WakerSlot = Mutex::new(Some(Arc::downgrade(&waker)));
        wake_slot(&slot);
        wake_slot(&slot);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        drop(waker);
        wake_slot(&slot);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}

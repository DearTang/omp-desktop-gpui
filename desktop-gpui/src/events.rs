use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use omp_core::host::{Event, EventSink};

static EVENTS: OnceLock<Sender<Event>> = OnceLock::new();
static RECEIVER: OnceLock<Mutex<Receiver<Event>>> = OnceLock::new();

struct ChannelEvents;

impl EventSink for ChannelEvents {
    fn emit(&self, event: Event) {
        if let Some(sender) = EVENTS.get() {
            let _ = sender.send(event);
        }
    }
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

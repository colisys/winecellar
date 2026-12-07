use std::sync::Arc;

use crossbeam_channel::Sender;

/// Progress events emitted by long-running core operations. The CLI prints them
/// and the GPUI front-end forwards them into its activity view.
#[derive(Debug, Clone)]
pub enum Event {
    Log(String),
    Phase {
        name: String,
        current: usize,
        total: usize,
    },
    Plan(String),
}

pub trait Reporter: Send + Sync {
    fn report(&self, event: Event);
}

pub struct NoopReporter;

impl Reporter for NoopReporter {
    fn report(&self, _event: Event) {}
}

pub struct StdoutReporter;

impl Reporter for StdoutReporter {
    fn report(&self, event: Event) {
        match event {
            Event::Log(line) | Event::Plan(line) => println!("{line}"),
            Event::Phase {
                name,
                current,
                total,
            } => {
                if total > 0 {
                    println!("==> [{current}/{total}] {name}");
                } else {
                    println!("==> {name}");
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct ChannelReporter {
    tx: Sender<Event>,
}

impl ChannelReporter {
    pub fn new(tx: Sender<Event>) -> Self {
        Self { tx }
    }
}

impl Reporter for ChannelReporter {
    fn report(&self, event: Event) {
        let _ = self.tx.send(event);
    }
}

pub type SharedReporter = Arc<dyn Reporter>;

pub fn shared(reporter: impl Reporter + 'static) -> SharedReporter {
    Arc::new(reporter)
}

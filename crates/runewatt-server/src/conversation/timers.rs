//! Timers set by voice (docs/voice.md, step 6), as HA's are: each belongs to the device it was
//! set on (a satellite), which is told when it starts, changes, is cancelled and finishes, and
//! rings. They live in memory: a restart forgets them, as HA's do.

use parking_lot::Mutex;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::Instant;

/// The most timers one device can have, and the longest one.
pub const MAX_PER_DEVICE: usize = 20;
pub const MAX_SECONDS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Timer {
    pub id: String,
    pub name: Option<String>,
    /// The device it was set on.
    pub device_id: String,
    /// How it was set, as said: hours, minutes, seconds.
    pub start: [u64; 3],
    /// Its seconds left when it last changed (HA's `seconds`).
    pub seconds: u64,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TimerEvent {
    Started(Timer),
    Updated(Timer),
    Cancelled(Timer),
    Finished(Timer),
}

impl TimerEvent {
    pub fn timer(&self) -> &Timer {
        match self {
            TimerEvent::Started(t) | TimerEvent::Updated(t) | TimerEvent::Cancelled(t) | TimerEvent::Finished(t) => t,
        }
    }
}

struct Kept {
    timer: Timer,
    /// When it last changed: what's left counts down from then while it runs.
    since: Instant,
    /// Its ringing, while it runs.
    ring: Option<tokio::task::AbortHandle>,
}

impl Kept {
    fn left(&self) -> Duration {
        let s = Duration::from_secs(self.timer.seconds);
        if self.timer.active { s.saturating_sub(self.since.elapsed()) } else { s }
    }
}

/// Which timers a sentence means: by name, else by how long it was set for, else all of the
/// device's.
#[derive(Debug, Clone, Default)]
pub struct Which {
    pub name: Option<String>,
    pub start: Option<[u64; 3]>,
}

pub struct Timers {
    items: Mutex<Vec<Kept>>,
    events: broadcast::Sender<TimerEvent>,
    me: std::sync::Weak<Timers>,
}

impl Timers {
    pub fn new() -> Arc<Self> {
        Arc::new_cyclic(|me| Timers { items: Mutex::new(Vec::new()), events: broadcast::channel(64).0, me: me.clone() })
    }

    /// Every timer's events, for whichever device each is on.
    pub fn subscribe(&self) -> broadcast::Receiver<TimerEvent> {
        self.events.subscribe()
    }

    fn tell(&self, e: TimerEvent) {
        let _ = self.events.send(e);
    }

    /// A device's timers, oldest first, with their seconds left now.
    pub fn of(&self, device: &str) -> Vec<Timer> {
        self.items
            .lock()
            .iter()
            .filter(|k| k.timer.device_id == device)
            .map(|k| Timer { seconds: k.left().as_secs(), ..k.timer.clone() })
            .collect()
    }

    /// The ids of a device's timers that `which` means.
    pub fn find(&self, device: &str, which: &Which) -> Vec<String> {
        let means = |t: &Timer| match (&which.name, which.start) {
            (Some(name), _) => t.name.as_ref() == Some(name),
            (None, Some(start)) => t.start == start,
            (None, None) => true,
        };
        let items = self.items.lock();
        items.iter().filter(|k| k.timer.device_id == device && means(&k.timer)).map(|k| k.timer.id.clone()).collect()
    }

    /// Start a timer on a device. None when it has too many, or it's too long or short.
    pub fn start(&self, device: &str, name: Option<String>, start: [u64; 3]) -> Option<Timer> {
        let seconds = total(start);
        if seconds == 0 || seconds > MAX_SECONDS {
            return None;
        }
        let mut items = self.items.lock();
        if items.iter().filter(|k| k.timer.device_id == device).count() >= MAX_PER_DEVICE {
            return None;
        }
        let timer = Timer {
            id: hex::encode(rand::random::<[u8; 8]>()),
            name,
            device_id: device.to_owned(),
            start,
            seconds,
            active: true,
        };
        let ring = Some(self.ring(&timer.id, Duration::from_secs(seconds)));
        items.push(Kept { timer: timer.clone(), since: Instant::now(), ring });
        drop(items);
        self.tell(TimerEvent::Started(timer.clone()));
        Some(timer)
    }

    /// Ring when `after` has passed, unless it's changed by then.
    fn ring(&self, id: &str, after: Duration) -> tokio::task::AbortHandle {
        let (me, id) = (self.me.clone(), id.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            let Some(me) = me.upgrade() else { return };
            let done = {
                let mut items = me.items.lock();
                let at = items.iter().position(|k| k.timer.id == id);
                at.map(|i| items.remove(i).timer)
            };
            if let Some(t) = done {
                me.tell(TimerEvent::Finished(Timer { seconds: 0, ..t }));
            }
        })
        .abort_handle()
    }

    /// Change a timer: `f` gets its seconds left and whether it runs, and gives them back.
    fn change(&self, id: &str, f: impl FnOnce(u64, bool) -> (u64, bool)) -> Option<Timer> {
        let mut items = self.items.lock();
        let k = items.iter_mut().find(|k| k.timer.id == id)?;
        let (seconds, active) = f(k.left().as_secs(), k.timer.active);
        if let Some(r) = k.ring.take() {
            r.abort();
        }
        k.timer.seconds = seconds.min(MAX_SECONDS);
        k.timer.active = active;
        k.since = Instant::now();
        if active {
            k.ring = Some(self.ring(id, Duration::from_secs(k.timer.seconds)));
        }
        let t = k.timer.clone();
        drop(items);
        self.tell(TimerEvent::Updated(t.clone()));
        Some(t)
    }

    pub fn pause(&self, id: &str) -> Option<Timer> {
        self.change(id, |s, _| (s, false))
    }

    pub fn resume(&self, id: &str) -> Option<Timer> {
        self.change(id, |s, _| (s, true))
    }

    /// Add (or, negative, take off) seconds.
    pub fn add(&self, id: &str, seconds: i64) -> Option<Timer> {
        self.change(id, |s, active| (s.saturating_add_signed(seconds), active))
    }

    pub fn cancel(&self, id: &str) -> Option<Timer> {
        let mut items = self.items.lock();
        let at = items.iter().position(|k| k.timer.id == id)?;
        let k = items.remove(at);
        drop(items);
        if let Some(r) = &k.ring {
            r.abort();
        }
        let t = Timer { seconds: k.left().as_secs(), ..k.timer };
        self.tell(TimerEvent::Cancelled(t.clone()));
        Some(t)
    }
}

/// Hours, minutes and seconds as seconds; a duration too long to count is as long as can be.
pub fn total([h, m, s]: [u64; 3]) -> u64 {
    h.saturating_mul(3600).saturating_add(m.saturating_mul(60)).saturating_add(s)
}

/// Seconds as hours, minutes and seconds.
pub fn hms(seconds: u64) -> [u64; 3] {
    [seconds / 3600, seconds % 3600 / 60, seconds % 60]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn timers_ring_and_can_be_changed() {
        let timers = Timers::new();
        let mut events = timers.subscribe();
        let t = timers.start("kitchen", Some("pizza".into()), [0, 0, 1]).unwrap();
        assert!(matches!(events.recv().await.unwrap(), TimerEvent::Started(s) if s == t));
        assert_eq!(timers.find("kitchen", &Which { name: Some("pizza".into()), start: None }), [t.id.as_str()]);
        assert!(timers.find("kitchen", &Which { name: Some("eggs".into()), start: None }).is_empty());
        assert!(timers.find("den", &Which::default()).is_empty(), "another device's");
        let rang = tokio::time::timeout(Duration::from_secs(3), events.recv()).await.unwrap().unwrap();
        assert_eq!(rang, TimerEvent::Finished(Timer { seconds: 0, ..t }));
        assert!(timers.of("kitchen").is_empty());

        let t = timers.start("kitchen", None, [0, 5, 0]).unwrap();
        let _ = events.recv().await;
        assert_eq!(timers.find("kitchen", &Which { name: None, start: Some([0, 5, 0]) }), [t.id.as_str()]);
        let p = timers.pause(&t.id).unwrap();
        assert!(!p.active && (299..=300).contains(&p.seconds));
        let more = timers.add(&t.id, 60).unwrap();
        assert!(!more.active && (359..=360).contains(&more.seconds), "added while paused");
        let less = timers.add(&t.id, -1000).unwrap();
        assert_eq!(less.seconds, 0);
        assert!(timers.resume(&t.id).unwrap().active);
        for _ in 0..4 {
            assert!(matches!(events.recv().await.unwrap(), TimerEvent::Updated(_)));
        }
        // Resumed with nothing left, it rings at once.
        assert!(matches!(events.recv().await.unwrap(), TimerEvent::Finished(_)));
        assert!(timers.cancel(&t.id).is_none());

        let t = timers.start("kitchen", None, [0, 1, 0]).unwrap();
        let _ = events.recv().await;
        let gone = timers.cancel(&t.id).unwrap();
        assert_eq!(events.recv().await.unwrap(), TimerEvent::Cancelled(gone));
        assert!(timers.of("kitchen").is_empty());
    }

    #[test]
    fn limits() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        rt.block_on(async {
            let timers = Timers::new();
            assert!(timers.start("k", None, [0, 0, 0]).is_none(), "too short");
            assert!(timers.start("k", None, [25, 0, 0]).is_none(), "too long");
            for _ in 0..MAX_PER_DEVICE {
                assert!(timers.start("k", None, [1, 0, 0]).is_some());
            }
            assert!(timers.start("k", None, [1, 0, 0]).is_none(), "too many");
            assert!(timers.start("other", None, [1, 0, 0]).is_some());
        });
        assert_eq!(hms(3725), [1, 2, 5]);
    }
}

//! The plugin's protocol work, one command at a time, inside the Task.
//!
//! Callbacks put [`Command`]s in a [`Mailbox`]; [`work`] runs each to the
//! end over the controller and leaves an [`Outcome`] for the next callback
//! to apply to entities. Nothing here calls the host, so the same loop runs
//! against rs-matter's light in the native tests. A command is never
//! restarted: a failure becomes an outcome, and polling asks again later.
use crate::controller::{Controller, Description};
use crate::fabric::Node;
use core::task::Poll;
use rs_matter::crypto::Crypto;
use rs_matter::transport::network::Address;
use std::cell::RefCell;
use std::collections::VecDeque;

/// Commands waiting at once; more are refused rather than queued without end.
pub const MAX_COMMANDS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Commission { peer: Address, passcode: u32 },
    Describe(u64),
    Refresh { node: u64, endpoint: u16, dimmable: bool },
    Switch { node: u64, endpoint: u16, on: bool, dimmable: bool },
    Dim { node: u64, endpoint: u16, level: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Commissioned(Node),
    CommissionFailed(String),
    Described(u64, Description),
    Light { node: u64, endpoint: u16, on: bool, level: Option<u8> },
    Unreachable { node: u64, error: String },
}

#[derive(Default)]
pub struct Mailbox {
    commands: RefCell<VecDeque<Command>>,
    outcomes: RefCell<Vec<Outcome>>,
}

impl Mailbox {
    /// Queue a command; `false` when the queue is full.
    pub fn send(&self, command: Command) -> bool {
        let mut q = self.commands.borrow_mut();
        if q.len() >= MAX_COMMANDS {
            return false;
        }
        if !q.contains(&command) {
            q.push_back(command);
        }
        true
    }

    pub fn pending(&self) -> usize {
        self.commands.borrow().len()
    }

    pub fn take_outcomes(&self) -> Vec<Outcome> {
        core::mem::take(&mut *self.outcomes.borrow_mut())
    }

    fn put(&self, outcome: Outcome) {
        self.outcomes.borrow_mut().push(outcome);
    }

    /// The next command. An empty mailbox is `Pending` and costs one check
    /// per poll; the plugin's timer polls again.
    async fn next(&self) -> Command {
        core::future::poll_fn(|_| self.commands.borrow_mut().pop_front().map_or(Poll::Pending, Poll::Ready)).await
    }
}

/// Run commands forever. `now_unix` is the wall clock for certificate validity.
pub async fn work<C: Crypto>(ctl: &Controller<'_, C>, mailbox: &Mailbox, now_unix: impl Fn() -> u64) -> ! {
    loop {
        match mailbox.next().await {
            Command::Commission { peer, passcode } => match ctl.commission(peer, passcode, now_unix()).await {
                Ok(node) => {
                    let id = node.node_id;
                    mailbox.put(Outcome::Commissioned(node));
                    mailbox.commands.borrow_mut().push_front(Command::Describe(id));
                }
                Err(e) => mailbox.put(Outcome::CommissionFailed(e.to_string())),
            },
            Command::Describe(node) => match ctl.describe(node).await {
                Ok(d) => mailbox.put(Outcome::Described(node, d)),
                Err(e) => mailbox.put(Outcome::Unreachable { node, error: e.to_string() }),
            },
            Command::Refresh { node, endpoint, dimmable } => {
                mailbox.put(read(ctl, node, endpoint, dimmable).await);
            }
            Command::Switch { node, endpoint, on, dimmable } => {
                let outcome = match ctl.set_on_off(node, endpoint, on).await {
                    Ok(()) => read(ctl, node, endpoint, dimmable).await,
                    Err(e) => Outcome::Unreachable { node, error: e.to_string() },
                };
                mailbox.put(outcome);
            }
            Command::Dim { node, endpoint, level } => {
                let outcome = match ctl.set_level(node, endpoint, level).await {
                    Ok(()) => read(ctl, node, endpoint, true).await,
                    Err(e) => Outcome::Unreachable { node, error: e.to_string() },
                };
                mailbox.put(outcome);
            }
        }
    }
}

async fn read<C: Crypto>(ctl: &Controller<'_, C>, node: u64, endpoint: u16, dimmable: bool) -> Outcome {
    let on = match ctl.read_on_off(node, endpoint).await {
        Ok(on) => on,
        Err(e) => return Outcome::Unreachable { node, error: e.to_string() },
    };
    let level = if dimmable {
        match ctl.read_level(node, endpoint).await {
            Ok(level) => level,
            Err(e) => return Outcome::Unreachable { node, error: e.to_string() },
        }
    } else {
        None
    };
    Outcome::Light { node, endpoint, on, level }
}

/// Matter levels run 1..=254; entity brightness 1..=255.
pub fn brightness(level: u8) -> u8 {
    ((level.min(254) as u32 * 255 + 127) / 254).max(1) as u8
}

pub fn level(brightness: u8) -> u8 {
    ((brightness as u32 * 254 + 127) / 255).clamp(1, 254) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_and_level_round_trip_at_the_ends() {
        assert_eq!((brightness(1), brightness(254), brightness(127)), (1, 255, 128));
        assert_eq!((level(1), level(255), level(0)), (1, 254, 1));
        for b in 1..=255u8 {
            assert!(brightness(level(b)).abs_diff(b) <= 1);
        }
    }

    #[test]
    fn the_mailbox_is_bounded_and_skips_duplicates() {
        let mb = Mailbox::default();
        assert!(mb.send(Command::Describe(2)));
        assert!(mb.send(Command::Describe(2)));
        assert_eq!(mb.pending(), 1, "the same command twice is one command");
        for n in 0..(MAX_COMMANDS as u64 - 1) {
            assert!(mb.send(Command::Describe(100 + n)));
        }
        assert!(!mb.send(Command::Describe(9)), "full");
    }
}

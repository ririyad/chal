// SPDX-License-Identifier: GPL-3.0-or-later
//! A network made of recorded answers.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::ops::ControlFlow;
use std::time::Duration;

use crate::{Batch, Cursor, Net, Outcome, Reply, Site, SyncError, Update, sync_account};

/// Gives its answers in order and remembers what it was asked.
#[derive(Default)]
pub struct FakeNet {
    answers: RefCell<VecDeque<(u16, String, bool)>>,
    asked: RefCell<Vec<String>>,
    pub slept: Cell<Duration>,
}

impl FakeNet {
    pub fn answer(self, status: u16, body: &str) -> Self {
        self.answers
            .borrow_mut()
            .push_back((status, body.to_owned(), false));
        self
    }

    /// An answer whose connection breaks after `body`.
    pub fn answer_cut_off(self, body: &str) -> Self {
        self.answers
            .borrow_mut()
            .push_back((200, body.to_owned(), true));
        self
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }
}

struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("connection lost"))
    }
}

impl Net for FakeNet {
    fn get(&self, url: &str, _accept: &str) -> Result<Reply, String> {
        self.asked.borrow_mut().push(url.to_owned());
        let (status, body, cut_off) = self
            .answers
            .borrow_mut()
            .pop_front()
            .ok_or("no more answers")?;
        let body = io::Cursor::new(body.into_bytes());
        Ok(Reply {
            status,
            body: if cut_off {
                Box::new(body.chain(Broken))
            } else {
                Box::new(body)
            },
        })
    }

    fn sleep(&self, time: Duration) {
        self.slept.set(self.slept.get() + time);
    }
}

/// Runs a sync to its end and collects the batches.
pub fn run(
    net: &FakeNet,
    site: Site,
    cursors: &[Cursor],
) -> (Vec<Batch>, Result<Outcome, SyncError>) {
    let mut batches = Vec::new();
    let result = sync_account(net, site, "Rook_Fan", cursors, &mut |update| {
        if let Update::Games(batch) = update {
            batches.push(batch);
        }
        ControlFlow::Continue(())
    });
    (batches, result)
}

pub fn ids(batches: &[Batch]) -> Vec<&str> {
    batches
        .iter()
        .flat_map(|batch| &batch.games)
        .map(|game| game.source_id.as_str())
        .collect()
}

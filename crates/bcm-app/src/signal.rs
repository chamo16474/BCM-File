// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Wakes the window as soon as a thread has something for it. A timer of Windows ends up to
//! 16 ms late, which is a whole frame.

use std::future::{Future as _, poll_fn};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::Duration;

use gpui::AsyncApp;

use crate::browser::lock;

/// Looked at that often in tests. Their clock moves only by hand, and they do not allow other
/// threads to wake anything.
const IN_TESTS: Duration = Duration::from_millis(8);

/// One side rings, the other one waits. Rings that nobody has heard yet count as one.
#[derive(Clone, Default)]
pub struct Signal(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    rung: bool,
    waker: Option<Waker>,
}

impl Signal {
    pub fn ring(&self) {
        let waker = {
            let mut state = lock(&self.0);
            state.rung = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Rings when it is dropped, so also if the work ends early or panics.
    pub fn at_end(&self) -> AtEnd {
        AtEnd(self.clone())
    }

    /// Ends with the next ring, or after this time.
    pub async fn wait(&self, most: Duration, cx: &AsyncApp) {
        let most = if cfg!(test) { IN_TESTS } else { most };
        let mut timer = pin!(cx.background_executor().timer(most));
        poll_fn(|cx| {
            {
                let mut state = lock(&self.0);
                if std::mem::take(&mut state.rung) {
                    return Poll::Ready(());
                }
                if !cfg!(test) {
                    state.waker = Some(cx.waker().clone());
                }
            }
            timer.as_mut().poll(cx)
        })
        .await;
    }
}

pub struct AtEnd(Signal);

impl Drop for AtEnd {
    fn drop(&mut self) {
        self.0.ring();
    }
}

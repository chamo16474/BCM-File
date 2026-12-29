// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Long work of the tools: archives, checksums, conversions and so on. Every task has its own
//! thread, shows its progress, and can be stopped.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bcm_ops::Control;
use gpui::{Context, Window};

use crate::browser::{Browser, lock};

const LOOK: Duration = Duration::from_millis(30);
/// Work with items is often over sooner. Then nothing flashes at the bottom of the window.
const SHORT: Duration = Duration::from_millis(500);

/// What the progress of a task counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counts {
    Bytes,
    /// These cannot pause.
    Items,
}

pub struct Task {
    pub id: u64,
    pub title: String,
    pub control: Arc<Control>,
    /// Bytes or items to go through, if known.
    pub total: Option<u64>,
    pub counts: Counts,
    since: Instant,
}

impl Task {
    pub fn is_shown(&self) -> bool {
        self.counts == Counts::Bytes || self.since.elapsed() >= SHORT
    }
}

impl Browser {
    /// Runs `work` in the background, and `then` with its result in the window.
    pub fn run_task<T: Send + 'static>(
        &mut self,
        title: impl Into<String>,
        total: Option<u64>,
        window: &Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Control) -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let title = title.into();
        self.run_counted(title, total, Counts::Bytes, window, cx, work, then);
    }

    #[allow(clippy::too_many_arguments, reason = "each is used once by name")]
    pub fn run_counted<T: Send + 'static>(
        &mut self,
        title: String,
        total: Option<u64>,
        counts: Counts,
        window: &Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Control) -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let id = self.new_id();
        let control = Arc::new(Control::default());
        self.message = None;
        self.tasks.push(Task {
            id,
            title,
            control: control.clone(),
            total,
            counts,
            since: Instant::now(),
        });
        let result = Arc::new(Mutex::new(None));
        let place = result.clone();
        std::thread::spawn(move || {
            let value = work(&control);
            *lock(&place) = Some(value);
        });
        cx.spawn_in(window, async move |this, cx| {
            let value = loop {
                cx.background_executor().timer(LOOK).await;
                // Looked at first: after the end of the thread nothing can be added.
                let ended = Arc::strong_count(&result) == 1;
                let value = lock(&result).take();
                if value.is_some() || ended {
                    break value;
                }
                let look = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    this.mark_taskbar(window);
                    cx.notify();
                };
                if this.update_in(cx, look).is_err() {
                    return;
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.tasks.retain(|task| task.id != id);
                this.mark_taskbar(window);
                match value {
                    Some(value) => then(this, value, window, cx),
                    None => this.message = Some("The work ended because of a fault.".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

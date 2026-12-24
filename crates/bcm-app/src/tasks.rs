// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Long work of the tools: archives, checksums, conversions and so on. Every task has its own
//! thread, shows its progress, and can be stopped.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bcm_ops::Control;
use gpui::{Context, Window};

use crate::browser::{Browser, lock};

const LOOK: Duration = Duration::from_millis(30);

pub struct Task {
    pub id: u64,
    pub title: String,
    pub control: Arc<Control>,
    /// Bytes to go through, if known.
    pub total: Option<u64>,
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
        let id = self.new_id();
        let control = Arc::new(Control::default());
        self.message = None;
        self.tasks.push(Task {
            id,
            title: title.into(),
            control: control.clone(),
            total,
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
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.tasks.retain(|task| task.id != id);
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

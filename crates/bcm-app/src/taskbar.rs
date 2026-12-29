// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Shows the progress of running operations on the button of the window in the taskbar.
//!
//! The taskbar belongs to Explorer, which can hang. So its answers are awaited on an own thread.
//! <https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-itaskbarlist3>

use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx,
};
use windows::Win32::UI::Shell::{
    ITaskbarList3, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList,
};

/// What the button shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Nothing,
    /// Something runs, and nobody knows for how long.
    Busy,
    /// In thousandths.
    Part(u16),
    /// Stands still, or waits for an answer.
    Held(u16),
}

impl Mark {
    /// For everything that runs: what is done and what there is, in bytes or items, and whether
    /// it stands still.
    pub fn of(all: &[(u64, Option<u64>, bool)]) -> Self {
        if all.is_empty() {
            return Self::Nothing;
        }
        let known = all.iter().filter_map(|(done, total, _)| {
            let total = total.filter(|total| *total > 0)?;
            Some((*done).min(total) as f64 / total as f64)
        });
        let (count, sum) = known.fold((0, 0.), |(count, sum), share| (count + 1, sum + share));
        let held = all.iter().all(|(.., held)| *held);
        if count < all.len() && !held {
            return Self::Busy;
        }
        // Each one counts the same, because bytes and items cannot be added up.
        let part = (sum / f64::from(count.max(1) as u32) * 1000.) as u16;
        match held {
            true => Self::Held(part),
            false => Self::Part(part),
        }
    }
}

/// Sends what changed to the thread that talks to the taskbar.
#[derive(Default)]
pub struct Taskbar {
    shown: Mark,
    sender: Option<Sender<(isize, Mark)>>,
}

impl Taskbar {
    /// Returns at once. Nothing happens if the button shows this already.
    pub fn show(&mut self, window: HWND, mark: Mark) {
        if mark == self.shown {
            return;
        }
        self.shown = mark;
        let sender = self.sender.get_or_insert_with(|| {
            let (sender, marks) = channel();
            std::thread::spawn(move || follow(&marks));
            sender
        });
        // Fails if this Windows has no taskbar. Then there is nothing to show either.
        let _ = sender.send((window.0 as isize, mark));
    }
}

/// Ends with the window, or if there is no taskbar.
fn follow(marks: &Receiver<(isize, Mark)>) {
    // SAFETY: the first COM call of this thread, which does nothing else.
    let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    if ready.is_err() {
        return;
    }
    // SAFETY: COM is ready on this thread. It is not ended, because the thread ends right after.
    let list: windows::core::Result<ITaskbarList3> = unsafe {
        CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
            .and_then(|list: ITaskbarList3| list.HrInit().map(|()| list))
    };
    let Ok(list) = list else {
        return;
    };
    while let Ok(mut next) = marks.recv() {
        // Only the latest one matters.
        while let Ok(later) = marks.try_recv() {
            next = later;
        }
        let (window, mark) = (HWND(next.0 as *mut _), next.1);
        let (state, part) = match mark {
            Mark::Nothing => (TBPF_NOPROGRESS, None),
            Mark::Busy => (TBPF_INDETERMINATE, None),
            Mark::Part(part) => (TBPF_NORMAL, Some(part)),
            Mark::Held(part) => (TBPF_PAUSED, Some(part)),
        };
        // SAFETY: Windows checks the handle, and an old one only gives an error.
        unsafe {
            if let Some(part) = part {
                let _ = list.SetProgressValue(window, u64::from(part), 1000);
            }
            let _ = list.SetProgressState(window, state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_shows_all_operations_together() {
        assert_eq!(Mark::of(&[]), Mark::Nothing);
        assert_eq!(Mark::of(&[(5, None, false)]), Mark::Busy);
        assert_eq!(Mark::of(&[(5, Some(10), false)]), Mark::Part(500));
        let two = [(10, Some(10), false), (0, Some(9999), true)];
        assert_eq!(Mark::of(&two), Mark::Part(500));
        assert_eq!(Mark::of(&[(1, Some(4), true)]), Mark::Held(250));
        // More was copied than was there at the start.
        assert_eq!(Mark::of(&[(20, Some(10), false)]), Mark::Part(1000));
        assert_eq!(Mark::of(&[(0, Some(0), false)]), Mark::Busy);
        assert_eq!(Mark::of(&[(0, None, true)]), Mark::Held(0));
    }
}

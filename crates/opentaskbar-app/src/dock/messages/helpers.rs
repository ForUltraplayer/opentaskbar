use crate::dock::*;

pub fn mark_vsync_dropped(hwnd: usize) {
    VSYNC_DROPPED_HWNDS.with(|list| {
        let mut list = list.borrow_mut();
        if !list.contains(&hwnd) {
            list.push(hwnd);
        }
    });
}

pub fn take_vsync_dropped(hwnd: usize) -> bool {
    VSYNC_DROPPED_HWNDS.with(|list| {
        let mut list = list.borrow_mut();
        if let Some(pos) = list.iter().position(|&h| h == hwnd) {
            list.swap_remove(pos);
            true
        } else {
            false
        }
    })
}

pub fn mark_genie_action_dropped(hwnd: usize) {
    GENIE_ACTION_DROPPED_HWNDS.with(|list| {
        let mut list = list.borrow_mut();
        if !list.contains(&hwnd) {
            list.push(hwnd);
        }
    });
}

pub fn take_genie_action_dropped(hwnd: usize) -> bool {
    GENIE_ACTION_DROPPED_HWNDS.with(|list| {
        let mut list = list.borrow_mut();
        if let Some(pos) = list.iter().position(|&h| h == hwnd) {
            list.swap_remove(pos);
            true
        } else {
            false
        }
    })
}

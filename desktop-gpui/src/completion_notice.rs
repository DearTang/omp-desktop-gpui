pub fn should_notify(enabled: bool, window_active: bool) -> bool {
    enabled && !window_active
}

pub fn notify_if_needed(enabled: bool, window_active: bool, window: &mut my_gpui_kit::Window) {
    notify_with(
        enabled,
        window_active,
        || {
            std::thread::spawn(play_done_sound);
        },
        || my_gpui_shell::window_service::request_attention(window),
    );
}

fn play_done_sound() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows_sys::Win32::UI::WindowsAndMessaging::MB_OK;
        unsafe {
            MessageBeep(MB_OK);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = ();
    }
}

pub fn notify_with<F, G>(enabled: bool, window_active: bool, mut sound: F, mut attention: G)
where
    F: FnMut(),
    G: FnMut(),
{
    if should_notify(enabled, window_active) {
        sound();
        attention();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_enabled_inactive_windows_are_notified() {
        assert!(!should_notify(false, false));
        assert!(!should_notify(false, true));
        assert!(!should_notify(true, true));
        assert!(should_notify(true, false));
    }

    #[test]
    fn both_feedback_branches_run_once() {
        let calls = std::cell::Cell::new((0, 0));
        notify_with(
            true,
            false,
            || calls.set((calls.get().0 + 1, calls.get().1)),
            || calls.set((calls.get().0, calls.get().1 + 1)),
        );
        assert_eq!(calls.get(), (1, 1));
    }
}

//! What a second launch should do. The operating-system lock and the window
//! lookup live in the app. This only decides.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchStep {
    /// This process owns the lock and should open the window.
    Start,
    /// A live instance exists. Ask it to show its window, then leave quietly.
    ShowAndExit,
    /// The lock is held by something that is not a live window: a dead pid, or
    /// a leftover file. Clear it and try once more.
    ClearStaleAndRetry,
}

pub fn launch_step(
    got_lock: bool,
    recorded_pid: Option<u32>,
    pid_alive: bool,
    window_found: bool,
) -> LaunchStep {
    if got_lock {
        return LaunchStep::Start;
    }
    let holder_alive = recorded_pid.is_some_and(|pid| pid > 0 && pid_alive);
    if window_found || holder_alive {
        LaunchStep::ShowAndExit
    } else {
        LaunchStep::ClearStaleAndRetry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_instance_is_shown_and_a_dead_lock_is_cleared() {
        assert_eq!(launch_step(true, None, false, false), LaunchStep::Start);
        assert_eq!(
            launch_step(false, Some(42), true, false),
            LaunchStep::ShowAndExit
        );
        assert_eq!(
            launch_step(false, None, false, true),
            LaunchStep::ShowAndExit
        );
        assert_eq!(
            launch_step(false, Some(42), false, false),
            LaunchStep::ClearStaleAndRetry
        );
        assert_eq!(
            launch_step(false, None, false, false),
            LaunchStep::ClearStaleAndRetry
        );
    }
}

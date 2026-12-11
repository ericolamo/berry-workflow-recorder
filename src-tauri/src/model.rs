#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Recording,
    Paused,
    Saving,
}

#[derive(Debug)]
pub enum Command {
    Start,
    Pause,
    Resume,
    Stop,
    Quit,
    Recover,
    /// Replace the exclusion list and rotate the open segment when it changes.
    Exclusions(Vec<String>),
}

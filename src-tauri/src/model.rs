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
    /// Close the open segment and exit. Do not join; the next launch will.
    Shutdown,
    Recover,
}

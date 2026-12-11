//! The only place this repo constructs a child process.
//!
//! On Windows every console-subsystem program (`ffmpeg.exe`, `reg.exe`,
//! `explorer.exe`) would otherwise allocate a console. The installed app is a
//! GUI binary, so those consoles flash on screen. `CREATE_NO_WINDOW` stops that.

use std::ffi::OsStr;
use std::process::Command;

/// `CREATE_NO_WINDOW` from the Windows process creation flags.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Build a child process. On Windows it is created with [`CREATE_NO_WINDOW`].
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(program);
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    {
        Command::new(program)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_no_window_is_the_windows_flag() {
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
    }

    #[test]
    fn helper_builds_a_command() {
        let _ = command("ffmpeg");
    }
}

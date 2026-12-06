//! Words that differ between Windows, macOS and Linux.
//!
//! SyncHopper's messages were written for Windows. Where a message names the
//! computer or the system, it takes that word from here, so the same line
//! reads correctly on a Mac and on Linux. The Windows wording is always the
//! first of the three and must never change by accident: the tests at the
//! bottom of this file pin every one of them.
//!
//! The screens have their own copy of this table in `ui/wording.js`.

/// The three systems SyncHopper runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

/// The system this copy of SyncHopper was built for.
pub const OS: Os = if cfg!(windows) {
    Os::Windows
} else if cfg!(target_os = "macos") {
    Os::Mac
} else {
    Os::Linux
};

impl Os {
    /// One of three wordings, by system.
    pub const fn pick(self, windows: &'static str, mac: &'static str, linux: &'static str) -> &'static str {
        match self {
            Os::Windows => windows,
            Os::Mac => mac,
            Os::Linux => linux,
        }
    }

    /// The name the screens use for this system.
    pub const fn id(self) -> &'static str {
        self.pick("windows", "mac", "linux")
    }
}

/// Each entry makes a function that gives the wording for any system, which
/// the tests use, and a constant holding the wording for this build.
macro_rules! words {
    ($($(#[$doc:meta])* $name:ident, $func:ident: $windows:literal, $mac:literal, $linux:literal;)*) => {
        $(
            $(#[$doc])*
            pub const fn $func(os: Os) -> &'static str {
                os.pick($windows, $mac, $linux)
            }
            $(#[$doc])*
            pub const $name: &str = $func(OS);
        )*
    };
}

words! {
    /// The computer SyncHopper runs on, in the middle of a sentence.
    THIS_PC, this_pc: "this PC", "this Mac", "this computer";
    /// The same at the start of a sentence.
    THIS_PC_CAP, this_pc_cap: "This PC", "This Mac", "This computer";
    /// Some other computer.
    ANOTHER_PC, another_pc: "another PC", "another Mac", "another computer";
    /// The bare word, as in "this kind of PC".
    PC, pc: "PC", "Mac", "computer";
    /// A folder on the computer, as opposed to one in the cloud.
    THAT_PC_FOLDER, that_pc_folder: "That PC folder", "That folder on this Mac", "That folder on this computer";
    /// The system, when it is the one doing something.
    OS_NAME, os_name: "Windows", "macOS", "Linux";
    /// Where a file name has to be usable.
    ON_OS, on_os: "on Windows", "on a Mac", "on Linux";
    /// The setting that opens SyncHopper when the person signs in.
    START_WITH_OS, start_with_os: "start with Windows", "open at login", "start when you sign in";
    /// What to check when a secure connection fails because of the clock.
    CHECK_CLOCK, check_clock:
        "Check that this PC's date and time are correct.",
        "Check that this Mac's date and time are correct.",
        "Check that this computer's date and time are correct.";
    /// The system would not run the sync engine at all.
    ENGINE_BLOCKED, engine_blocked:
        "This PC blocked SyncHopper's sync engine, so nothing can sync right now. Usually that's Smart App Control or antivirus software. SyncHopper tries again by itself.",
        "This Mac blocked SyncHopper's sync engine, so nothing can sync right now. Usually that's security software. SyncHopper tries again by itself.",
        "This computer would not run SyncHopper's sync engine, so nothing can sync right now. SyncHopper tries again by itself.";
    /// The saved sign-in can't be unlocked here.
    LOCKED_SIGNINS, locked_signins:
        "SyncHopper can't read the saved sign-in on this PC. Open this account's settings and choose Reconnect.",
        "SyncHopper can't read the saved sign-in on this Mac. Open this account's settings and choose Reconnect.",
        "SyncHopper can't read the saved sign-in on this computer. Open this account's settings and choose Reconnect.";
    /// A file the system does not let SyncHopper touch.
    FILE_DENIED, file_denied:
        "Windows wouldn't let SyncHopper read or write this file.",
        "macOS wouldn't let SyncHopper read or write this file. Check the file's permissions, and SyncHopper under System Settings, Privacy & Security, Files and Folders.",
        "This file's permissions don't let SyncHopper read or write it.";
    /// A synced folder on a disk that is not connected.
    DRIVE_UNREACHABLE, drive_unreachable:
        "Windows can't reach the drive this folder is on. It may be unplugged.",
        "This Mac can't reach the disk this folder is on. It may be unplugged.",
        "This computer can't reach the disk this folder is on. It may be unplugged.";
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Windows wording, exactly as it was before SyncHopper ran anywhere
    /// else. If one of these fails, a Windows message changed.
    #[test]
    fn the_windows_wording_is_unchanged() {
        let w = Os::Windows;
        assert_eq!(this_pc(w), "this PC");
        assert_eq!(this_pc_cap(w), "This PC");
        assert_eq!(another_pc(w), "another PC");
        assert_eq!(pc(w), "PC");
        assert_eq!(that_pc_folder(w), "That PC folder");
        assert_eq!(os_name(w), "Windows");
        assert_eq!(on_os(w), "on Windows");
        assert_eq!(start_with_os(w), "start with Windows");
        assert_eq!(check_clock(w), "Check that this PC's date and time are correct.");
        assert_eq!(
            engine_blocked(w),
            "This PC blocked SyncHopper's sync engine, so nothing can sync right now. Usually that's Smart App Control or antivirus software. SyncHopper tries again by itself."
        );
        assert_eq!(locked_signins(w), "SyncHopper can't read the saved sign-in on this PC. Open this account's settings and choose Reconnect.");
        assert_eq!(file_denied(w), "Windows wouldn't let SyncHopper read or write this file.");
        assert_eq!(drive_unreachable(w), "Windows can't reach the drive this folder is on. It may be unplugged.");
        assert_eq!(w.id(), "windows");
    }

    #[test]
    fn a_mac_and_linux_never_mention_windows_or_a_pc() {
        for os in [Os::Mac, Os::Linux] {
            for text in [
                this_pc(os),
                this_pc_cap(os),
                another_pc(os),
                pc(os),
                that_pc_folder(os),
                os_name(os),
                on_os(os),
                start_with_os(os),
                check_clock(os),
                engine_blocked(os),
                locked_signins(os),
                file_denied(os),
                drive_unreachable(os),
            ] {
                assert!(!text.contains("Windows") && !text.contains("PC") && !text.contains("Smart App Control"), "{os:?}: {text}");
                assert!(!text.contains('\u{2014}'), "{text}");
            }
        }
        assert_eq!(this_pc(Os::Mac), "this Mac");
        assert_eq!(this_pc(Os::Linux), "this computer");
        assert_eq!(on_os(Os::Mac), "on a Mac");
    }

    #[test]
    fn this_build_uses_its_own_systems_wording() {
        assert_eq!(THIS_PC, this_pc(OS));
        assert_eq!(ENGINE_BLOCKED, engine_blocked(OS));
        assert_eq!(OS == Os::Windows, cfg!(windows));
    }
}

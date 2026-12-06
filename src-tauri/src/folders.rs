//! Which folders SyncHopper refuses to sync on a Mac and on Linux.
//!
//! The Windows rules are in `util::system_folder_reason` and are not part of
//! this file. That function hands over to `unix_folder_reason` on the other
//! two systems.

use crate::wording::Os;

/// macOS's own folders. Anything inside them is refused.
const MAC_SYSTEM: [&str; 14] = [
    "/System", "/Library", "/Applications", "/bin", "/sbin", "/usr", "/etc", "/var", "/private", "/dev", "/cores", "/opt", "/tmp", "/Network",
];

/// Linux's own folders. Anything inside them is refused.
const LINUX_SYSTEM: [&str; 17] = [
    "/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/libx32", "/proc", "/sbin", "/sys", "/usr", "/var", "/opt", "/snap", "/run", "/lost+found",
];

/// Why a folder must not be synced on a Mac or on Linux, or None when it is
/// fine. `os` and `env` are passed in so both sets of rules can be tested on
/// any system.
pub fn unix_folder_reason(path: &str, os: Os, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mac = os == Os::Mac;
    // A Mac's disk does not tell capitals from small letters, so neither do
    // its rules.
    let norm = |p: &str| {
        let mut p = if mac { p.to_lowercase() } else { p.to_string() };
        while p.len() > 1 && p.ends_with('/') {
            p.pop();
        }
        p
    };
    let path = norm(path);
    let inside = |outer: &str| {
        let outer = norm(outer);
        path == outer || (path.starts_with(&outer) && path[outer.len()..].starts_with('/'))
    };
    let system = if mac {
        "That's a macOS system folder. Syncing it could break apps or macOS itself. Pick a folder of your own."
    } else {
        "That's a system folder. Syncing it could break programs. Pick a folder of your own."
    };
    let users = if mac {
        "That folder holds every user account on this Mac. Pick a folder of your own."
    } else {
        "That folder holds every user account on this computer. Pick a folder of your own."
    };
    if path == "/" {
        return Some(system.into());
    }
    if let Some(home) = env("HOME").map(|h| norm(&h)).filter(|h| h.len() > 1) {
        if path == home {
            return Some(
                if mac {
                    "That's your whole home folder, which includes settings files apps keep open. Pick a folder inside it instead, like Documents."
                } else {
                    "That's your whole home folder, which includes settings files programs keep open. Pick a folder inside it instead, like Documents."
                }
                .into(),
            );
        }
        if mac {
            let library = format!("{home}/library");
            if path == library {
                return Some("That folder holds settings files that programs keep open all the time. Pick a folder of your own instead.".into());
            }
            if inside(&format!("{library}/mobile documents")) {
                return Some("This folder is inside iCloud Drive, which iCloud already syncs. Choose a folder outside it.".into());
            }
        }
        // A person's own folders are never system folders, wherever the home
        // folder is. Some Linux systems keep it under /var.
        if inside(&home) {
            return None;
        }
        if let Some(parent) = home.rfind('/').map(|i| home[..i].to_string()).filter(|p| p.len() > 1) {
            if path == parent {
                return Some(users.into());
            }
        }
    }
    if path == norm(if mac { "/Users" } else { "/home" }) {
        return Some(users.into());
    }
    if mac {
        // The list of disks itself. A folder on one of the disks is fine.
        if path == norm("/Volumes") {
            return Some(system.into());
        }
    } else if inside("/run/media") {
        // Where some Linux systems connect plugged-in disks.
        return None;
    }
    let dirs: &[&str] = if mac { &MAC_SYSTEM } else { &LINUX_SYSTEM };
    if dirs.iter().any(|dir| inside(dir)) {
        return Some(system.into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(dir: &'static str) -> impl Fn(&str) -> Option<String> {
        move |name: &str| if name == "HOME" { Some(dir.to_string()) } else { None }
    }

    #[test]
    fn a_macs_own_folders_are_refused() {
        let env = home("/Users/robert");
        let why = |p: &str| unix_folder_reason(p, Os::Mac, &env);
        for p in ["/", "/System", "/System/Library", "/Library/Preferences", "/Applications/Safari.app", "/usr/local/bin", "/private/var/folders/ab", "/var/folders/ab/T", "/tmp/x", "/Volumes", "/opt/homebrew", "/etc"] {
            assert_eq!(why(p).as_deref(), Some("That's a macOS system folder. Syncing it could break apps or macOS itself. Pick a folder of your own."), "{p}");
        }
        // Capitals make no difference on a Mac.
        assert!(why("/system/library").is_some() && why("/APPLICATIONS").is_some());
        assert_eq!(why("/Users/robert").as_deref(), Some("That's your whole home folder, which includes settings files apps keep open. Pick a folder inside it instead, like Documents."));
        assert_eq!(why("/Users/Robert/").as_deref(), why("/Users/robert").as_deref());
        assert_eq!(why("/Users").as_deref(), Some("That folder holds every user account on this Mac. Pick a folder of your own."));
        assert_eq!(why("/Users/robert/Library").as_deref(), Some("That folder holds settings files that programs keep open all the time. Pick a folder of your own instead."));
        for p in ["/Users/robert/Library/Mobile Documents", "/Users/robert/Library/Mobile Documents/com~apple~CloudDocs/Taxes"] {
            assert_eq!(why(p).as_deref(), Some("This folder is inside iCloud Drive, which iCloud already syncs. Choose a folder outside it."), "{p}");
        }
        // Ordinary folders, including ones that only start with the same letters.
        for p in [
            "/Users/robert/Documents",
            "/Users/robert/Koofr/Taxes",
            "/Users/robert/Library/Application Support/SomeGame/Saves",
            "/Users/robert/work/_temp/.tmpAbc/pc/Koofr",
            "/Users/Shared/Team",
            "/Volumes/Backup/Photos",
            "/Systematic",
            "/Users/robert/usr",
        ] {
            assert_eq!(why(p), None, "{p}");
        }
    }

    #[test]
    fn linuxs_own_folders_are_refused() {
        let env = home("/home/robert");
        let why = |p: &str| unix_folder_reason(p, Os::Linux, &env);
        for p in ["/", "/etc/ssh", "/usr/share", "/var/lib", "/boot", "/proc/1", "/opt/app", "/snap/core", "/run/user/1000", "/lib64"] {
            assert_eq!(why(p).as_deref(), Some("That's a system folder. Syncing it could break programs. Pick a folder of your own."), "{p}");
        }
        assert_eq!(why("/home/robert/").as_deref(), Some("That's your whole home folder, which includes settings files programs keep open. Pick a folder inside it instead, like Documents."));
        assert_eq!(why("/home").as_deref(), Some("That folder holds every user account on this computer. Pick a folder of your own."));
        // Linux does tell capitals from small letters, and a Mac's folder names mean nothing here.
        for p in ["/home/robert/Documents", "/home/robert/Koofr/Taxes", "/tmp/.tmpAbc/pc/Koofr", "/media/robert/Backup", "/run/media/robert/Backup/Photos", "/mnt/data", "/srv/share", "/Etc", "/home/Robert", "/Applications", "/System", "/home/robert/Library"] {
            assert_eq!(why(p), None, "{p}");
        }
    }

    #[test]
    fn a_home_folder_kept_under_var_still_works() {
        let env = home("/var/home/robert");
        let why = |p: &str| unix_folder_reason(p, Os::Linux, &env);
        assert_eq!(why("/var/home/robert/Documents"), None);
        assert!(why("/var/home/robert").unwrap().contains("whole home folder"));
        assert!(why("/var/home").unwrap().contains("every user account"));
        assert!(why("/var/lib").unwrap().contains("system folder"));
    }

    #[test]
    fn nothing_here_mentions_windows() {
        let env = home("/Users/robert");
        for os in [Os::Mac, Os::Linux] {
            for p in ["/", "/usr", "/Users/robert", "/Users", "/home", "/Users/robert/Library", "/Users/robert/Library/Mobile Documents/x"] {
                if let Some(text) = unix_folder_reason(p, os, &env) {
                    assert!(!text.contains("Windows") && !text.contains("PC") && !text.contains('\u{2014}'), "{text}");
                }
            }
        }
    }
}

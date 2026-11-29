//! What SyncHopper knows about each cloud service it works with: its name,
//! how an account signs in, and the rules and limits that are particular to
//! it. Everything else in the app is the same for every service.

use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Provider {
    /// Saved with each account, so it never changes.
    pub id: &'static str,
    /// The service's name as people know it.
    pub name: &'static str,
    /// What the sync engine calls this kind of account.
    pub kind: &'static str,
    /// How an account signs in: "password" (an email and a password made for
    /// apps), "browser" (the service's own sign-in page), "keys" (an email
    /// and the account password, used once to sign in and unlock the
    /// account's keys; only the keys are saved) or "token" (an access token
    /// made in the service's own settings).
    pub sign_in: &'static str,
    /// Whether new accounts talk HTTP/2. Koofr uploads are much slower with
    /// it, so Koofr starts with it off.
    pub http2_default: bool,
    /// The HTTP/2 choice is only offered where it matters.
    pub http2_choice: bool,
    /// The request rate the service asks apps to stay under, where it has
    /// one. Offered as a setting, off by default.
    pub request_limit: Option<u32>,
    /// The longest path the service accepts, in characters.
    pub max_path: Option<usize>,
    /// The service refuses emoji and some other symbols in names.
    pub refuses_emoji: bool,
    /// The drive letter suggested first.
    pub letter: &'static str,
    /// Signing in also needs to know which of the user's drives to use
    /// (kDrive: the number in the kDrive's web address).
    pub asks_drive: bool,
    /// The service only tells other apps a file's size and when it was
    /// uploaded: not when it was last changed, and no checksum. SyncHopper
    /// then keeps its own record of the cloud side (see `sizesonly`), and
    /// "Newest wins" cannot apply.
    pub sizes_only: bool,
    /// Settings the engine is given when the account signs in, besides the
    /// sign-in itself. None of them is a secret.
    pub signin_extra: &'static [(&'static str, &'static str)],
    /// Lines added to every synced folder's ignore list: names the service
    /// will not store, left out so they are never tried and never reported.
    pub left_out: &'static [&'static str],
}

pub const KOOFR: Provider = Provider {
    id: "koofr",
    name: "Koofr",
    kind: "koofr",
    sign_in: "password",
    http2_default: false,
    http2_choice: true,
    request_limit: Some(40),
    max_path: Some(1023),
    refuses_emoji: true,
    letter: "K",
    asks_drive: false,
    sizes_only: false,
    signin_extra: &[],
    left_out: &[],
};

pub const PCLOUD: Provider = Provider {
    id: "pcloud",
    name: "pCloud",
    kind: "pcloud",
    sign_in: "browser",
    http2_default: true,
    http2_choice: false,
    request_limit: None,
    max_path: None,
    refuses_emoji: false,
    letter: "P",
    asks_drive: false,
    sizes_only: false,
    signin_extra: &[],
    left_out: &[],
};

pub const FILEN: Provider = Provider {
    id: "filen",
    name: "Filen",
    kind: "filen",
    sign_in: "keys",
    http2_default: true,
    http2_choice: false,
    request_limit: None,
    max_path: None,
    refuses_emoji: false,
    letter: "F",
    asks_drive: false,
    sizes_only: false,
    signin_extra: &[],
    left_out: &[],
};

/// Infomaniak's kDrive. Signs in on Infomaniak's own page, and needs to be
/// told which kDrive to use, since one sign-in can have several.
pub const KDRIVE: Provider = Provider {
    id: "kdrive",
    name: "kDrive",
    kind: "kdrive",
    sign_in: "browser",
    http2_default: true,
    http2_choice: false,
    request_limit: None,
    max_path: None,
    refuses_emoji: false,
    letter: "I",
    asks_drive: true,
    sizes_only: false,
    signin_extra: &[],
    left_out: &[],
};

/// Drime. Signs in with a token made in Drime's settings. Drime tells other
/// apps a file's size and upload time only, so it gets the extra care in
/// `sizesonly`.
pub const DRIME: Provider = Provider {
    id: "drime",
    name: "Drime",
    kind: "drime",
    sign_in: "token",
    http2_default: true,
    http2_choice: false,
    request_limit: None,
    max_path: None,
    refuses_emoji: false,
    letter: "R",
    asks_drive: false,
    sizes_only: true,
    signin_extra: &[],
    left_out: &[],
};

/// Dropbox. Signs in on Dropbox's own page, through the engine's own
/// registration with Dropbox, so that page names rclone.
///
/// Dropbox Paper documents are hidden: the engine can only fetch them as
/// converted copies and cannot send them back, which has no place in a
/// two-way sync. And the names Dropbox itself refuses to store are left out
/// of every synced folder, in any mix of capitals, so they are never tried.
pub const DROPBOX: Provider = Provider {
    id: "dropbox",
    name: "Dropbox",
    kind: "dropbox",
    sign_in: "browser",
    http2_default: true,
    http2_choice: false,
    request_limit: None,
    max_path: None,
    refuses_emoji: false,
    // Not D: a PC often has a disc drive or card reader there, which looks
    // free while it is empty.
    letter: "X",
    asks_drive: false,
    sizes_only: false,
    signin_extra: &[("skip_exports", "true")],
    left_out: &[r"- {{(?i)(^|.*/)(desktop\.ini|thumbs\.db|\.ds_store|\.dropbox|\.dropbox\.attr)}}"],
};

/// Nextcloud. Not one service at one address: every account is on a server
/// of the person's own or one a provider runs, so the sign-in starts with
/// that server's address ("server"). See `nextcloud`.
pub const NEXTCLOUD: Provider = Provider {
    id: "nextcloud",
    name: "Nextcloud",
    kind: "webdav",
    sign_in: "server",
    http2_default: true,
    http2_choice: false,
    request_limit: None,
    max_path: None,
    refuses_emoji: false,
    letter: "N",
    asks_drive: false,
    sizes_only: false,
    signin_extra: &[],
    left_out: &[],
};

/// In the order the Add cloud provider screen lists them.
pub static ALL: [&Provider; 7] = [&KOOFR, &PCLOUD, &FILEN, &KDRIVE, &DRIME, &DROPBOX, &NEXTCLOUD];

/// The kDrive's number, from what someone typed or pasted: the number
/// itself, or the address of the kDrive in a browser, which has the number
/// after "/drive/".
pub fn kdrive_id(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let digits = |s: &str| -> String { s.chars().take_while(|c| c.is_ascii_digit()).collect() };
    let id = if !typed.is_empty() && typed.chars().all(|c| c.is_ascii_digit()) {
        typed.to_string()
    } else {
        let lower = typed.to_ascii_lowercase();
        let at = lower.find("/drive/")?;
        digits(&typed[at + "/drive/".len()..])
    };
    (!id.is_empty() && id.len() <= 12 && id.chars().any(|c| c != '0')).then_some(id)
}

pub fn find(id: &str) -> Option<&'static Provider> {
    ALL.iter().copied().find(|p| p.id == id)
}

/// The provider for a saved account. An id this version doesn't know (a
/// file from a newer version) is treated as Koofr rather than failing.
pub fn get(id: &str) -> &'static Provider {
    find(id).unwrap_or(&KOOFR)
}

pub const KOOFR_PASSWORD_URL: &str = "https://app.koofr.net/app/admin/preferences/password";
/// Drime's web app, where a token is made under Settings, Developer.
pub const DRIME_URL: &str = "https://app.drime.cloud/";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_are_found_by_id() {
        assert_eq!(get("pcloud").name, "pCloud");
        assert_eq!(get("filen").sign_in, "keys");
        assert_eq!((get("kdrive").name, get("kdrive").sign_in, get("kdrive").asks_drive), ("kDrive", "browser", true));
        assert!(ALL.iter().filter(|p| p.asks_drive).count() == 1);
        assert_eq!((get("drime").name, get("drime").sign_in, get("drime").kind), ("Drime", "token", "drime"));
        // Only Drime gets the sizes-only care, and every id is its own.
        assert_eq!(ALL.iter().filter(|p| p.sizes_only).map(|p| p.id).collect::<Vec<_>>(), vec!["drime"]);
        assert_eq!((get("dropbox").name, get("dropbox").sign_in, get("dropbox").kind, get("dropbox").sizes_only), ("Dropbox", "browser", "dropbox", false));
        assert_eq!(get("dropbox").signin_extra, &[("skip_exports", "true")]);
        assert_eq!((get("nextcloud").name, get("nextcloud").sign_in, get("nextcloud").kind, get("nextcloud").sizes_only), ("Nextcloud", "server", "webdav", false));
        assert_eq!(ALL.iter().filter(|p| p.sign_in == "server").count(), 1);
        // Only Dropbox adds to the ignore list, so no other account's
        // folders have their sync record rebuilt by this.
        assert_eq!(ALL.iter().filter(|p| !p.left_out.is_empty()).map(|p| p.id).collect::<Vec<_>>(), vec!["dropbox"]);
        assert!(ALL.iter().all(|p| p.left_out.iter().all(|l| l.starts_with("- "))));
        let mut ids: Vec<&str> = ALL.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ALL.len(), "every service has an id of its own");
    }

    #[test]
    fn the_kdrive_number_is_found_in_what_people_paste() {
        // The address forms rclone's own help and kDrive's web app show.
        for typed in [
            "654321",
            "  654321\n",
            "https://ksuite.infomaniak.com/1234567/kdrive/app/drive/654321/files/5",
            "https://ksuite.infomaniak.com/kdrive/app/drive/654321/files",
            "https://kdrive.infomaniak.com/app/drive/654321/files/12/preview",
            "kdrive.infomaniak.com/app/Drive/654321",
            "https://kdrive.infomaniak.com/app/drive/654321?x=1",
        ] {
            assert_eq!(kdrive_id(typed).as_deref(), Some("654321"), "{typed:?}");
        }
        // A number with a zero in front is kept as typed.
        assert_eq!(kdrive_id("0654321").as_deref(), Some("0654321"));
        for typed in ["", "   ", "my drive", "https://ksuite.infomaniak.com/1234567/kdrive/app/", "https://kdrive.infomaniak.com/app/drive/", "/drive/abc", "12a34", "0", "1234567890123"] {
            assert_eq!(kdrive_id(typed), None, "{typed:?}");
        }
        assert_eq!(get("something-new").id, "koofr");
        assert!(find("something-new").is_none());
        let mut ids: Vec<&str> = ALL.iter().map(|p| p.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), ALL.len());
    }
}

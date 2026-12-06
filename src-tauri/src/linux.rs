//! What SyncHopper does on a Linux desktop that Windows does differently:
//! the tray, pausing on battery, the saved sign-in key, the drive's helper,
//! bookmarks in the file manager, right-click entries and the app launcher.
//!
//! The file is compiled on every system so its plain logic is tested
//! everywhere, but nothing here touches a desktop until the real app calls
//! `enable()`, and that only does anything on Linux. Tests never call it, so
//! they never change the bookmarks, the keyring or anything else that belongs
//! to whoever runs them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Called once by the real app. Until then every function here that would
/// touch the desktop does nothing.
pub fn enable() {
    if cfg!(target_os = "linux") {
        ENABLED.store(true, Ordering::SeqCst);
    }
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// The folders a Linux desktop keeps a person's settings and data in.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub home: PathBuf,
    /// Usually ~/.config
    pub config: PathBuf,
    /// Usually ~/.local/share
    pub data: PathBuf,
}

impl Dirs {
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Option<Dirs> {
        let home = PathBuf::from(env("HOME").filter(|h| h.starts_with('/') && h.len() > 1)?);
        let pick = |name: &str, fallback: &str| env(name).filter(|v| v.starts_with('/')).map(PathBuf::from).unwrap_or_else(|| home.join(fallback));
        Some(Dirs { config: pick("XDG_CONFIG_HOME", ".config"), data: pick("XDG_DATA_HOME", ".local/share"), home })
    }

    pub fn real() -> Option<Dirs> {
        Dirs::from_env(&|name| std::env::var(name).ok())
    }

    /// Where SyncHopper keeps its own helper files for the desktop.
    fn own(&self) -> PathBuf {
        self.data.join("synchopper")
    }
}

fn write_file(path: &Path, text: &str, executable: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if std::fs::read_to_string(path).ok().as_deref() != Some(text) {
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let _ = executable;
    Ok(())
}

/// A program on the PATH, or in the usual system folders.
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .chain(["/usr/bin", "/bin", "/usr/local/bin", "/usr/sbin", "/sbin"].into_iter().map(PathBuf::from))
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

// ----- how SyncHopper was installed --------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Install {
    /// Run from an AppImage file, at this path.
    AppImage(PathBuf),
    /// Installed from a .deb or .rpm.
    Package,
    /// Anything else, such as a build run from its folder.
    Other,
}

pub fn install_kind_from(appimage: Option<String>, exe: Option<PathBuf>) -> Install {
    if let Some(path) = appimage.map(PathBuf::from).filter(|p| p.is_absolute()) {
        return Install::AppImage(path);
    }
    match exe {
        Some(p) if p.starts_with("/usr") || p.starts_with("/opt") => Install::Package,
        _ => Install::Other,
    }
}

pub fn install_kind() -> Install {
    install_kind_from(std::env::var("APPIMAGE").ok(), std::env::current_exe().ok())
}

/// "appimage", "package" or "other", for the screens.
pub fn install_id() -> &'static str {
    match install_kind() {
        Install::AppImage(_) => "appimage",
        Install::Package => "package",
        Install::Other => "other",
    }
}

/// The program file to start SyncHopper with. From an AppImage that is the
/// AppImage itself, not the copy of the program inside it, which only exists
/// while it runs.
pub fn launch_path(exe: &Path) -> PathBuf {
    match install_kind() {
        Install::AppImage(path) => path,
        _ => exe.to_path_buf(),
    }
}

// ----- programs started from an AppImage ----------------------------------

/// What has to change in the environment before a program that is not part
/// of SyncHopper is started from an AppImage copy.
///
/// An AppImage carries its own copies of many of the system's libraries, and
/// points a long list of settings at them. Everything it starts inherits
/// those settings. A browser or file manager started that way looks for its
/// libraries inside SyncHopper, and on a system newer than the one SyncHopper
/// was built on it does not start at all.
///
/// So anything that points into the AppImage is taken back out. Each change
/// is a name with its new value, or `None` to take the name away.
pub fn outside_changes(vars: &[(String, String)], appdir: &str) -> Vec<(String, Option<String>)> {
    let appdir = appdir.trim_end_matches('/');
    if !appdir.starts_with('/') || appdir.len() < 2 {
        return Vec::new();
    }
    let inside = |piece: &str| piece.strip_prefix(appdir).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    let mut changes = Vec::new();
    for (name, value) in vars {
        // Set by the AppImage, about the AppImage. GTK_THEME is forced by it too.
        if matches!(name.as_str(), "APPDIR" | "APPIMAGE" | "ARGV0" | "OWD" | "GTK_THEME") {
            changes.push((name.clone(), None));
            continue;
        }
        if !value.split(':').any(inside) {
            continue;
        }
        let mut kept: Vec<&str> = value.split(':').filter(|piece| !piece.is_empty() && !inside(piece)).collect();
        // The AppImage puts /usr/share in the list of data folders even when
        // there was no list, and a list of only that hides the usual ones.
        if name == "XDG_DATA_DIRS" && kept == ["/usr/share"] {
            kept.clear();
        }
        changes.push((name.clone(), (!kept.is_empty()).then(|| kept.join(":"))));
    }
    changes
}

/// The folder an AppImage copy runs from, and `None` for every other copy.
fn appimage_dir() -> Option<String> {
    if !enabled() {
        return None;
    }
    std::env::var("APPIMAGE").ok().filter(|p| p.starts_with('/'))?;
    std::env::var("APPDIR").ok().filter(|p| p.starts_with('/') && p.len() > 1)
}

/// The changes for this copy: none unless it is an AppImage.
fn outside_env() -> Vec<(String, Option<String>)> {
    let Some(appdir) = appimage_dir() else { return Vec::new() };
    let vars: Vec<(String, String)> = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
    outside_changes(&vars, &appdir)
}

/// Gives a program that is not part of SyncHopper the environment it would
/// have had if SyncHopper were not an AppImage. Does nothing in any other copy.
pub fn plain_env(cmd: &mut std::process::Command) {
    for (name, value) in outside_env() {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        };
    }
}

/// The same, for the commands that are waited on in the background.
pub fn plain_env_tokio(cmd: &mut tokio::process::Command) {
    for (name, value) in outside_env() {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        };
    }
}

/// Opens a web page, file or folder with the desktop's own program for it,
/// from an AppImage copy. `false` means nothing was started here, and the
/// usual way of opening things should be used: that is every other copy, and
/// a desktop without the standard `xdg-open`.
pub fn open_outside(target: &str) -> bool {
    let Some(appdir) = appimage_dir() else { return false };
    let Some(program) = which("xdg-open").filter(|p| !p.starts_with(&appdir)) else { return false };
    let mut cmd = std::process::Command::new(program);
    cmd.arg(target).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    plain_env(&mut cmd);
    // An AppImage runs from inside itself. What it opens should not.
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_dir()) {
        cmd.current_dir(home);
    }
    match cmd.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

/// Starts SyncHopper again in a couple of seconds, with the same arguments.
/// Used when this copy was started while an earlier one was still closing:
/// the two cannot hand over, so this copy steps aside and comes back once the
/// earlier one has gone. It only ever does this once in a row.
pub fn start_again_shortly() {
    const MARK: &str = "SYNCHOPPER_STARTED_AGAIN";
    if std::env::var_os(MARK).is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let program = launch_path(&exe);
    let mut cmd = std::process::Command::new("/bin/sh");
    plain_env(&mut cmd);
    let _ = cmd
        .arg("-c")
        .arg("sleep 2; exec \"$0\" \"$@\"")
        .arg(program)
        .args(std::env::args_os().skip(1))
        .env(MARK, "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

// ----- the tray -----------------------------------------------------------

/// Whether this desktop shows tray icons. Without one, SyncHopper runs in the
/// background and is opened from the apps menu.
pub async fn tray_available() -> bool {
    if !enabled() {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        tokio::time::timeout(Duration::from_secs(3), bus::has_owner("org.kde.StatusNotifierWatcher")).await.ok().flatten().unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

static TRAY: AtomicBool = AtomicBool::new(true);

/// Looks again for a tray and remembers the answer for `has_tray`.
pub async fn refresh_tray() -> bool {
    let tray = tray_available().await;
    TRAY.store(tray, Ordering::SeqCst);
    tray
}

/// What the last look found. True until the first look, and always true off
/// Linux.
pub fn has_tray() -> bool {
    TRAY.load(Ordering::SeqCst)
}

/// What the screens need to know about this desktop. Nothing off Linux.
pub fn desktop_view() -> serde_json::Value {
    if !cfg!(target_os = "linux") || !enabled() {
        return serde_json::Value::Null;
    }
    static MANAGERS: OnceLock<Vec<&'static str>> = OnceLock::new();
    let managers = MANAGERS.get_or_init(|| {
        let found = installed_file_managers();
        FILE_MANAGERS.iter().filter(|(fm, _)| found.contains(fm)).map(|(_, name)| *name).collect()
    });
    serde_json::json!({ "tray": has_tray(), "install": install_id(), "file_managers": managers })
}

// ----- battery and metered connections -----------------------------------

/// Whether a laptop is running on its battery, read from the kernel's own
/// list of power supplies under `root` (normally /sys/class/power_supply).
pub fn on_battery_in(root: &Path) -> Option<bool> {
    let read = |dir: &Path, name: &str| std::fs::read_to_string(dir.join(name)).ok().map(|t| t.trim().to_string());
    let mut batteries = 0;
    let mut discharging = false;
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path();
        // A mouse or a headset has a battery too. Those say "Device".
        if read(&dir, "type").as_deref() != Some("Battery") || read(&dir, "scope").as_deref() == Some("Device") {
            continue;
        }
        batteries += 1;
        if read(&dir, "status").as_deref() == Some("Discharging") {
            discharging = true;
        }
    }
    Some(batteries > 0 && discharging)
}

pub fn on_battery() -> Option<bool> {
    if !enabled() {
        return None;
    }
    on_battery_in(Path::new("/sys/class/power_supply"))
}

/// What NetworkManager's "Metered" number means. 1 is yes, 3 is "probably".
pub fn metered_from(value: u32) -> Option<bool> {
    match value {
        1 | 3 => Some(true),
        2 | 4 => Some(false),
        _ => None,
    }
}

pub async fn metered() -> Option<bool> {
    if !enabled() {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        tokio::time::timeout(Duration::from_secs(3), bus::network_metered()).await.ok().flatten().and_then(metered_from)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

// ----- the drive ------------------------------------------------------------

/// The helper that lets a program show up as a drive. rclone needs it.
pub fn fuse_helper() -> Option<PathBuf> {
    which("fusermount3").or_else(|| which("fusermount"))
}

pub const FUSE_MISSING: &str = "The drive needs FUSE 3, and SyncHopper couldn't install it on this computer. Install the fuse3 package, then turn the drive on again.";

/// The command that installs FUSE 3 with this system's own installer.
pub fn fuse_install_command(has: &dyn Fn(&str) -> bool) -> Option<Vec<&'static str>> {
    if has("apt-get") {
        Some(vec!["apt-get", "install", "-y", "fuse3"])
    } else if has("dnf") {
        Some(vec!["dnf", "install", "-y", "fuse3"])
    } else if has("zypper") {
        Some(vec!["zypper", "--non-interactive", "install", "fuse3"])
    } else if has("pacman") {
        Some(vec!["pacman", "-S", "--noconfirm", "fuse3"])
    } else {
        None
    }
}

/// Installs FUSE 3. Linux asks for the person's password.
pub async fn install_fuse() -> Result<(), String> {
    if !enabled() {
        return Err(FUSE_MISSING.into());
    }
    let (Some(pkexec), Some(command)) = (which("pkexec"), fuse_install_command(&|name| which(name).is_some())) else {
        return Err(FUSE_MISSING.into());
    };
    let mut cmd = tokio::process::Command::new(pkexec);
    plain_env_tokio(&mut cmd);
    cmd.args(&command).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let status = tokio::time::timeout(Duration::from_secs(600), cmd.status()).await;
    match status {
        Ok(Ok(s)) if s.success() && fuse_helper().is_some() => Ok(()),
        _ => Err(FUSE_MISSING.into()),
    }
}

/// A name that is safe as one folder name.
pub fn folder_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c == '/' || c == '\0' || c.is_control() { '-' } else { c }).collect();
    let clean = clean.trim().trim_matches('.').trim().to_string();
    if clean.is_empty() {
        "Drive".into()
    } else {
        clean
    }
}

/// Where an account's drive shows up: ~/SyncHopper Drives/<account>.
pub fn drive_folder(dirs: &Dirs, account: &str) -> PathBuf {
    dirs.home.join("SyncHopper Drives").join(folder_name(account))
}

/// Makes the drive's folder, and marks the folder all drives are in so backup
/// programs that honour the marker do not download a whole cloud account.
pub fn prepare_drive_folder(dirs: &Dirs, account: &str) -> Result<PathBuf, String> {
    let folder = drive_folder(dirs, account);
    std::fs::create_dir_all(&folder).map_err(|e| format!("Could not create {}: {e}", folder.display()))?;
    let tag = dirs.home.join("SyncHopper Drives").join("CACHEDIR.TAG");
    if !tag.exists() {
        let _ = std::fs::write(&tag, "Signature: 8a477f597d28d172789f06886806bc55\n# SyncHopper's drives show cloud accounts here. Backup programs can skip this folder.\n");
    }
    Ok(folder)
}

/// Reads one field of /proc/self/mountinfo, where a space is written \040.
fn unescape_mount(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() && bytes[i + 1..i + 4].iter().all(|b| (b'0'..=b'7').contains(b)) {
            let n = (bytes[i + 1] - b'0') as u32 * 64 + (bytes[i + 2] - b'0') as u32 * 8 + (bytes[i + 3] - b'0') as u32;
            out.push(n as u8);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Whether something is mounted at `path`, going by the text of
/// /proc/self/mountinfo.
pub fn mounted_in(mountinfo: &str, path: &Path) -> bool {
    let want = path.to_string_lossy();
    let want = want.trim_end_matches('/');
    mountinfo.lines().filter_map(|line| line.split(' ').nth(4)).any(|field| unescape_mount(field).trim_end_matches('/') == want)
}

pub fn mounted(path: &Path) -> bool {
    std::fs::read_to_string("/proc/self/mountinfo").map(|text| mounted_in(&text, path)).unwrap_or(false)
}

/// Lets go of whatever is mounted at `path`, including a drive whose program
/// has gone and left the folder unusable.
pub async fn unmount(path: &Path) -> bool {
    if !mounted(path) {
        return true;
    }
    let Some(helper) = fuse_helper() else { return false };
    let mut cmd = tokio::process::Command::new(helper);
    plain_env_tokio(&mut cmd);
    cmd.arg("-u").arg("-z").arg(path).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let _ = tokio::time::timeout(Duration::from_secs(15), cmd.status()).await;
    !mounted(path)
}

// ----- the file manager's sidebar -----------------------------------------

/// A folder path as the address file managers write it.
pub fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => out.push(*b as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// SyncHopper's own note of the bookmarks it added, one per line:
/// slot, address, label. It only ever removes what is noted here.
fn bookmark_notes(dirs: &Dirs) -> Vec<(usize, String, String)> {
    std::fs::read_to_string(dirs.own().join("bookmarks"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some((parts.next()?.parse().ok()?, parts.next()?.to_string(), parts.next()?.to_string()))
        })
        .collect()
}

fn save_bookmark_notes(dirs: &Dirs, notes: &[(usize, String, String)]) -> Result<(), String> {
    let text: String = notes.iter().map(|(slot, uri, label)| format!("{slot}\t{uri}\t{label}\n")).collect();
    write_file(&dirs.own().join("bookmarks"), &text, false)
}

/// Adds, renames or removes an account's bookmark in the file managers'
/// sidebars. `target` None removes it. A bookmark the person made themselves
/// for the same folder is left alone.
pub fn set_bookmark(dirs: &Dirs, slot: usize, name: &str, target: Option<&Path>) -> Result<(), String> {
    let mut notes = bookmark_notes(dirs);
    let old = notes.iter().position(|n| n.0 == slot).map(|i| notes.remove(i));
    let new = target.map(|t| (file_uri(t), name.replace(['\n', '\t'], " ")));
    if old.as_ref().map(|o| (o.1.clone(), o.2.clone())) == new {
        if let Some(o) = old {
            notes.push(o);
        }
        // Still make sure it is there: the person may have removed it.
        if let Some((uri, label)) = &new {
            gtk_bookmark(dirs, None, Some((uri, label)))?;
            kde_bookmark(dirs, slot, Some((uri, label)))?;
        }
        return save_bookmark_notes(dirs, &notes);
    }
    gtk_bookmark(dirs, old.as_ref().map(|o| (o.1.as_str(), o.2.as_str())), new.as_ref().map(|(u, l)| (u.as_str(), l.as_str())))?;
    kde_bookmark(dirs, slot, new.as_ref().map(|(u, l)| (u.as_str(), l.as_str())))?;
    if let Some((uri, label)) = new {
        notes.push((slot, uri, label));
    }
    save_bookmark_notes(dirs, &notes)
}

/// The bookmarks file GNOME Files, Nemo, Caja and Thunar share.
fn gtk_bookmark(dirs: &Dirs, old: Option<(&str, &str)>, new: Option<(&str, &str)>) -> Result<(), String> {
    let path = dirs.config.join("gtk-3.0").join("bookmarks");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let uri_of = |line: &str| line.split(' ').next().unwrap_or("").to_string();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if let Some((uri, label)) = old {
        lines.retain(|line| line != &format!("{uri} {label}"));
    }
    if let Some((uri, label)) = new {
        if !lines.iter().any(|line| uri_of(line) == uri) {
            lines.push(format!("{uri} {label}"));
        }
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    if out == text || (out.is_empty() && !path.exists()) {
        return Ok(());
    }
    write_file(&path, &out, false)
}

/// KDE's list of places, used by Dolphin. Only touched where it exists.
fn kde_bookmark(dirs: &Dirs, slot: usize, new: Option<(&str, &str)>) -> Result<(), String> {
    let path = dirs.data.join("user-places.xbel");
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(()) };
    let marker = format!("<ID>synchopper-{slot}</ID>");
    // Already there and right: leave the file, and its order, alone.
    if let (Some((uri, label)), Some(at)) = (new, text.find(&marker)) {
        if let Some(start) = text[..at].rfind("<bookmark ") {
            let entry = &text[start..at];
            if entry.contains(&format!("href=\"{}\"", xml_escape(uri))) && entry.contains(&format!("<title>{}</title>", xml_escape(label))) {
                return Ok(());
            }
        }
    }
    let mut out = text.clone();
    while let Some(at) = out.find(&marker) {
        let (Some(start), Some(end)) = (out[..at].rfind("<bookmark "), out[at..].find("</bookmark>")) else { break };
        let mut end = at + end + "</bookmark>".len();
        if out[end..].starts_with('\n') {
            end += 1;
        }
        let start = out[..start].rfind('\n').map(|i| i + 1).filter(|i| out[*i..start].trim().is_empty()).unwrap_or(start);
        out.replace_range(start..end, "");
    }
    if let Some((uri, label)) = new {
        let Some(close) = out.rfind("</xbel>") else { return Ok(()) };
        let entry = format!(
            " <bookmark href=\"{}\">\n  <title>{}</title>\n  <info>\n   <metadata owner=\"http://freedesktop.org\">\n    <bookmark:icon name=\"folder-cloud\"/>\n   </metadata>\n   <metadata owner=\"http://www.kde.org\">\n    {marker}\n   </metadata>\n  </info>\n </bookmark>\n",
            xml_escape(uri),
            xml_escape(label)
        );
        out.insert_str(close, &entry);
    }
    if out == text {
        return Ok(());
    }
    write_file(&path, &out, false)
}

pub fn remove_all_bookmarks(dirs: &Dirs) -> Result<(), String> {
    for (slot, _, _) in bookmark_notes(dirs) {
        set_bookmark(dirs, slot, "", None)?;
    }
    Ok(())
}

// ----- right-click entries -------------------------------------------------

/// The file managers SyncHopper can add right-click entries to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileManager {
    /// GNOME Files
    Nautilus,
    Nemo,
    Caja,
    Thunar,
    Dolphin,
}

pub const FILE_MANAGERS: [(FileManager, &str); 5] =
    [(FileManager::Nautilus, "nautilus"), (FileManager::Nemo, "nemo"), (FileManager::Caja, "caja"), (FileManager::Thunar, "thunar"), (FileManager::Dolphin, "dolphin")];

pub fn installed_file_managers() -> Vec<FileManager> {
    FILE_MANAGERS.iter().filter(|(_, program)| which(program).is_some()).map(|(fm, _)| *fm).collect()
}

/// What the entries are called. None leaves that entry out.
#[derive(Clone, Debug, Default)]
pub struct MenuEntries {
    pub send: Option<String>,
    pub add_folder: Option<String>,
}

const OURS: &str = "# Added by SyncHopper. It takes this out again when its right-click setting is turned off.";

fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn send_script(exe: &Path) -> String {
    // The app takes one --upload for each file.
    format!(
        "#!/bin/sh\n{OURS}\nn=$#\ni=0\nwhile [ \"$i\" -lt \"$n\" ]; do\n  f=$1\n  shift\n  set -- \"$@\" --upload \"$f\"\n  i=$((i + 1))\ndone\nexec {} \"$@\"\n",
        sh_quote(&exe.to_string_lossy())
    )
}

fn folder_script(exe: &Path) -> String {
    format!("#!/bin/sh\n{OURS}\n[ -n \"$1\" ] || exit 0\nexec {} --add-folder \"$1\"\n", sh_quote(&exe.to_string_lossy()))
}

/// Deletes the files in `dir` that SyncHopper put there.
fn remove_ours(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let ours = path.is_file() && std::fs::read_to_string(&path).map(|text| text.contains(OURS)).unwrap_or(false);
        if ours {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn desktop_quote(path: &Path) -> String {
    format!("\"{}\"", path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`"))
}

/// Puts the right-click entries in place for the given file managers, or
/// takes them out everywhere when both entries are None.
pub fn set_menus(dirs: &Dirs, exe: &Path, entries: &MenuEntries, managers: &[FileManager]) -> Result<(), String> {
    let own = dirs.own();
    let send_helper = own.join("send");
    let folder_helper = own.join("sync-folder");
    let nautilus = dirs.data.join("nautilus").join("scripts");
    let caja = dirs.config.join("caja").join("scripts");
    let nemo = dirs.data.join("nemo").join("actions");
    let dolphin = dirs.data.join("kio").join("servicemenus");
    let thunar = dirs.config.join("Thunar").join("uca.xml");

    // Start clean, so entries under an old name never stay behind.
    remove_ours(&nautilus);
    remove_ours(&caja);
    remove_ours(&nemo);
    remove_ours(&dolphin);
    let mut thunar_text = std::fs::read_to_string(&thunar).ok();
    if let Some(text) = thunar_text.as_mut() {
        while let Some(at) = text.find("<unique-id>synchopper-") {
            let (Some(start), Some(end)) = (text[..at].rfind("<action>"), text[at..].find("</action>")) else { break };
            let mut end = at + end + "</action>".len();
            if text[end..].starts_with('\n') {
                end += 1;
            }
            text.replace_range(start..end, "");
        }
    }

    let wanted = entries.send.is_some() || entries.add_folder.is_some();
    if !wanted {
        let _ = std::fs::remove_file(&send_helper);
        let _ = std::fs::remove_file(&folder_helper);
    } else {
        write_file(&send_helper, &send_script(exe), true)?;
        write_file(&folder_helper, &folder_script(exe), true)?;
    }

    let mut thunar_actions = String::new();
    for (label, helper, id, folders_only) in [(entries.send.as_ref(), &send_helper, "send", false), (entries.add_folder.as_ref(), &folder_helper, "sync", true)] {
        let Some(label) = label else { continue };
        // Shown as it is in the Scripts menu, so only a slash has to go.
        let file_name = label.replace('/', "-");
        for fm in managers {
            match fm {
                FileManager::Nautilus => write_file(&nautilus.join(&file_name), &if folders_only { folder_script(exe) } else { send_script(exe) }, true)?,
                FileManager::Caja => write_file(&caja.join(&file_name), &if folders_only { folder_script(exe) } else { send_script(exe) }, true)?,
                FileManager::Nemo => write_file(
                    &nemo.join(format!("synchopper-{id}.nemo_action")),
                    &format!(
                        "{OURS}\n[Nemo Action]\nName={label}\nComment=SyncHopper\nExec={} %F\nIcon-Name=synchopper\nSelection={}\nExtensions={};\nQuote=double\n",
                        helper.to_string_lossy(),
                        if folders_only { "s" } else { "notnone" },
                        if folders_only { "dir" } else { "any" }
                    ),
                    false,
                )?,
                FileManager::Dolphin => write_file(
                    &dolphin.join(format!("synchopper-{id}.desktop")),
                    &format!(
                        "{OURS}\n[Desktop Entry]\nType=Service\nMimeType={}\nActions={id}\nX-KDE-Priority=TopLevel\n\n[Desktop Action {id}]\nName={label}\nIcon=synchopper\nExec={} {}\n",
                        if folders_only { "inode/directory;" } else { "all/all;" },
                        desktop_quote(helper),
                        if folders_only { "%f" } else { "%F" }
                    ),
                    true,
                )?,
                FileManager::Thunar => thunar_actions.push_str(&format!(
                    "<action>\n\t<icon>synchopper</icon>\n\t<name>{}</name>\n\t<unique-id>synchopper-{id}</unique-id>\n\t<command>{} {}</command>\n\t<description>SyncHopper</description>\n\t<patterns>*</patterns>\n\t<directories/>{}\n</action>\n",
                    xml_escape(label),
                    xml_escape(&sh_quote(&helper.to_string_lossy())),
                    if folders_only { "%f" } else { "%F" },
                    if folders_only { "" } else { "\n\t<audio-files/>\n\t<image-files/>\n\t<other-files/>\n\t<text-files/>\n\t<video-files/>" }
                )),
            }
        }
    }

    // Thunar keeps every custom action in one file, so SyncHopper's are added
    // to whatever is already there.
    if !thunar_actions.is_empty() {
        let mut text = thunar_text.clone().unwrap_or_else(|| "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<actions>\n</actions>\n".to_string());
        if let Some(close) = text.rfind("</actions>") {
            text.insert_str(close, &thunar_actions);
            write_file(&thunar, &text, false)?;
        }
    } else if let Some(text) = thunar_text {
        if std::fs::read_to_string(&thunar).ok().as_deref() != Some(text.as_str()) {
            write_file(&thunar, &text, false)?;
        }
    }
    Ok(())
}

// ----- the app launcher, for an AppImage ------------------------------------

const ICON_128: &[u8] = include_bytes!("../icons/128x128.png");
const ICON_256: &[u8] = include_bytes!("../icons/128x128@2x.png");

fn launcher_file(dirs: &Dirs) -> PathBuf {
    dirs.data.join("applications").join("synchopper-appimage.desktop")
}

/// An AppImage is a single file with no installer, so nothing puts SyncHopper
/// in the apps menu. This does, and keeps the entry pointing at the file if
/// it is moved.
pub fn register_launcher(dirs: &Dirs, appimage: &Path) -> Result<(), String> {
    for (size, bytes) in [("128x128", ICON_128), ("256x256", ICON_256)] {
        let icon = dirs.data.join("icons").join("hicolor").join(size).join("apps").join("synchopper.png");
        if std::fs::read(&icon).ok().as_deref() != Some(bytes) {
            if let Some(parent) = icon.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::write(&icon, bytes).map_err(|e| format!("{}: {e}", icon.display()))?;
        }
    }
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=SyncHopper\nComment=Two-way sync for cloud storage\nExec={}\nIcon=synchopper\nTerminal=false\nCategories=Utility;\nStartupWMClass=synchopper\n",
        desktop_quote(appimage)
    );
    write_file(&launcher_file(dirs), &text, false)
}

pub fn remove_launcher(dirs: &Dirs) {
    let _ = std::fs::remove_file(launcher_file(dirs));
    for size in ["128x128", "256x256"] {
        let _ = std::fs::remove_file(dirs.data.join("icons").join("hicolor").join(size).join("apps").join("synchopper.png"));
    }
}

/// Takes out everything SyncHopper added to this desktop: the launcher, the
/// bookmarks and the right-click entries. The start at sign-in entry is the
/// caller's to remove. Synced folders and files are not touched.
pub fn remove_everything(dirs: &Dirs, exe: &Path) -> Result<(), String> {
    remove_all_bookmarks(dirs)?;
    set_menus(dirs, exe, &MenuEntries::default(), &[])?;
    if matches!(install_kind(), Install::AppImage(_)) {
        remove_launcher(dirs);
    }
    let _ = std::fs::remove_dir_all(dirs.own());
    Ok(())
}

// ----- the key the saved sign-ins are locked with ----------------------------

const WRAPPED: &[u8] = b"SHKR1";

fn keyring_secret() -> Option<&'static [u8; 32]> {
    static SECRET: OnceLock<Option<[u8; 32]>> = OnceLock::new();
    SECRET
        .get_or_init(|| {
            if !enabled() {
                return None;
            }
            #[cfg(target_os = "linux")]
            {
                bus::keyring_secret()
            }
            #[cfg(not(target_os = "linux"))]
            {
                None
            }
        })
        .as_ref()
}

/// Whether this desktop has a keyring SyncHopper can keep a key in.
pub fn keyring_ready() -> bool {
    keyring_secret().is_some()
}

pub fn wrap_with(secret: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    use crypto_secretbox::aead::{Aead, KeyInit};
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut nonce).ok()?;
    let sealed = crypto_secretbox::XSalsa20Poly1305::new(secret.into()).encrypt(&nonce.into(), data).ok()?;
    Some([WRAPPED, &nonce[..], &sealed[..]].concat())
}

/// None when the data was locked with a key this desktop does not have.
pub fn unwrap_with(secret: Option<&[u8; 32]>, data: &[u8]) -> Option<Vec<u8>> {
    use crypto_secretbox::aead::{Aead, KeyInit};
    let Some(rest) = data.strip_prefix(WRAPPED) else { return Some(data.to_vec()) };
    if rest.len() < 24 {
        return None;
    }
    let nonce: [u8; 24] = rest[..24].try_into().ok()?;
    crypto_secretbox::XSalsa20Poly1305::new(secret?.into()).decrypt(&nonce.into(), &rest[24..]).ok()
}

/// Locks `data` with a key kept in the desktop's keyring. With no keyring it
/// is handed back as it is.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    match keyring_secret() {
        Some(secret) => wrap_with(secret, data),
        None => Some(data.to_vec()),
    }
}

pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    unwrap_with(keyring_secret(), data)
}

// ----- the graphics workaround ------------------------------------------------

/// With NVIDIA's own driver the window can come up blank. This is the
/// workaround the WebKit project gives for it. It has to be set before the
/// window is made, and never overrides a choice the person made themselves.
pub fn graphics_workaround_needed(nvidia_driver_loaded: bool, already_set: bool) -> bool {
    nvidia_driver_loaded && !already_set
}

// ----- talking to the desktop over D-Bus --------------------------------------

#[cfg(target_os = "linux")]
mod bus {
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    pub async fn has_owner(name: &str) -> Option<bool> {
        let conn = zbus::Connection::session().await.ok()?;
        let proxy = zbus::fdo::DBusProxy::new(&conn).await.ok()?;
        proxy.name_has_owner(name.try_into().ok()?).await.ok()
    }

    pub async fn network_metered() -> Option<u32> {
        let conn = zbus::Connection::system().await.ok()?;
        let proxy = zbus::Proxy::new(&conn, "org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager", "org.freedesktop.NetworkManager").await.ok()?;
        proxy.get_property::<u32>("Metered").await.ok()
    }

    type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

    /// The key SyncHopper keeps in the keyring, made the first time. None
    /// when there is no keyring, or it is locked and would have to ask.
    pub fn keyring_secret() -> Option<[u8; 32]> {
        use zbus::blocking::{Connection, Proxy};
        const SERVICE: &str = "org.freedesktop.secrets";
        let conn = Connection::session().ok()?;
        let service = Proxy::new(&conn, SERVICE, "/org/freedesktop/secrets", "org.freedesktop.Secret.Service").ok()?;
        let (_, session): (OwnedValue, OwnedObjectPath) = service.call("OpenSession", &("plain", Value::from(""))).ok()?;
        let attributes: HashMap<&str, &str> = HashMap::from([("application", "synchopper"), ("purpose", "sign-in key")]);
        let (unlocked, _locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = service.call("SearchItems", &(attributes.clone(),)).ok()?;
        if let Some(item) = unlocked.first() {
            let found: HashMap<OwnedObjectPath, Secret> = service.call("GetSecrets", &(vec![item.clone()], &session)).ok()?;
            let secret = found.into_values().next()?;
            return secret.2.try_into().ok();
        }
        if !_locked.is_empty() {
            // The key is there but the keyring is locked. Unlocking it would
            // put up a password window, so SyncHopper goes without.
            return None;
        }
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).ok()?;
        let collection = Proxy::new(&conn, SERVICE, "/org/freedesktop/secrets/aliases/default", "org.freedesktop.Secret.Collection").ok()?;
        let mut properties: HashMap<&str, Value> = HashMap::new();
        properties.insert("org.freedesktop.Secret.Item.Label", Value::from("SyncHopper sign-in key"));
        properties.insert("org.freedesktop.Secret.Item.Attributes", Value::from(attributes));
        let secret: (&OwnedObjectPath, Vec<u8>, Vec<u8>, &str) = (&session, Vec::new(), key.to_vec(), "application/octet-stream");
        let (item, prompt): (OwnedObjectPath, OwnedObjectPath) = collection.call("CreateItem", &(properties, secret, true)).ok()?;
        // A prompt means the keyring is locked and wants a password first.
        (prompt.as_str() == "/" && item.as_str() != "/").then_some(key)
    }
}

// These tests are about Linux paths and files, so they run where paths work
// that way: on Linux and on a Mac, not on Windows.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn dirs(root: &Path) -> Dirs {
        Dirs { home: root.join("home"), config: root.join("home/.config"), data: root.join("home/.local/share") }
    }

    #[test]
    fn what_an_appimage_adds_is_taken_back_out_for_other_programs() {
        let m = "/tmp/.mount_SyncHoAbCdEf";
        let v = |pairs: &[(&str, &str)]| -> Vec<(String, String)> { pairs.iter().map(|(k, v)| (k.to_string(), v.replace("{m}", m))).collect() };
        let changes = outside_changes(
            &v(&[
                ("HOME", "/home/pat"),
                ("LANG", "en_US.UTF-8"),
                ("PATH", "{m}/usr/bin/:{m}/usr/sbin/:{m}/bin/:/usr/local/bin:/usr/bin:/bin"),
                ("LD_LIBRARY_PATH", "{m}/usr/lib/:{m}/usr/lib/x86_64-linux-gnu/:{m}/lib/:"),
                ("XDG_DATA_DIRS", "{m}/usr/share/:{m}/usr/share:/usr/share:/usr/local/share:/usr/share:/var/lib/flatpak/exports/share"),
                ("GSETTINGS_SCHEMA_DIR", "{m}/usr/share/glib-2.0/schemas/:{m}//usr/share/glib-2.0/schemas"),
                ("GIO_MODULE_DIR", "{m}//usr/lib/gio/modules"),
                ("GTK_PATH", "{m}//usr/lib/gtk-3.0"),
                ("GDK_PIXBUF_MODULE_FILE", "{m}//usr/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache"),
                ("PYTHONHOME", "{m}/usr/"),
                ("PYTHONPATH", "{m}/usr/share/pyshared/:"),
                ("GTK_THEME", "Adwaita:light"),
                ("APPDIR", "{m}"),
                ("APPIMAGE", "/home/pat/Apps/SyncHopper.AppImage"),
                ("ARGV0", "./SyncHopper.AppImage"),
                ("OWD", "/home/pat"),
                // Only looks alike: another folder whose name starts the same way.
                ("OTHER", "/tmp/.mount_SyncHoAbCdEfgh/usr/lib"),
            ]),
            m,
        );
        let get = |name: &str| changes.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
        // What was there before the AppImage added to it is what is left.
        assert_eq!(get("PATH"), Some(Some("/usr/local/bin:/usr/bin:/bin".to_string())));
        assert_eq!(get("XDG_DATA_DIRS"), Some(Some("/usr/share:/usr/local/share:/usr/share:/var/lib/flatpak/exports/share".to_string())));
        // What the AppImage made from nothing goes away altogether.
        for gone in ["LD_LIBRARY_PATH", "GSETTINGS_SCHEMA_DIR", "GIO_MODULE_DIR", "GTK_PATH", "GDK_PIXBUF_MODULE_FILE", "PYTHONHOME", "PYTHONPATH", "GTK_THEME", "APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
            assert_eq!(get(gone), Some(None), "{gone}");
        }
        // Everything else is left exactly as it is.
        for kept in ["HOME", "LANG", "OTHER"] {
            assert_eq!(get(kept), None, "{kept}");
        }
        assert!(changes.iter().all(|(_, v)| v.as_deref().is_none_or(|v| !v.contains(m))));

        // With no list of data folders before, none is left behind: the usual ones apply again.
        let alone = outside_changes(&v(&[("XDG_DATA_DIRS", "{m}/usr/share/:{m}/usr/share:/usr/share:")]), m);
        assert_eq!(alone, vec![("XDG_DATA_DIRS".to_string(), None)]);
        // Nothing is touched without a real folder to go by.
        assert!(outside_changes(&v(&[("PATH", "/usr/bin"), ("APPDIR", "")]), "").is_empty());
        assert!(outside_changes(&v(&[("PATH", "/usr/bin")]), "/").is_empty());
        // And in tests, where the desktop is never touched, commands are left alone.
        let mut cmd = std::process::Command::new("true");
        plain_env(&mut cmd);
        assert_eq!(cmd.get_envs().count(), 0);
        assert!(!open_outside("https://example.com"));
    }

    #[test]
    fn nothing_touches_the_desktop_in_tests() {
        assert!(!enabled());
        assert_eq!(on_battery(), None);
        assert!(!keyring_ready());
        // With no keyring, data is kept as it is and reads back the same.
        assert_eq!(protect(b"abc").as_deref(), Some(&b"abc"[..]));
        assert_eq!(unprotect(b"abc").as_deref(), Some(&b"abc"[..]));
    }

    #[test]
    fn the_folders_come_from_the_usual_places() {
        let env = |name: &str| match name {
            "HOME" => Some("/home/robert".to_string()),
            _ => None,
        };
        let d = Dirs::from_env(&env).unwrap();
        assert_eq!((d.config, d.data), (PathBuf::from("/home/robert/.config"), PathBuf::from("/home/robert/.local/share")));
        let env = |name: &str| match name {
            "HOME" => Some("/home/robert".to_string()),
            "XDG_CONFIG_HOME" => Some("/cfg".to_string()),
            "XDG_DATA_HOME" => Some("relative".to_string()),
            _ => None,
        };
        let d = Dirs::from_env(&env).unwrap();
        assert_eq!((d.config, d.data), (PathBuf::from("/cfg"), PathBuf::from("/home/robert/.local/share")));
        assert!(Dirs::from_env(&|_| None).is_none());
    }

    #[test]
    fn how_it_was_installed() {
        assert_eq!(install_kind_from(Some("/home/r/Apps/SyncHopper.AppImage".into()), Some("/tmp/.mount_x/usr/bin/synchopper".into())), Install::AppImage("/home/r/Apps/SyncHopper.AppImage".into()));
        assert_eq!(install_kind_from(None, Some("/usr/bin/synchopper".into())), Install::Package);
        assert_eq!(install_kind_from(None, Some("/home/r/build/synchopper".into())), Install::Other);
    }

    #[test]
    fn battery_is_read_from_the_power_supplies() {
        let dir = tempfile::tempdir().unwrap();
        let supply = |name: &str, files: &[(&str, &str)]| {
            let d = dir.path().join(name);
            std::fs::create_dir_all(&d).unwrap();
            for (file, text) in files {
                std::fs::write(d.join(file), format!("{text}\n")).unwrap();
            }
        };
        // A desktop: mains only.
        supply("AC", &[("type", "Mains"), ("online", "1")]);
        assert_eq!(on_battery_in(dir.path()), Some(false));
        // A laptop, plugged in.
        supply("BAT0", &[("type", "Battery"), ("status", "Charging")]);
        assert_eq!(on_battery_in(dir.path()), Some(false));
        // A wireless mouse running down does not count.
        supply("hidpp_battery_0", &[("type", "Battery"), ("scope", "Device"), ("status", "Discharging")]);
        assert_eq!(on_battery_in(dir.path()), Some(false));
        // Unplugged.
        supply("BAT0", &[("type", "Battery"), ("status", "Discharging")]);
        assert_eq!(on_battery_in(dir.path()), Some(true));
        assert_eq!(on_battery_in(&dir.path().join("missing")), None);
    }

    #[test]
    fn metered_follows_networkmanagers_numbers() {
        assert_eq!([0, 1, 2, 3, 4, 9].map(metered_from), [None, Some(true), Some(false), Some(true), Some(false), None]);
    }

    #[test]
    fn fuse_is_installed_with_the_systems_own_installer() {
        assert_eq!(fuse_install_command(&|n| n == "apt-get").unwrap()[0], "apt-get");
        assert_eq!(fuse_install_command(&|n| n == "dnf" || n == "pacman").unwrap()[0], "dnf");
        assert_eq!(fuse_install_command(&|n| n == "pacman").unwrap(), ["pacman", "-S", "--noconfirm", "fuse3"]);
        assert!(fuse_install_command(&|_| false).is_none());
    }

    #[test]
    fn drive_folders_and_mounts() {
        let root = tempfile::tempdir().unwrap();
        let d = dirs(root.path());
        assert_eq!(drive_folder(&d, "Koofr"), root.path().join("home/SyncHopper Drives/Koofr"));
        assert_eq!(folder_name("Work / Koofr"), "Work - Koofr");
        assert_eq!(folder_name(" .. "), "Drive");
        let made = prepare_drive_folder(&d, "pCloud (work)").unwrap();
        assert!(made.is_dir() && root.path().join("home/SyncHopper Drives/CACHEDIR.TAG").is_file());

        let info = "36 35 0:31 / /home/robert/SyncHopper\\040Drives/Koofr rw,nosuid shared:1 - fuse.rclone koofr: rw,user_id=1000\n25 1 8:1 / / rw - ext4 /dev/sda1 rw\n";
        assert!(mounted_in(info, Path::new("/home/robert/SyncHopper Drives/Koofr")));
        assert!(mounted_in(info, Path::new("/home/robert/SyncHopper Drives/Koofr/")));
        assert!(!mounted_in(info, Path::new("/home/robert/SyncHopper Drives")));
        assert!(!mounted_in(info, Path::new("/home/robert/SyncHopper Drives/Koofr 2")));
    }

    #[test]
    fn bookmarks_are_added_renamed_and_removed_without_touching_the_persons_own() {
        let root = tempfile::tempdir().unwrap();
        let d = dirs(root.path());
        let file = d.config.join("gtk-3.0/bookmarks");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "file:///home/robert/Documents\nfile:///home/robert/My%20Stuff Stuff\n").unwrap();
        std::fs::create_dir_all(&d.data).unwrap();
        std::fs::write(d.data.join("user-places.xbel"), "<?xml version=\"1.0\"?>\n<xbel>\n <bookmark href=\"file:///home/robert\">\n  <title>Home</title>\n </bookmark>\n</xbel>\n").unwrap();

        set_bookmark(&d, 0, "Koofr", Some(Path::new("/home/robert/Koofr sync"))).unwrap();
        set_bookmark(&d, 1, "pCloud", Some(Path::new("/home/robert/pCloud"))).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, "file:///home/robert/Documents\nfile:///home/robert/My%20Stuff Stuff\nfile:///home/robert/Koofr%20sync Koofr\nfile:///home/robert/pCloud pCloud\n");
        let places = std::fs::read_to_string(d.data.join("user-places.xbel")).unwrap();
        assert!(places.contains("href=\"file:///home/robert/Koofr%20sync\"") && places.contains("<ID>synchopper-0</ID>") && places.contains("<ID>synchopper-1</ID>") && places.ends_with("</xbel>\n"));

        // Applying the same thing again changes nothing.
        set_bookmark(&d, 0, "Koofr", Some(Path::new("/home/robert/Koofr sync"))).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert_eq!(std::fs::read_to_string(d.data.join("user-places.xbel")).unwrap(), places);

        // Renamed and moved.
        set_bookmark(&d, 0, "Work", Some(Path::new("/home/robert/Work"))).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("file:///home/robert/Work Work\n") && !text.contains("Koofr"));
        assert_eq!(std::fs::read_to_string(d.data.join("user-places.xbel")).unwrap().matches("<ID>synchopper-0</ID>").count(), 1);

        // A folder the person already bookmarked is not bookmarked twice, and theirs stays when ours goes.
        set_bookmark(&d, 2, "Docs", Some(Path::new("/home/robert/Documents"))).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap().matches("file:///home/robert/Documents").count(), 1);

        remove_all_bookmarks(&d).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "file:///home/robert/Documents\nfile:///home/robert/My%20Stuff Stuff\n");
        let places = std::fs::read_to_string(d.data.join("user-places.xbel")).unwrap();
        assert_eq!(places, "<?xml version=\"1.0\"?>\n<xbel>\n <bookmark href=\"file:///home/robert\">\n  <title>Home</title>\n </bookmark>\n</xbel>\n");
    }

    #[test]
    fn a_desktop_without_kde_gets_no_places_file() {
        let root = tempfile::tempdir().unwrap();
        let d = dirs(root.path());
        set_bookmark(&d, 0, "Koofr", Some(Path::new("/home/robert/Koofr"))).unwrap();
        assert!(!d.data.join("user-places.xbel").exists());
        assert_eq!(std::fs::read_to_string(d.config.join("gtk-3.0/bookmarks")).unwrap(), "file:///home/robert/Koofr Koofr\n");
    }

    #[test]
    fn right_click_entries_go_in_and_come_out_cleanly() {
        let root = tempfile::tempdir().unwrap();
        let d = dirs(root.path());
        let exe = Path::new("/home/robert/My Apps/SyncHopper.AppImage");
        let uca = d.config.join("Thunar/uca.xml");
        std::fs::create_dir_all(uca.parent().unwrap()).unwrap();
        let theirs = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<actions>\n<action>\n\t<name>Open Terminal Here</name>\n\t<unique-id>1700000000000000-1</unique-id>\n\t<command>exo-open --working-directory %f --launch TerminalEmulator</command>\n</action>\n</actions>\n";
        std::fs::write(&uca, theirs).unwrap();
        let nautilus = d.data.join("nautilus/scripts");
        std::fs::create_dir_all(&nautilus).unwrap();
        std::fs::write(nautilus.join("My own script"), "#!/bin/sh\necho mine\n").unwrap();

        let all: Vec<FileManager> = FILE_MANAGERS.iter().map(|(fm, _)| *fm).collect();
        let entries = MenuEntries { send: Some("Send to Koofr".into()), add_folder: Some("Sync folder to Koofr".into()) };
        set_menus(&d, exe, &entries, &all).unwrap();

        let send = std::fs::read_to_string(nautilus.join("Send to Koofr")).unwrap();
        assert!(send.starts_with("#!/bin/sh\n") && send.contains("--upload \"$f\"") && send.contains("exec '/home/robert/My Apps/SyncHopper.AppImage' \"$@\""));
        assert!(std::fs::read_to_string(nautilus.join("Sync folder to Koofr")).unwrap().contains("--add-folder \"$1\""));
        assert!(d.config.join("caja/scripts/Send to Koofr").is_file());
        let nemo = std::fs::read_to_string(d.data.join("nemo/actions/synchopper-sync.nemo_action")).unwrap();
        assert!(nemo.contains("[Nemo Action]\nName=Sync folder to Koofr\n") && nemo.contains("Extensions=dir;") && nemo.contains("/synchopper/sync-folder %F"));
        let dolphin = std::fs::read_to_string(d.data.join("kio/servicemenus/synchopper-send.desktop")).unwrap();
        assert!(dolphin.contains("MimeType=all/all;") && dolphin.contains("Name=Send to Koofr") && dolphin.contains("X-KDE-Priority=TopLevel"));
        let thunar = std::fs::read_to_string(&uca).unwrap();
        assert!(thunar.contains("Open Terminal Here") && thunar.contains("<unique-id>synchopper-send</unique-id>") && thunar.contains("<unique-id>synchopper-sync</unique-id>") && thunar.trim_end().ends_with("</actions>"));
        assert!(d.data.join("synchopper/send").is_file() && d.data.join("synchopper/sync-folder").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for file in [nautilus.join("Send to Koofr"), d.data.join("synchopper/send"), d.data.join("kio/servicemenus/synchopper-send.desktop")] {
                assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o111, 0o111, "{}", file.display());
            }
        }

        // A new name replaces the old entries; it does not add to them.
        let renamed = MenuEntries { send: Some("Send to...".into()), add_folder: None };
        set_menus(&d, exe, &renamed, &all).unwrap();
        assert!(nautilus.join("Send to...").is_file() && !nautilus.join("Send to Koofr").exists() && !nautilus.join("Sync folder to Koofr").exists());
        assert!(!d.data.join("nemo/actions/synchopper-sync.nemo_action").exists());
        assert_eq!(std::fs::read_to_string(&uca).unwrap().matches("<unique-id>synchopper-").count(), 1);

        // Turned off: everything of ours is gone and everything of theirs is as it was.
        set_menus(&d, exe, &MenuEntries::default(), &[]).unwrap();
        assert_eq!(std::fs::read_to_string(&uca).unwrap(), theirs);
        assert_eq!(std::fs::read_dir(&nautilus).unwrap().count(), 1);
        assert!(nautilus.join("My own script").is_file());
        assert_eq!(std::fs::read_dir(d.data.join("nemo/actions")).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(d.data.join("kio/servicemenus")).unwrap().count(), 0);
        assert!(!d.data.join("synchopper/send").exists());
    }

    #[test]
    fn the_appimage_gets_a_launcher_that_follows_the_file() {
        let root = tempfile::tempdir().unwrap();
        let d = dirs(root.path());
        register_launcher(&d, Path::new("/home/robert/Downloads/SyncHopper.AppImage")).unwrap();
        let file = d.data.join("applications/synchopper-appimage.desktop");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("Name=SyncHopper\n") && text.contains("Exec=\"/home/robert/Downloads/SyncHopper.AppImage\"\n") && text.contains("Icon=synchopper\n"));
        assert!(d.data.join("icons/hicolor/128x128/apps/synchopper.png").is_file());
        register_launcher(&d, Path::new("/home/robert/Apps/SyncHopper.AppImage")).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("Exec=\"/home/robert/Apps/SyncHopper.AppImage\"\n"));
        remove_launcher(&d);
        assert!(!file.exists() && !d.data.join("icons/hicolor/128x128/apps/synchopper.png").exists());
    }

    #[test]
    fn the_sign_in_key_is_locked_with_the_keyrings_key() {
        let secret = [7u8; 32];
        let locked = wrap_with(&secret, b"0123456789abcdef0123456789abcdef").unwrap();
        assert!(locked.starts_with(WRAPPED) && !locked.windows(8).any(|w| w == b"01234567"));
        assert_eq!(unwrap_with(Some(&secret), &locked).as_deref(), Some(&b"0123456789abcdef0123456789abcdef"[..]));
        // Another desktop's key, or no keyring at all, cannot read it.
        assert_eq!(unwrap_with(Some(&[8u8; 32]), &locked), None);
        assert_eq!(unwrap_with(None, &locked), None);
        // What was saved before there was a keyring still reads.
        assert_eq!(unwrap_with(Some(&secret), b"plain").as_deref(), Some(&b"plain"[..]));
        assert_eq!(unwrap_with(None, b"plain").as_deref(), Some(&b"plain"[..]));
    }

    #[test]
    fn the_graphics_workaround_is_only_for_nvidias_driver() {
        assert!(graphics_workaround_needed(true, false));
        assert!(!graphics_workaround_needed(true, true));
        assert!(!graphics_workaround_needed(false, false));
    }
}

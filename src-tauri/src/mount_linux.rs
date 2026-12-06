//! The drive on Linux: the account shows up as a folder in the person's home
//! folder, under "SyncHopper Drives", through FUSE. The Windows drive, with
//! its drive letters and its driver, is in mount.rs and is not touched here.

use super::Drive;
use crate::core::Notice;
use crate::linux;
use crate::rclone::{friendly_error, is_blocked_message};
use crate::util::Cancel;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

impl Drive {
    /// Where this account's drive is, or would be. Empty off Linux.
    pub(super) fn linux_path(&self) -> String {
        if !cfg!(target_os = "linux") {
            return String::new();
        }
        linux::Dirs::real().map(|dirs| linux::drive_folder(&dirs, &self.core.label()).to_string_lossy().to_string()).unwrap_or_default()
    }

    /// Lets go of the folder the drive was on. A drive whose program was
    /// stopped leaves its folder unusable until this is done.
    pub(super) fn release_linux(folder: &str) {
        if folder.is_empty() || !linux::enabled() {
            return;
        }
        let path = PathBuf::from(folder);
        if !linux::mounted(&path) {
            return;
        }
        if let Some(helper) = linux::fuse_helper() {
            let mut cmd = std::process::Command::new(helper);
            linux::plain_env(&mut cmd);
            let _ = cmd
                .arg("-u")
                .arg("-z")
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }

    pub(super) async fn apply_linux(self: &Arc<Self>) {
        if !linux::enabled() {
            return self.set("error", "The network drive is only available on Windows.");
        }
        let s = self.core.settings();
        let Some(dirs) = linux::Dirs::real() else {
            return self.set("error", "SyncHopper could not find your home folder, so it has nowhere to put the drive.");
        };
        let folder = linux::drive_folder(&dirs, &self.core.label());
        let place = folder.to_string_lossy().to_string();
        {
            let inner = self.inner.lock().unwrap();
            if inner.cancel.is_some() && inner.letter == place {
                return;
            }
            if inner.state == "installing" {
                return;
            }
        }
        self.stop();
        let rc = match self.core.rclone() {
            Ok(rc) => rc,
            Err(e) => return self.set("error", &e),
        };
        if linux::fuse_helper().is_none() {
            return self.set("needs_driver", "");
        }
        // A drive left behind by a copy of SyncHopper that ended badly.
        if linux::mounted(&folder) && !linux::unmount(&folder).await {
            return self.set("error", &format!("{} is in use by something else. Close whatever is using it, then turn the drive on again.", folder.display()));
        }
        if let Err(e) = linux::prepare_drive_folder(&dirs, &self.core.label()) {
            return self.set("error", &e);
        }
        let cancel = Cancel::default();
        let generation = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation += 1;
            inner.cancel = Some(cancel.clone());
            inner.letter = place.clone();
            inner.state = "starting".into();
            inner.message.clear();
            inner.generation
        };
        self.core.host.state_changed();

        let mut args: Vec<String> = vec![
            "mount".into(),
            self.core.remote(""),
            place.clone(),
            "--vfs-cache-mode".into(),
            "full".into(),
            "--vfs-cache-max-size".into(),
            "10G".into(),
            "--vfs-cache-max-age".into(),
            "24h".into(),
            "--dir-cache-time".into(),
            "1m".into(),
            "--use-json-log".into(),
            "--log-level".into(),
            "NOTICE".into(),
            "--color".into(),
            "NEVER".into(),
        ];
        if !s.use_http2 {
            args.push("--disable-http2".into());
        }
        self.core.log(&format!("[drive] Connecting {place}"));

        let me = self.clone();
        let watch = folder.clone();
        self.core.spawn(async move {
            for _ in 0..120 {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let current = {
                    let inner = me.inner.lock().unwrap();
                    inner.generation == generation && inner.state == "starting"
                };
                if !current {
                    return;
                }
                if linux::mounted(&watch) {
                    me.set("connected", "");
                    return;
                }
            }
        });

        let me = self.clone();
        self.core.spawn(async move {
            let core = me.core.clone();
            let res = rc
                .run_logged(&args, &cancel, |line| {
                    if line.is_error() {
                        core.log(&format!("[drive] {} {}", line.level, line.msg));
                    }
                })
                .await;
            // However it ended, the folder must not be left unusable.
            linux::unmount(&folder).await;
            let mut ejected = false;
            {
                let mut inner = me.inner.lock().unwrap();
                if inner.generation != generation {
                    return;
                }
                inner.cancel = None;
                if res.cancelled {
                    inner.state = "off".into();
                } else if res.exit == 0 && res.spawn_error.is_none() && res.errors.is_empty() {
                    // The engine stopped cleanly by itself: the person
                    // ejected the drive from their file manager.
                    inner.state = "off".into();
                    inner.letter.clear();
                    ejected = true;
                } else {
                    let raw = res
                        .spawn_error
                        .clone()
                        .or_else(|| res.errors.last().map(|l| l.msg.clone()))
                        .unwrap_or_else(|| format!("The drive stopped (code {}).", res.exit));
                    inner.state = "error".into();
                    inner.message = friendly_error(me.core.provider, &raw);
                    me.core.log(&format!("[drive] Stopped: {raw}"));
                }
            }
            if ejected {
                me.core.log("[drive] Ejected from the file manager, so the drive is turned off");
                me.core.update(|s| s.feature_drive = false);
                me.core.notify(
                    Notice::Info,
                    &format!("{} drive turned off", me.core.label()),
                    &format!("The {} drive was ejected, so SyncHopper turned it off. Turn it back on in this account's settings.", me.core.label()),
                );
            }
            if res.spawn_error.as_deref().is_some_and(is_blocked_message) {
                me.core.engine_blocked(res.spawn_error.as_deref().unwrap_or_default());
            }
            me.core.host.state_changed();
        });
    }

    /// Installs FUSE with the system's own installer, which asks for the
    /// person's password, then starts the drive.
    pub(super) async fn install_fuse_linux(self: &Arc<Self>) {
        {
            let inner = self.inner.lock().unwrap();
            if inner.state == "installing" {
                return;
            }
        }
        self.set("installing", "");
        self.core.log("[drive] Installing FUSE 3 with the system's installer");
        match linux::install_fuse().await {
            Ok(()) => {
                self.set("off", "");
                self.apply().await;
            }
            Err(e) => {
                self.core.log("[drive] FUSE 3 could not be installed");
                self.set("error", &e);
            }
        }
    }
}

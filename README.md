# SyncHopper

SyncHopper is a Windows app for your cloud storage accounts. It keeps the folders you choose in step between your PC and the cloud, with one app for all of your accounts.

Under the hood it is a front end for [rclone](https://rclone.org), the open-source sync engine that works with dozens of storage providers. SyncHopper gives it a setup you can click through, a window that shows what is happening, and safety checks around deletes.

## Works with

Koofr, pCloud, Filen, kDrive, Drime, Dropbox and Nextcloud (your own server or a hosted one). You can connect more than one account, including several from the same provider.

SyncHopper passes on deletions as well as changes. It is a sync tool, not a backup, so keep a backup of anything important.

## What it does

- **Synced folders.** Add, change or delete a file on your PC or in the cloud and the other side follows.
- **Cloud drive.** A whole account as a drive letter, without keeping the files on your PC. This one is optional.
- **Upload without syncing.** Send big files and folders straight to an account.
- **Right-click in File Explorer** to send something to an account or start syncing a folder.
- **Careful with deletes.** It asks before passing on a large delete and never empties a whole folder by itself.
- **Updates itself.**

## Install

1. Download [SyncHopper-setup.exe](https://github.com/covertwogames/SyncHopper/releases/latest/download/SyncHopper-setup.exe).
2. Run it. Because the app is new, Windows may say "Windows protected your PC". Click **More info**, check that the publisher is Cover Two Strategies LLC, then click **Run anyway**.
3. Agree to the terms, pick your provider and sign in. Some providers sign you in on their own page in your browser. Others use an app password or access token that you create on their site, and setup links to the right page.

SyncHopper needs Windows 10 or 11, 64-bit. Most of our testing has been on Windows 11.

## Good to know

- Your files and your sign-ins stay on your PC. SyncHopper connects to your storage providers, and to GitHub to check for updates. Nothing is sent to us.
- **Dropbox:** Paper documents are not synced. If the Dropbox app is installed, SyncHopper will not sync folders inside the Dropbox app's own folder.
- **Drime:** a file changed in both places before it could sync is always kept twice.
- **Nextcloud:** some hosted providers block certain files, such as programs, with their own firewall. SyncHopper leaves those out and tells you.
- Turning on a cloud drive downloads a small free driver called WinFsp.
- To remove one account, open its settings and choose **Remove account**. To remove SyncHopper, uninstall it from Windows Settings, Apps. Either way your files stay where they are, on your PC and in the cloud.

## Report a problem

Please [open an issue](https://github.com/covertwogames/SyncHopper/issues) here, not with the rclone project. It helps a lot if you include:

- what you were doing and what you expected to happen
- what SyncHopper showed instead (a screenshot is fine)
- the text from **General settings**, **Copy diagnostic info**

The diagnostic text has no passwords in it and your email address is partly hidden. It does list the folders you sync and the names of any files that failed, and issues are public, so take out anything you would rather not post.

## rclone

rclone is free, open-source software by Nick Craig-Wood and the rclone contributors. SyncHopper downloads it for you and keeps it up to date. If SyncHopper is useful to you, please [support rclone](https://rclone.org/sponsor/).

## Terms and source

Using SyncHopper means agreeing to its [Terms of Use](TERMS.txt). The source is published here so that anyone can see what SyncHopper does. It is not open source: see [LICENSE](LICENSE).

SyncHopper is made by Cover Two Games. It is not made by or affiliated with rclone or any storage provider.

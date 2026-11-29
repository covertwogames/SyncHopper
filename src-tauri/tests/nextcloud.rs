//! Nextcloud: finding the server from a pasted address, signing in on the
//! server's own page, and cleaning up after. The server is a stand-in that
//! answers the way a real Nextcloud 35 does.

mod common;

use common::nextcloud_server::{FakeNextcloud, Options};
use common::*;
use std::sync::Arc;
use std::time::Duration;
use synchopper_lib::app::{Hub, SignIn};
use synchopper_lib::nextcloud::{self, Error};
use synchopper_lib::rclone;

const NOT_FOUND: &str = "SyncHopper could not find a Nextcloud at that address. Open your Nextcloud in your browser, copy the address from the address bar, and paste it here.";

fn address(a: &str) -> SignIn {
    SignIn { drive: a.into(), ..Default::default() }
}

/// The app as it really runs (not in test mode), with the real sync engine.
fn real_hub() -> (tempfile::TempDir, Arc<Hub>, Arc<TestHost>) {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(TestHost::default());
    let hub = Hub::new(dir.path().join("data"), None, host.clone());
    hub.shared.set_engine(|e| {
        e.state = "ready".into();
        e.exe = Some("rclone".into());
    });
    (dir, hub, host)
}

/// Starts a sign-in and waits until the app has opened the server's page.
async fn begin(hub: &Arc<Hub>, host: &Arc<TestHost>, typed: &str) -> tokio::task::JoinHandle<Result<(String, rclone::About), String>> {
    let before = host.opened.lock().unwrap().len();
    let (h, f) = (hub.clone(), address(typed));
    let task = tokio::spawn(async move { h.add_account("nextcloud", f).await });
    let host = host.clone();
    wait_for("the sign-in page to open", 30, move || host.opened.lock().unwrap().len() > before).await;
    task
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_is_found_from_a_page_of_it() {
    let http = nextcloud::client().unwrap();
    let nc = FakeNextcloud::start().await;
    for page in ["/apps/files/files", "/index.php/apps/dashboard/", "/settings/user/security", "", "/", "/apps/files/files/12?dir=/Photos"] {
        assert_eq!(nextcloud::find(&http, &format!("{}{page}", nc.url)).await, Ok(nc.url.clone()), "{page}");
    }
    // In a folder of a website, found from a page or from the folder.
    let sub = FakeNextcloud::start_with(Options { folder: "/cloud/nc".into(), ..Default::default() }).await;
    assert_eq!(nextcloud::find(&http, &format!("{}/index.php/apps/files/", sub.url)).await, Ok(sub.url.clone()));
    assert_eq!(nextcloud::find(&http, &format!("{}/", sub.url)).await, Ok(sub.url.clone()));
    // The website it is on is not a Nextcloud itself.
    assert_eq!(nextcloud::find(&http, &format!("{}/shop/cart", sub.site)).await, Err(Error::NotFound));
    assert_eq!(nextcloud::find(&http, &sub.site).await, Err(Error::NotFound));
    // Nothing listening.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    assert!(matches!(nextcloud::find(&http, &format!("http://{closed}/apps/files")).await, Err(Error::Unreachable(_))));
    assert_eq!(nextcloud::find(&http, "not an address").await, Err(Error::NotFound));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sign_in_is_started_waited_on_and_handed_over_once() {
    let http = nextcloud::client().unwrap();
    let nc = FakeNextcloud::start().await;
    let started = nextcloud::start(&http, &nc.url).await.unwrap();
    assert!(started.login.starts_with(&format!("{}/index.php/login/v2/flow/page1", nc.url)), "{}", started.login);
    assert!(matches!(nextcloud::poll(&http, &nc.url, &started.token).await, Ok(None)));
    let password = nc.grant("pat@example.com", "pat");
    let granted = nextcloud::poll(&http, &nc.url, &started.token).await.unwrap().expect("handed over");
    assert_eq!((granted.login_name.as_str(), granted.app_password.as_str()), ("pat@example.com", password.as_str()));
    assert!(matches!(nextcloud::poll(&http, &nc.url, &started.token).await, Ok(None)), "only once");
    // The account's own name on the server is asked for, with the sign-in.
    assert_eq!(nextcloud::user_id(&http, &nc.url, &granted).await, Ok("pat".to_string()));
    let wrong = nextcloud::Granted { login_name: "pat@example.com".into(), app_password: "nope".into() };
    assert!(matches!(nextcloud::user_id(&http, &nc.url, &wrong).await, Err(Error::Unexpected(_))));
    // Thrown away, it stops working.
    assert_eq!(nextcloud::forget(&http, &nc.url, &granted.login_name, &granted.app_password).await, Ok(()));
    assert!(nc.passwords().is_empty());
    assert!(nextcloud::user_id(&http, &nc.url, &granted).await.is_err());
    assert!(nextcloud::forget(&http, &nc.url, &granted.login_name, &granted.app_password).await.is_err());

    // A server that names itself wrongly (a proxy set up badly) still gets
    // its page opened where the server was found.
    let lost = FakeNextcloud::start_with(Options { calls_itself: Some("http://localhost".into()), ..Default::default() }).await;
    let started = nextcloud::start(&http, &lost.url).await.unwrap();
    assert!(started.login.starts_with(&format!("{}/index.php/login/v2/flow/page1", lost.url)), "{}", started.login);
    // A version from before this sign-in existed.
    let old = FakeNextcloud::start_with(Options { old: true, ..Default::default() }).await;
    assert_eq!(nextcloud::start(&http, &old.url).await, Err(Error::NotFound));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_engines_way_of_storing_a_password_can_be_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let rc = rclone::Rclone { exe: "rclone".into(), config: dir.path().join("none.conf"), cache: dir.path().join("cache"), extra: Vec::new(), pass: None };
    for password in ["a", "app-password-1", "exactly-16-bytes", "seventeen-bytes!!", "Tk9-xWz2p-Qr7Lm-Yb4Hn-Vc6Df-Zs8Jg-Ea3Ku-Pw5Ti-Mx1Ro-Gq0Bl-Nh9Cv-Fd2Sy-Uj7Xe", "pass word with spaces and ünïcödé ✓"] {
        let stored = rc.obscure(password).await.unwrap();
        assert_ne!(stored, password);
        assert_eq!(rclone::reveal(&stored).as_deref(), Some(password), "{password}");
    }
    for not_one in ["", "short", "not base64 at all!", "AAAA"] {
        assert_eq!(rclone::reveal(not_one), None, "{not_one:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nextcloud_account_signs_in_on_its_servers_own_page() {
    let (_dir, hub, host) = real_hub();
    let nc = FakeNextcloud::start_with(Options { folder: "/nextcloud".into(), ..Default::default() }).await;

    // Nothing typed, or something that is not a web address: said before
    // anything is sent anywhere.
    assert_eq!(hub.add_account("nextcloud", SignIn::default()).await.unwrap_err(), "Paste the address of your Nextcloud from your browser.");
    assert_eq!(hub.add_account("nextcloud", address("my cloud")).await.unwrap_err(), NOT_FOUND);
    assert!(nc.requests().is_empty());
    // A website with no Nextcloud, and an address nothing answers at.
    assert_eq!(hub.add_account("nextcloud", address(&format!("{}/shop", nc.site))).await.unwrap_err(), NOT_FOUND);
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let err = hub.add_account("nextcloud", address(&format!("http://{closed}/apps/files"))).await.unwrap_err();
    assert!(err.starts_with("Could not reach Nextcloud. Details: "), "{err}");
    assert!(hub.shared.accounts().is_empty() && host.opened.lock().unwrap().is_empty());

    // The address from the browser's address bar, on some page of it.
    let task = begin(&hub, &host, &format!("{}/index.php/apps/files/files/7?dir=/", nc.url)).await;
    let page = host.opened.lock().unwrap()[0].clone();
    assert!(page.starts_with(&format!("{}/index.php/login/v2/flow/page1", nc.url)), "{page}");
    // While it waits the window can show the same page again, and a
    // second sign-in for the account is turned away.
    let waiting = hub.apps()[0].clone();
    assert_eq!(waiting.pending_link().as_deref(), Some(page.as_str()));
    assert_eq!(waiting.snapshot()["signing_in"]["link"], page.as_str());
    assert_eq!(waiting.sign_in(&address(&nc.url)).await.unwrap_err(), "A Nextcloud sign-in is already waiting in your browser.");
    // The person logs in with an email; the server's name for them differs.
    let password = nc.grant("pat@example.com", "pat");
    let (id, about) = task.await.unwrap().unwrap();
    assert_eq!((about.used, about.free), (Some(24), Some(1000)));
    assert!(hub.app(&id).unwrap().pending_link().is_none());

    let account = hub.shared.account(&id).unwrap();
    assert_eq!((account.provider.as_str(), account.name.as_str(), account.server.as_str(), account.account_email.as_str(), account.drive_letter.as_str()), ("nextcloud", "Nextcloud", nc.url.as_str(), "pat@example.com", "N"));
    let app = hub.app(&id).unwrap();
    assert_eq!(app.snapshot()["server"], nc.url.as_str());
    assert_eq!(app.snapshot()["account"]["email"], "pat@example.com");
    // What is saved: the files' address with the account's own name, the
    // login name, and the app password stored the engine's way. Locked.
    let rc = hub.shared.rclone(Vec::new()).unwrap();
    assert!(rc.pass.is_some() && rclone::config_locked(&rc.config));
    let lines = rclone::section(&rc.signins().await.unwrap(), &account.remote).unwrap();
    let saved = nextcloud::saved(&lines).unwrap();
    assert!(lines.starts_with(&format!("type = webdav\nurl = {}/remote.php/dav/files/pat/\nvendor = nextcloud\nuser = pat@example.com\npass = ", nc.url)), "{lines}");
    assert_eq!(rclone::reveal(&saved.obscured).as_deref(), Some(password.as_str()));
    let on_disk = std::fs::read_to_string(&rc.config).unwrap() + &std::fs::read_to_string(hub.shared.data.join("settings.json")).unwrap() + &std::fs::read_to_string(hub.shared.log_path()).unwrap_or_default();
    assert!(!on_disk.contains(&password) && !on_disk.contains(&saved.obscured), "the app password is nowhere in the open");
    // The engine itself signs in with it.
    assert!(nc.requests().iter().any(|r| r.method == "PROPFIND" && r.path.starts_with("/nextcloud/remote.php/dav/files/pat")));
    assert!(std::fs::read_dir(&hub.shared.data).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("signin-")), "the trial file is gone");

    // Reconnecting: the address is remembered, a new app password comes,
    // and the server is told to throw the old one away.
    let (h, i) = (hub.clone(), id.clone());
    let again = tokio::spawn(async move { h.reconnect(&i, SignIn::default()).await });
    let host2 = host.clone();
    wait_for("the second sign-in page", 30, move || host2.opened.lock().unwrap().len() == 2).await;
    let second = nc.grant("pat@example.com", "pat");
    again.await.unwrap().unwrap();
    assert_eq!(nc.passwords(), vec![second.clone()], "only the new app password is left on the server");
    let lines = rclone::section(&rc.signins().await.unwrap(), &account.remote).unwrap();
    assert_eq!(rclone::reveal(&nextcloud::saved(&lines).unwrap().obscured).as_deref(), Some(second.as_str()));

    // Disconnecting takes the sign-in off this PC and off the server.
    hub.remove_account(&id).await.unwrap();
    assert!(nc.passwords().is_empty(), "the server was told to throw the app password away");
    assert!(nc.requests().iter().any(|r| r.method == "DELETE" && r.path == "/nextcloud/ocs/v2.php/core/apppassword"));
    assert!(rclone::section(&rc.signins().await.unwrap_or_default(), &account.remote).is_none());
    assert!(hub.shared.accounts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nextcloud_sign_in_that_is_not_finished_leaves_nothing_behind() {
    let (_dir, hub, host) = real_hub();
    let nc = FakeNextcloud::start().await;

    // Cancelled while the browser is open.
    let task = begin(&hub, &host, &nc.url).await;
    hub.apps()[0].cancel_sign_in();
    assert_eq!(task.await.unwrap().unwrap_err(), "The sign-in was cancelled.");
    assert!(hub.shared.accounts().is_empty() && hub.apps().is_empty());

    // Approved, but the files can't be reached: nothing is saved, and the
    // app password the server made is thrown away again.
    let broken = FakeNextcloud::start_with(Options { files_broken: true, ..Default::default() }).await;
    let task = begin(&hub, &host, &broken.url).await;
    broken.grant("pat", "pat");
    let err = tokio::time::timeout(Duration::from_secs(120), task).await.expect("the sign-in ended").unwrap().unwrap_err();
    assert!(err.starts_with("The connection test failed.") || err.starts_with("Could not reach Nextcloud"), "{err}");
    assert!(broken.passwords().is_empty(), "the unused app password was thrown away");
    assert!(hub.shared.accounts().is_empty());
    let rc = hub.shared.rclone(Vec::new()).unwrap();
    assert!(rclone::section_names(&rc.signins().await.unwrap_or_default()).is_empty());
    assert!(std::fs::read_dir(&hub.shared.data).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("signin-")));

    // A server too old for this sign-in is said not to be found there.
    let old = FakeNextcloud::start_with(Options { old: true, ..Default::default() }).await;
    assert_eq!(hub.add_account("nextcloud", address(&old.url)).await.unwrap_err(), NOT_FOUND);
    assert!(hub.shared.accounts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn in_test_mode_a_nextcloud_account_still_needs_an_address() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("koofr")).unwrap();
    let host = Arc::new(TestHost::default());
    let hub = Hub::new(dir.path().join("data"), Some(dir.path().join("koofr").to_string_lossy().to_string()), host.clone());
    hub.shared.set_engine(|e| {
        e.state = "ready".into();
        e.exe = Some("rclone".into());
    });
    assert_eq!(hub.add_account("nextcloud", SignIn::default()).await.unwrap_err(), "Paste the address of your Nextcloud from your browser.");
    assert_eq!(hub.add_account("nextcloud", address("ftp://cloud.example.com")).await.unwrap_err(), NOT_FOUND);
    let (id, _) = hub.add_account("nextcloud", address("https://cloud.example.com/apps/files/files")).await.unwrap();
    let account = hub.shared.account(&id).unwrap();
    assert_eq!((account.provider.as_str(), account.name.as_str(), account.server.as_str()), ("nextcloud", "Nextcloud", "https://cloud.example.com"));
    assert!(host.opened.lock().unwrap().is_empty(), "no browser in test mode");
    // Reconnecting with the box left as it is keeps the address.
    hub.reconnect(&id, SignIn::default()).await.unwrap();
    assert_eq!(hub.shared.account(&id).unwrap().server, "https://cloud.example.com");
    let listed: Vec<String> = hub.snapshot()["providers"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(listed.last().map(String::as_str), Some("nextcloud"));
}

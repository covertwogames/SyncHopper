//! Signing in to a Nextcloud server.
//!
//! A Nextcloud is not one service at one address: everyone's is on a server
//! of their own, or on one a provider runs for them. So the person pastes
//! the address their Nextcloud has in their browser, and SyncHopper works
//! out from it where the server is.
//!
//! The sign-in itself is Nextcloud's own for desktop apps ("Login flow v2"):
//! SyncHopper asks the server to start one, opens the page the server names
//! in the browser, and asks the server every couple of seconds whether the
//! person has approved it there. The server then hands over a login name and
//! an app password it made for SyncHopper. The account's real password is
//! only ever typed into Nextcloud's own page.
//!
//! The sync engine reaches the files through the server's WebDAV address,
//! which has the account's name on the server in it. That name is not
//! always what the person logs in with (an email address, say), so the
//! server is asked for it.

use serde_json::Value;
use std::time::Duration;

/// What the server shows the person as the name of the app asking.
pub const AGENT: &str = "SyncHopper";

/// Parts of a Nextcloud page's address that come after the server's own
/// address. `https://cloud.example.com/nextcloud/apps/files/files/12` is a
/// page of the Nextcloud at `https://cloud.example.com/nextcloud`.
const PAGE_PARTS: &[&str] = &["index.php", "remote.php", "status.php", "ocs", "apps", "login", "logout", "settings", "s", "f", "u", "call", "csrftoken"];

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// What was typed is not a web address, or no Nextcloud answers there.
    NotFound,
    /// The server could not be reached at all.
    Unreachable(String),
    /// A secure connection could not be made (its certificate is not
    /// trusted, for one).
    Insecure(String),
    /// The server answered, but not the way a Nextcloud does.
    Unexpected(String),
}

/// A sign-in the server has started and is waiting on.
#[derive(Debug, Clone, PartialEq)]
pub struct Started {
    /// The page to open in the person's browser.
    pub login: String,
    /// What to ask the server with whether it is done.
    pub token: String,
}

/// What the server hands over once the person has approved the sign-in.
#[derive(Clone, PartialEq)]
pub struct Granted {
    pub login_name: String,
    pub app_password: String,
}

/// A saved Nextcloud sign-in, read back from the sync engine's own lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    /// The server's address, without a slash at the end.
    pub server: String,
    pub login_name: String,
    /// The app password the way the sync engine stores it.
    pub obscured: String,
}

pub fn client() -> Result<reqwest::Client, Error> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .user_agent(AGENT)
        .build()
        .map_err(|e| Error::Unexpected(e.to_string()))
}

/// True when what was typed is a plain `http://` address, which sends the
/// sign-in over the network unencrypted.
pub fn is_plain_http(typed: &str) -> bool {
    typed.trim().to_ascii_lowercase().starts_with("http://")
}

/// The addresses a Nextcloud could be at, given the address of one of its
/// pages, most likely first. Nothing is asked of any server here.
///
/// The page's own parts are cut off (`/apps/files/...`, `/index.php/...`),
/// and since a Nextcloud can live in a folder of a website, each folder on
/// the way up is a candidate too.
pub fn candidates(typed: &str) -> Result<Vec<String>, Error> {
    let typed = typed.trim();
    if typed.is_empty() || typed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::NotFound);
    }
    let with_scheme = if typed.contains("://") { typed.to_string() } else { format!("https://{typed}") };
    let url = reqwest::Url::parse(&with_scheme).map_err(|_| Error::NotFound)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(|h| h.is_empty()) || !url.username().is_empty() || url.password().is_some() {
        return Err(Error::NotFound);
    }
    let origin = url.origin().ascii_serialization();
    let mut folders: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    if let Some(at) = folders.iter().position(|s| PAGE_PARTS.contains(&s.to_ascii_lowercase().as_str())) {
        folders.truncate(at);
    }
    // A Nextcloud is rarely more than a folder or two down.
    folders.truncate(4);
    let mut out = Vec::new();
    loop {
        out.push(if folders.is_empty() { origin.clone() } else { format!("{origin}/{}", folders.join("/")) });
        if folders.pop().is_none() {
            break;
        }
    }
    Ok(out)
}

fn failure(e: reqwest::Error) -> Error {
    // The reason is in the chain of causes, not in the first line.
    let mut text = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(s) = source {
        text.push_str(": ");
        text.push_str(&s.to_string());
        source = s.source();
    }
    let l = text.to_lowercase();
    if l.contains("certificate") || l.contains("ssl") || l.contains("tls") || l.contains("secure channel") {
        Error::Insecure(text)
    } else if e.is_connect() || e.is_timeout() || e.is_request() {
        Error::Unreachable(text)
    } else {
        Error::Unexpected(text)
    }
}

/// Finds the Nextcloud that the pasted address belongs to and returns the
/// server's address, without a slash at the end. Every Nextcloud says what
/// it is at `status.php`.
pub async fn find(http: &reqwest::Client, typed: &str) -> Result<String, Error> {
    for base in candidates(typed)? {
        let res = http.get(format!("{base}/status.php")).send().await.map_err(failure)?;
        // Where the server really is, if it sent the request on (from
        // http to https, or to another name).
        let landed = res.url().to_string();
        let Ok(text) = res.text().await else { continue };
        let Ok(status) = serde_json::from_str::<Value>(&text) else { continue };
        if status.get("installed").and_then(Value::as_bool) == Some(true) && status.get("versionstring").is_some() {
            return Ok(landed.strip_suffix("/status.php").map(str::to_string).unwrap_or(base));
        }
    }
    Err(Error::NotFound)
}

/// Asks the server to start a sign-in.
pub async fn start(http: &reqwest::Client, server: &str) -> Result<Started, Error> {
    let res = http.post(format!("{server}/index.php/login/v2")).body("").send().await.map_err(failure)?;
    let code = res.status();
    let text = res.text().await.map_err(failure)?;
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        // An older server, or something that is not a Nextcloud after all.
        return Err(if code.as_u16() == 404 || code.as_u16() == 405 { Error::NotFound } else { Error::Unexpected(format!("the server answered {code}")) });
    };
    let token = v["poll"]["token"].as_str().unwrap_or_default();
    let login = v["login"].as_str().unwrap_or_default();
    // The page is opened at the address the server was found at. A server
    // behind a badly set up proxy names itself wrongly here, and the page's
    // own id is all that is needed from what it says.
    let id = login.rsplit_once("/login/v2/flow/").map(|(_, id)| id).unwrap_or_default();
    if token.is_empty() || id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Error::Unexpected("the server did not start a sign-in".into()));
    }
    Ok(Started { login: format!("{server}/index.php/login/v2/flow/{id}"), token: token.to_string() })
}

/// Asks the server whether the person has approved the sign-in yet. None
/// while they have not.
pub async fn poll(http: &reqwest::Client, server: &str, token: &str) -> Result<Option<Granted>, Error> {
    let res = http.post(format!("{server}/index.php/login/v2/poll")).form(&[("token", token)]).send().await.map_err(failure)?;
    let code = res.status().as_u16();
    if code == 404 {
        return Ok(None);
    }
    let text = res.text().await.map_err(failure)?;
    let v: Value = serde_json::from_str(&text).map_err(|_| Error::Unexpected(format!("the server answered {code}")))?;
    match (v["loginName"].as_str(), v["appPassword"].as_str()) {
        (Some(login), Some(pass)) if code == 200 && !login.is_empty() && !pass.is_empty() => Ok(Some(Granted { login_name: login.to_string(), app_password: pass.to_string() })),
        _ => Err(Error::Unexpected(format!("the server answered {code}"))),
    }
}

/// The account's own name on the server, which its files' address has in
/// it. It can differ from the name the person logs in with.
pub async fn user_id(http: &reqwest::Client, server: &str, g: &Granted) -> Result<String, Error> {
    let res = http
        .get(format!("{server}/ocs/v2.php/cloud/user?format=json"))
        .header("OCS-APIRequest", "true")
        .basic_auth(&g.login_name, Some(&g.app_password))
        .send()
        .await
        .map_err(failure)?;
    let code = res.status().as_u16();
    let text = res.text().await.map_err(failure)?;
    let v: Value = serde_json::from_str(&text).map_err(|_| Error::Unexpected(format!("the server answered {code}")))?;
    match v["ocs"]["data"]["id"].as_str() {
        Some(id) if code == 200 && !id.is_empty() => Ok(id.to_string()),
        _ => Err(Error::Unexpected(format!("the server answered {code}"))),
    }
}

/// Tells the server to throw away an app password it made for SyncHopper,
/// so a disconnected account leaves nothing behind that could sign in.
pub async fn forget(http: &reqwest::Client, server: &str, login_name: &str, app_password: &str) -> Result<(), Error> {
    let res = http
        .delete(format!("{server}/ocs/v2.php/core/apppassword"))
        .header("OCS-APIRequest", "true")
        .basic_auth(login_name, Some(app_password))
        .send()
        .await
        .map_err(failure)?;
    let code = res.status().as_u16();
    if res.status().is_success() {
        Ok(())
    } else {
        Err(Error::Unexpected(format!("the server answered {code}")))
    }
}

/// One part of a web address's path, with everything that is not plainly
/// safe there written as %XX.
fn path_part(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The address of the account's files, as the sync engine needs it.
pub fn files_url(server: &str, user_id: &str) -> String {
    format!("{}/remote.php/dav/files/{}/", server.trim_end_matches('/'), path_part(user_id))
}

/// True when a value can go on a line of the saved sign-ins as it is.
fn one_line(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_control())
}

/// The account's lines for the sync engine's saved sign-ins. `obscured` is
/// the app password the way the engine stores it.
pub fn config_lines(server: &str, user_id: &str, login_name: &str, obscured: &str) -> Result<String, Error> {
    if !one_line(server) || !one_line(user_id) || !one_line(login_name) || !one_line(obscured) {
        return Err(Error::Unexpected("the server sent a name that can't be saved".into()));
    }
    Ok(format!("type = webdav\nurl = {}\nvendor = nextcloud\nuser = {login_name}\npass = {obscured}\n", files_url(server, user_id)))
}

/// Reads a saved Nextcloud sign-in back from its lines.
pub fn saved(lines: &str) -> Option<Saved> {
    let value = |key: &str| {
        lines.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().to_string())
        })
    };
    let url = value("url")?;
    let (server, _) = url.split_once("/remote.php/dav/files/")?;
    Some(Saved { server: server.to_string(), login_name: value("user")?, obscured: value("pass")? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_is_worked_out_from_any_page_of_it() {
        let c = |typed: &str| candidates(typed).unwrap();
        // What a person has in the address bar.
        assert_eq!(c("https://nc.provider.example/apps/files/files"), vec!["https://nc.provider.example"]);
        assert_eq!(c("https://cloud.example.com/apps/files/files/1234?dir=/Photos&openfile=true"), vec!["https://cloud.example.com"]);
        assert_eq!(c("https://cloud.example.com/index.php/apps/dashboard/#/"), vec!["https://cloud.example.com"]);
        assert_eq!(c("https://cloud.example.com/settings/user/security"), vec!["https://cloud.example.com"]);
        assert_eq!(c("https://cloud.example.com/login?redirect_url=/apps/files"), vec!["https://cloud.example.com"]);
        assert_eq!(c("https://cloud.example.com/remote.php/dav/files/pat/"), vec!["https://cloud.example.com"]);
        assert_eq!(c("  https://cloud.example.com/  "), vec!["https://cloud.example.com"]);
        assert_eq!(c("cloud.example.com"), vec!["https://cloud.example.com"]);
        assert_eq!(c("cloud.example.com/apps/files"), vec!["https://cloud.example.com"]);
        // A Nextcloud in a folder of a website: the folder first, then up.
        assert_eq!(c("https://example.com/nextcloud/index.php/apps/files/"), vec!["https://example.com/nextcloud", "https://example.com"]);
        assert_eq!(c("https://example.com/cloud/nc/apps/files"), vec!["https://example.com/cloud/nc", "https://example.com/cloud", "https://example.com"]);
        // At home: a name or number on the home network, a port, no lock.
        assert_eq!(c("http://192.168.1.50:8080/apps/files/"), vec!["http://192.168.1.50:8080"]);
        assert_eq!(c("http://nas.local/nextcloud"), vec!["http://nas.local/nextcloud", "http://nas.local"]);
        assert_eq!(c("HTTPS://Cloud.Example.com/Apps/Files"), vec!["https://cloud.example.com"]);
        assert!(is_plain_http(" http://nas.local/nextcloud") && is_plain_http("HTTP://x") && !is_plain_http("https://x") && !is_plain_http("nas.local"));
        // Not addresses of a website.
        for typed in ["", "   ", "my cloud", "ftp://cloud.example.com/", "file:///C:/Users", "https://", "https://pat:secret@cloud.example.com/", "https://cloud.example.com/a\nb", "mailto:pat@example.com"] {
            assert_eq!(candidates(typed), Err(Error::NotFound), "{typed:?}");
        }
    }

    #[test]
    fn the_engine_gets_the_files_address_with_the_accounts_own_name() {
        assert_eq!(files_url("https://cloud.example.com", "pat"), "https://cloud.example.com/remote.php/dav/files/pat/");
        assert_eq!(files_url("https://example.com/nextcloud/", "pat"), "https://example.com/nextcloud/remote.php/dav/files/pat/");
        // Names with an @, a space or other letters are written so that
        // they stay one part of the address.
        assert_eq!(files_url("https://c.example", "pat@example.com"), "https://c.example/remote.php/dav/files/pat%40example.com/");
        assert_eq!(files_url("https://c.example", "Pat Example/x"), "https://c.example/remote.php/dav/files/Pat%20Example%2Fx/");
        assert_eq!(files_url("https://c.example", "zoë"), "https://c.example/remote.php/dav/files/zo%C3%AB/");

        let lines = config_lines("https://cloud.example.com", "pat", "pat@example.com", "b2JzY3VyZWQ").unwrap();
        assert_eq!(lines, "type = webdav\nurl = https://cloud.example.com/remote.php/dav/files/pat/\nvendor = nextcloud\nuser = pat@example.com\npass = b2JzY3VyZWQ\n");
        assert_eq!(saved(&lines), Some(Saved { server: "https://cloud.example.com".into(), login_name: "pat@example.com".into(), obscured: "b2JzY3VyZWQ".into() }));
        assert_eq!(saved("type = koofr\nuser = a@b.c\npassword = x"), None);
        // Nothing a server sends can add lines to the saved sign-ins.
        assert!(config_lines("https://c.example", "pat\ntype = local", "pat", "x").is_err());
        assert!(config_lines("https://c.example", "pat", "pat\r\nurl = http://evil.example", "x").is_err());
        assert!(config_lines("https://c.example", "pat", "", "x").is_err());
    }
}

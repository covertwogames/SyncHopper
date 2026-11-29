//! A stand-in for a Nextcloud server, for the sign-in tests. It answers the
//! requests SyncHopper and the sync engine make to sign in, in the form a
//! real Nextcloud 35 answers them (checked against one), and records every
//! request. `grant` plays the person approving the sign-in in a browser.

use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub body: String,
    pub auth: Option<String>,
}

#[derive(Clone, Default)]
pub struct Options {
    /// The folder of the website the Nextcloud is in, such as "/nextcloud".
    pub folder: String,
    /// A version from before this way of signing in existed.
    pub old: bool,
    /// What the server calls itself when it names the sign-in page, for a
    /// server behind a proxy that was set up wrongly.
    pub calls_itself: Option<String>,
    /// Answers the engine's first request with an error, as a server would
    /// whose files can't be reached.
    pub files_broken: bool,
}

/// A sign-in that was started.
struct Flow {
    token: String,
    /// The login name and app password, once granted and until handed over.
    granted: Option<(String, String)>,
}

#[derive(Default)]
struct State {
    flows: Vec<Flow>,
    /// App passwords that work: (login name, the account's own name, password).
    passwords: Vec<(String, String, String)>,
    made: u32,
}

pub struct FakeNextcloud {
    /// The website's address, without the Nextcloud's folder.
    pub site: String,
    /// The Nextcloud's own address.
    pub url: String,
    requests: Arc<Mutex<Vec<Request>>>,
    state: Arc<Mutex<State>>,
}

impl FakeNextcloud {
    pub async fn start() -> FakeNextcloud {
        FakeNextcloud::start_with(Options::default()).await
    }

    pub async fn start_with(opt: Options) -> FakeNextcloud {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(Mutex::new(State::default()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = format!("http://{}", listener.local_addr().unwrap());
        let url = format!("{site}{}", opt.folder);
        let (reqs, st, own) = (requests.clone(), state.clone(), url.clone());
        tokio::spawn(async move {
            while let Ok((mut conn, _)) = listener.accept().await {
                let (reqs, st, opt, own) = (reqs.clone(), st.clone(), opt.clone(), own.clone());
                tokio::spawn(async move {
                    let Some(req) = read_request(&mut conn).await else { return };
                    reqs.lock().unwrap().push(req.clone());
                    let (status, body, kind) = answer(&st, &opt, &own, &req);
                    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = conn.write_all(head.as_bytes()).await;
                    let _ = conn.write_all(body.as_bytes()).await;
                    let _ = conn.shutdown().await;
                });
            }
        });
        FakeNextcloud { site, url, requests, state }
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// How many sign-ins have been started.
    pub fn started(&self) -> usize {
        self.state.lock().unwrap().flows.len()
    }

    /// The person logs in on the newest sign-in page as `login_name`, whose
    /// account the server calls `user`, and grants access. Returns the app
    /// password the server made.
    pub fn grant(&self, login_name: &str, user: &str) -> String {
        let mut s = self.state.lock().unwrap();
        s.made += 1;
        let password = format!("app-password-{}-{}", s.made, "x".repeat(40));
        s.passwords.push((login_name.to_string(), user.to_string(), password.clone()));
        let flow = s.flows.last_mut().expect("a sign-in was started");
        flow.granted = Some((login_name.to_string(), password.clone()));
        password
    }

    /// The app passwords that still work.
    pub fn passwords(&self) -> Vec<String> {
        self.state.lock().unwrap().passwords.iter().map(|p| p.2.clone()).collect()
    }
}

async fn read_request(conn: &mut tokio::net::TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = conn.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let path = first.next()?.to_string();
    let mut len = 0usize;
    let mut auth = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => len = v.trim().parse().unwrap_or(0),
                "authorization" => auth = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }
    while buf.len() < head_end + len {
        let n = conn.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = String::from_utf8_lossy(&buf[head_end..(head_end + len).min(buf.len())]).to_string();
    Some(Request { method, path, body, auth })
}

/// Who a request's "Authorization: Basic" line says it is from.
fn who(auth: &Option<String>) -> Option<(String, String)> {
    use base64::Engine;
    let coded = auth.as_deref()?.strip_prefix("Basic ")?;
    let text = String::from_utf8(base64::engine::general_purpose::STANDARD.decode(coded).ok()?).ok()?;
    let (user, pass) = text.split_once(':')?;
    Some((user.to_string(), pass.to_string()))
}

const NOT_FOUND: &str = "<!DOCTYPE html><html><head><title>Not found</title></head><body>Page not found</body></html>";

fn answer(state: &Mutex<State>, opt: &Options, own: &str, req: &Request) -> (u16, String, &'static str) {
    let html = |code: u16| (code, NOT_FOUND.to_string(), "text/html; charset=utf-8");
    let json_ = |code: u16, v: serde_json::Value| (code, v.to_string(), "application/json; charset=utf-8");
    let path = req.path.split('?').next().unwrap_or("");
    let Some(path) = path.strip_prefix(opt.folder.as_str()).filter(|p| p.is_empty() || p.starts_with('/')) else { return html(404) };
    let mut s = state.lock().unwrap();
    // The account a request signs in as, if its app password is one that
    // still works: (login name, the account's own name).
    let signed_in = who(&req.auth).and_then(|(user, pass)| s.passwords.iter().find(|p| p.0 == user && p.2 == pass).map(|p| (p.0.clone(), p.1.clone())));
    match (req.method.as_str(), path) {
        ("GET", "/status.php") => json_(
            200,
            json!({ "installed": true, "maintenance": false, "needsDbUpgrade": false, "version": "35.0.3.2", "versionstring": "35.0.3", "edition": "", "productname": "Nextcloud", "extendedSupport": false }),
        ),
        ("POST", "/index.php/login/v2") if !opt.old => {
            let n = s.flows.len() + 1;
            let (token, id) = (format!("token{n}{}", "T".repeat(100)), format!("page{n}{}", "P".repeat(100)));
            s.flows.push(Flow { token: token.clone(), granted: None });
            let named = opt.calls_itself.clone().unwrap_or_else(|| own.to_string());
            json_(200, json!({ "poll": { "token": token, "endpoint": format!("{named}/index.php/login/v2/poll") }, "login": format!("{named}/index.php/login/v2/flow/{id}") }))
        }
        ("POST", "/index.php/login/v2/poll") if !opt.old => {
            let token = req.body.strip_prefix("token=").unwrap_or("");
            // Handed over once, as the real server does.
            match s.flows.iter_mut().find(|f| f.token == token).and_then(|f| f.granted.take()) {
                Some((login, password)) => json_(200, json!({ "server": own, "loginName": login, "appPassword": password })),
                None => json_(404, json!([])),
            }
        }
        ("GET", "/ocs/v2.php/cloud/user") => match signed_in {
            Some((_, user)) => json_(200, json!({ "ocs": { "meta": { "status": "ok", "statuscode": 200, "message": "OK" }, "data": { "id": user, "quota": { "free": 1000, "used": 24, "total": 1024 } } } })),
            None => json_(401, json!({ "ocs": { "meta": { "status": "failure", "statuscode": 997, "message": "Current user is not logged in" }, "data": [] } })),
        },
        ("DELETE", "/ocs/v2.php/core/apppassword") => match who(&req.auth) {
            Some((user, pass)) if signed_in.is_some() => {
                s.passwords.retain(|p| !(p.0 == user && p.2 == pass));
                json_(200, json!({ "ocs": { "meta": { "status": "ok", "statuscode": 200, "message": "OK" }, "data": [] } }))
            }
            _ => json_(401, json!({ "ocs": { "meta": { "status": "failure", "statuscode": 997, "message": "Current user is not logged in" }, "data": [] } })),
        },
        ("PROPFIND", p) if p.starts_with("/remote.php/dav/files/") => match signed_in {
            Some((_, user)) if opt.files_broken && p.starts_with(&format!("/remote.php/dav/files/{user}")) => (500, "<?xml version=\"1.0\"?><d:error xmlns:d=\"DAV:\"><s:message xmlns:s=\"http://sabredav.org/ns\">Storage is not available</s:message></d:error>".into(), "application/xml; charset=utf-8"),
            Some((_, user)) if p.trim_end_matches('/') == format!("/remote.php/dav/files/{user}") => (
                207,
                format!(
                    "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{}{}/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:quota-available-bytes>1000</d:quota-available-bytes><d:quota-used-bytes>24</d:quota-used-bytes></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>",
                    opt.folder,
                    p.trim_end_matches('/')
                ),
                "application/xml; charset=utf-8",
            ),
            Some(_) => html(404),
            None => (401, "<?xml version=\"1.0\"?><d:error xmlns:d=\"DAV:\"><s:message xmlns:s=\"http://sabredav.org/ns\">No public access to this resource.</s:message></d:error>".into(), "application/xml; charset=utf-8"),
        },
        _ => html(404),
    }
}

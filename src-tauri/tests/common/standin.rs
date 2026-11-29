//! A stand-in for a service like Drime: it keeps a file's size and the time
//! it was uploaded, and nothing else. Times cannot be set and there are no
//! checksums, which is exactly what the sync engine sees of Drime. It is the
//! engine's own WebDAV server over a folder, reached as a plain WebDAV
//! service, so no account or settings are needed.

use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Standin {
    pub dir: tempfile::TempDir,
    pub port: u16,
    server: Child,
}

impl Standin {
    pub fn start() -> Standin {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("files");
        std::fs::create_dir_all(&files).unwrap();
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let server = Command::new("rclone")
            .args(["serve", "webdav"])
            .arg(&files)
            .args(["--addr", &format!("127.0.0.1:{port}"), "--dir-cache-time", "0s", "--config"])
            .arg(dir.path().join("none.conf"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the engine's WebDAV server should start");
        let deadline = Instant::now() + Duration::from_secs(20);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < deadline, "the stand-in service did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        Standin { dir, port, server }
    }

    /// What to give the app as its test service: the folder `name` there.
    pub fn remote(&self, name: &str) -> String {
        format!(":webdav,url='http://127.0.0.1:{}',vendor=other:{name}", self.port)
    }

    /// Where a file "in the cloud" really is, for an account whose engine
    /// address is `remote_root` (as `Core::remote("")` gives it).
    pub fn cloud(&self, remote_root: &str) -> PathBuf {
        let name = remote_root.rsplit(':').next().unwrap_or("");
        self.dir.path().join("files").join(name)
    }

    /// Stops the service, as when the connection drops.
    pub fn stop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

impl Drop for Standin {
    fn drop(&mut self) {
        self.stop();
    }
}

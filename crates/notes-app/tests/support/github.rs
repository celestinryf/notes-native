use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use notes_core::github::{DryMode, GitHub, GitHubOptions, GitHubSession, Http, HttpRequest, HttpResponse, SignIn, TokenStore};

pub struct KeptHere {
    sign_in: Mutex<Option<SignIn>>,
}

impl KeptHere {
    pub fn new(login: Option<&str>) -> Self {
        Self { sign_in: Mutex::new(login.map(|login| SignIn { token: "token-1".to_owned(), login: login.to_owned() })) }
    }
}

impl TokenStore for KeptHere {
    fn can_keep(&self) -> bool {
        true
    }

    fn read(&self) -> Option<SignIn> {
        self.sign_in.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn write(&self, sign_in: &SignIn) -> Result<(), String> {
        *self.sign_in.lock().unwrap_or_else(PoisonError::into_inner) = Some(sign_in.clone());
        Ok(())
    }

    fn clear(&self) {
        *self.sign_in.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[derive(Default)]
pub struct RefusingApi {
    pub asked: AtomicUsize,
}

impl Http for RefusingApi {
    fn send(&self, _: &HttpRequest) -> Result<HttpResponse, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(HttpResponse { status: 401, text: r#"{"message":"Bad credentials"}"#.to_owned() })
    }
}

pub fn session(login: Option<&str>, api: Arc<RefusingApi>, dry: DryMode) -> Arc<GitHubSession> {
    let github = GitHub::new(GitHubOptions {
        http: api,
        client_id: Some("client".to_owned()),
        web_base: Some("https://github.invalid".to_owned()),
        api_base: Some("https://api.github.invalid".to_owned()),
        ..GitHubOptions::default()
    });
    Arc::new(GitHubSession::new(Box::new(KeptHere::new(login)), github, dry, Box::new(|_| {})))
}

pub fn signed_out() -> Arc<GitHubSession> {
    session(None, Arc::new(RefusingApi::default()), DryMode::Off)
}

pub fn refusing_github() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("the address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut seen = Vec::new();
            let mut buf = [0_u8; 4096];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => seen.extend_from_slice(&buf[..n]),
                }
            }
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"GitHub\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    port
}

pub fn point_github_at(repo: &std::path::Path, port: u16) {
    for (key, value) in [
        (format!("url.http://127.0.0.1:{port}/.insteadOf"), "https://github.com/".to_owned()),
        ("credential.helper".to_owned(), String::new()),
        ("core.askPass".to_owned(), "true".to_owned()),
    ] {
        let out = std::process::Command::new("git").args(["config", &key, &value]).current_dir(repo).output().expect("git runs");
        assert!(out.status.success(), "git config {key}: {}", String::from_utf8_lossy(&out.stderr));
    }
}

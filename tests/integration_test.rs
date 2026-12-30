use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_ghpush")
}

struct TempWorkspace {
    path: PathBuf,
}

impl TempWorkspace {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ghpush_e2e_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self { path: dir }
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct GitHttpServer {
    base_url: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl GitHttpServer {
    fn start(bare_repo: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        listener
            .set_nonblocking(true)
            .expect("set_nonblocking");
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        handle_git_http(stream, &bare_repo);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://{addr}/repo.git"),
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for GitHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_git_http(mut stream: TcpStream, bare_repo: &Path) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    let mut content_length: usize = 0;
    let mut chunked = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            }
        }
    }

    let body = if chunked {
        read_chunked_body(&mut reader)
    } else if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        reader.read_exact(&mut buf).unwrap();
        buf
    } else {
        Vec::new()
    };

    if method == "GET" && target.starts_with("/repo.git/info/refs") {
        let service = if target.contains("service=git-receive-pack") {
            "git-receive-pack"
        } else {
            "git-upload-pack"
        };
        let subcmd = service.strip_prefix("git-").unwrap();
        let out = Command::new("git")
            .args([subcmd, "--stateless-rpc", "--advertise-refs"])
            .arg(bare_repo)
            .output()
            .unwrap();

        let svc_line = format!("# service={service}\n");
        let pkt = format!("{:04x}{svc_line}0000", svc_line.len() + 4);
        let mut payload = pkt.into_bytes();
        payload.extend_from_slice(&out.stdout);

        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-{service}-advertisement\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(&payload);
    } else if method == "POST"
        && (target == "/repo.git/git-receive-pack" || target == "/repo.git/git-upload-pack")
    {
        let service = target.rsplit('/').next().unwrap();
        let subcmd = service.strip_prefix("git-").unwrap();
        let mut child = Command::new("git")
            .args([subcmd, "--stateless-rpc"])
            .arg(bare_repo)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&body);
        }
        let out = child.wait_with_output().unwrap();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-{service}-result\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            out.stdout.len()
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(&out.stdout);
    } else {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        if reader.read_line(&mut size_line).unwrap_or(0) == 0 {
            break;
        }
        let hex = size_line.trim().split(';').next().unwrap_or("0");
        let size = usize::from_str_radix(hex, 16).unwrap_or(0);
        if size == 0 {
            let mut trailer = String::new();
            let _ = reader.read_line(&mut trailer);
            break;
        }
        let mut chunk = vec![0u8; size];
        reader.read_exact(&mut chunk).unwrap();
        out.extend_from_slice(&chunk);
        let mut crlf = [0u8; 2];
        let _ = reader.read_exact(&mut crlf);
    }
    out
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("failed to execute git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn configure_git_identity(dir: &Path) {
    run_git(dir, &["config", "user.name", "Test Bot"]);
    run_git(dir, &["config", "user.email", "test@example.com"]);
}

#[test]
fn e2e_init_commit_push_and_safety_gate() {
    let ws = TempWorkspace::new("push_and_safety");
    let bare = ws.path.join("remote.git");
    let local = ws.path.join("local");
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&local).unwrap();

    run_git(&bare, &["init", "--bare", "-b", "main"]);
    let server = GitHttpServer::start(bare.clone());

    fs::write(local.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    fs::write(local.join("README.md"), "# Demo\n").unwrap();

    let init_out = Command::new(bin_path())
        .args(["init", "-C", local.to_str().unwrap(), "--branch", "main"])
        .output()
        .unwrap();
    assert!(
        init_out.status.success(),
        "init stderr: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(local.join(".gitignore").exists());
    let gi = fs::read_to_string(local.join(".gitignore")).unwrap();
    assert!(gi.contains("/target/"));

    configure_git_identity(&local);

    let push_out = Command::new(bin_path())
        .args([
            "-C",
            local.to_str().unwrap(),
            "--url",
            &server.base_url,
            "-m",
            "chore: initial commit",
            "-y",
            "--no-color",
        ])
        .output()
        .unwrap();
    assert!(
        push_out.status.success(),
        "push failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&push_out.stdout),
        String::from_utf8_lossy(&push_out.stderr)
    );

    let log = run_git(&bare, &["log", "--oneline", "main"]);
    assert!(log.contains("chore: initial commit"));

    // Safety scanner should block unignored sensitive file (e.g. credentials.json) in -y mode
    fs::write(local.join("credentials.json"), "{\"api_key\":\"secret\"}\n").unwrap();
    let blocked_out = Command::new(bin_path())
        .args([
            "-C",
            local.to_str().unwrap(),
            "-m",
            "should block credentials",
            "-y",
            "--no-color",
        ])
        .output()
        .unwrap();
    assert!(!blocked_out.status.success());

    fs::remove_file(local.join("credentials.json")).unwrap();
    fs::write(local.join("notes.txt"), "hello rust\n").unwrap();
    let auto_out = Command::new(bin_path())
        .args([
            "-C",
            local.to_str().unwrap(),
            "--auto-msg",
            "-y",
            "--no-color",
        ])
        .output()
        .unwrap();
    assert!(
        auto_out.status.success(),
        "auto-msg push failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&auto_out.stdout),
        String::from_utf8_lossy(&auto_out.stderr)
    );

    let log2 = run_git(&bare, &["log", "--oneline", "main"]);
    assert!(log2.contains("chore: update notes.txt"));

    let status_out = Command::new(bin_path())
        .args(["-C", local.to_str().unwrap(), "status", "--no-color"])
        .output()
        .unwrap();
    assert!(status_out.status.success());
}

#[test]
fn e2e_pull_rebase_when_remote_ahead() {
    let ws = TempWorkspace::new("pull_rebase");
    let bare = ws.path.join("remote.git");
    let repo_a = ws.path.join("repo_a");
    let repo_b = ws.path.join("repo_b");
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&repo_a).unwrap();

    run_git(&bare, &["init", "--bare", "-b", "main"]);
    let server = GitHttpServer::start(bare.clone());

    run_git(&repo_a, &["init", "-b", "main"]);
    configure_git_identity(&repo_a);
    fs::write(repo_a.join("a.txt"), "base\n").unwrap();
    run_git(&repo_a, &["add", "-A"]);
    run_git(&repo_a, &["commit", "-m", "base"]);
    run_git(&repo_a, &["remote", "add", "origin", &server.base_url]);
    run_git(&repo_a, &["push", "-u", "origin", "main"]);

    run_git(&ws.path, &["clone", &server.base_url, "repo_b"]);
    configure_git_identity(&repo_b);
    fs::write(repo_b.join("b.txt"), "from b\n").unwrap();
    run_git(&repo_b, &["add", "-A"]);
    run_git(&repo_b, &["commit", "-m", "commit from b"]);
    run_git(&repo_b, &["push", "origin", "main"]);

    fs::write(repo_a.join("a.txt"), "updated from a\n").unwrap();
    let out = Command::new(bin_path())
        .args([
            "-C",
            repo_a.to_str().unwrap(),
            "-m",
            "commit from a",
            "--pull",
            "-y",
            "--no-color",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "pull+push failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let log = run_git(&bare, &["log", "--oneline", "main"]);
    assert!(log.contains("commit from a"));
    assert!(log.contains("commit from b"));
}

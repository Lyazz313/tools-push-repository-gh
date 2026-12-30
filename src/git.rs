use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct GitAuth {
    pub token: String,
}

impl GitAuth {
    fn extraheader_value(&self) -> String {
        let credentials = format!("x-access-token:{}", self.token);
        let encoded = base64_encode(credentials.as_bytes());
        format!("Authorization: Basic {encoded}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub code: char,
    pub path: String,
}

#[derive(Debug, Clone, Default)]
pub struct RepoStatus {
    pub root: PathBuf,
    pub branch: Option<String>,
    pub detached: bool,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub has_commits: bool,
    pub has_conflicts: bool,
    pub staged: Vec<FileChange>,
    pub unstaged: Vec<FileChange>,
    pub untracked: Vec<String>,
    pub remotes: Vec<(String, String)>,
}

impl RepoStatus {
    pub fn has_uncommitted_changes(&self) -> bool {
        !self.staged.is_empty() || !self.unstaged.is_empty() || !self.untracked.is_empty()
    }

    pub fn candidate_paths(&self, include_unstaged: bool, explicit_files: &[String]) -> Vec<String> {
        if !explicit_files.is_empty() {
            return explicit_files.to_vec();
        }
        let mut set = BTreeSet::new();
        for f in &self.staged {
            if f.code != 'D' {
                set.insert(f.path.clone());
            }
        }
        if include_unstaged {
            for f in &self.unstaged {
                if f.code != 'D' {
                    set.insert(f.path.clone());
                }
            }
            for u in &self.untracked {
                set.insert(u.clone());
            }
        }
        set.into_iter().collect()
    }

    pub fn remote_url(&self, name: &str) -> Option<&str> {
        self.remotes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, url)| url.as_str())
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PushOptions {
    pub force_with_lease: bool,
    pub push_tags: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    Pushed(String),
    RejectedNonFastForward(String),
}

pub fn ensure_git_installed() -> Result<String, String> {
    let out = Command::new("git")
        .arg("--version")
        .output()
        .map_err(|e| format!("Git tidak ditemukan di PATH ({e}). Pastikan Git sudah terinstal."))?;
    if !out.status.success() {
        return Err("Gagal menjalankan `git --version`.".to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn repo_root(dir: &Path) -> Result<Option<PathBuf>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| format!("Gagal menjalankan git rev-parse: {e}"))?;
    if !out.status.success() {
        return Ok(None);
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if raw.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(raw)))
    }
}

pub fn init_repo(dir: &Path, branch: &str) -> Result<(), String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["init", "-b", branch])
        .output()
        .map_err(|e| format!("Gagal menjalankan git init: {e}"))?;
    if out.status.success() {
        return Ok(());
    }

    // Fallback untuk Git lama yang belum mendukung `-b`
    let fallback = run_git(dir, &["init"], None)?;
    let _ = fallback;
    ensure_branch(dir, branch, false)?;
    Ok(())
}

pub fn status(dir: &Path) -> Result<RepoStatus, String> {
    let root = repo_root(dir)?.ok_or_else(|| {
        format!(
            "Direktori '{}' belum menjadi repositori Git.",
            dir.display()
        )
    })?;
    let raw = run_git(
        &root,
        &[
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain=v2",
            "--branch",
        ],
        None,
    )?;
    let mut parsed = parse_porcelain_v2(&raw)?;
    parsed.root = root.clone();
    parsed.remotes = list_remotes(&root)?;
    Ok(parsed)
}

pub fn parse_porcelain_v2(raw: &str) -> Result<RepoStatus, String> {
    let mut st = RepoStatus {
        has_commits: true,
        ..RepoStatus::default()
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("# ") {
            if let Some(oid) = rest.strip_prefix("branch.oid ") {
                if oid.trim() == "(initial)" {
                    st.has_commits = false;
                }
            } else if let Some(head) = rest.strip_prefix("branch.head ") {
                let head = head.trim();
                if head == "(detached)" {
                    st.detached = true;
                    st.branch = None;
                } else {
                    st.detached = false;
                    st.branch = Some(head.to_string());
                }
            } else if let Some(up) = rest.strip_prefix("branch.upstream ") {
                st.upstream = Some(up.trim().to_string());
            } else if let Some(ab) = rest.strip_prefix("branch.ab ") {
                for part in ab.split_whitespace() {
                    if let Some(a) = part.strip_prefix('+') {
                        st.ahead = a.parse().unwrap_or(0);
                    } else if let Some(b) = part.strip_prefix('-') {
                        st.behind = b.parse().unwrap_or(0);
                    }
                }
            }
            continue;
        }

        if let Some(path) = line.strip_prefix("? ") {
            st.untracked.push(path.to_string());
        } else if line.starts_with("1 ") {
            let parts: Vec<&str> = line.splitn(9, ' ').collect();
            if parts.len() == 9 {
                let xy = parts[1].as_bytes();
                let path = parts[8].to_string();
                if xy.len() == 2 {
                    if xy[0] != b'.' {
                        st.staged.push(FileChange {
                            code: xy[0] as char,
                            path: path.clone(),
                        });
                    }
                    if xy[1] != b'.' {
                        st.unstaged.push(FileChange {
                            code: xy[1] as char,
                            path,
                        });
                    }
                }
            }
        } else if line.starts_with("2 ") {
            let parts: Vec<&str> = line.splitn(10, ' ').collect();
            if parts.len() == 10 {
                let xy = parts[1].as_bytes();
                let new_path = parts[9].split('\t').next().unwrap_or(parts[9]).to_string();
                if xy.len() == 2 {
                    if xy[0] != b'.' {
                        st.staged.push(FileChange {
                            code: xy[0] as char,
                            path: new_path.clone(),
                        });
                    }
                    if xy[1] != b'.' {
                        st.unstaged.push(FileChange {
                            code: xy[1] as char,
                            path: new_path,
                        });
                    }
                }
            }
        } else if line.starts_with("u ") {
            st.has_conflicts = true;
            let parts: Vec<&str> = line.splitn(11, ' ').collect();
            if parts.len() == 11 {
                st.unstaged.push(FileChange {
                    code: 'U',
                    path: parts[10].to_string(),
                });
            }
        }
    }

    Ok(st)
}

pub fn ensure_branch(dir: &Path, target: &str, has_commits: bool) -> Result<(), String> {
    if !has_commits {
        run_git(dir, &["symbolic-ref", "HEAD", &format!("refs/heads/{target}")], None)?;
        return Ok(());
    }
    let exists = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["show-ref", "--verify", "--quiet", &format!("refs/heads/{target}")])
        .status()
        .map_err(|e| format!("Gagal mengecek branch '{target}': {e}"))?
        .success();

    if exists {
        run_git(dir, &["checkout", target], None)?;
    } else {
        run_git(dir, &["checkout", "-b", target], None)?;
    }
    Ok(())
}

pub fn list_remotes(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let raw = run_git(dir, &["remote", "-v"], None)?;
    let mut remotes = Vec::new();
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let (Some(name), Some(url), Some(kind)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if kind == "(push)" || !remotes.iter().any(|(n, _)| n == name) {
            if let Some(pos) = remotes.iter().position(|(n, _)| n == name) {
                remotes[pos].1 = url.to_string();
            } else {
                remotes.push((name.to_string(), url.to_string()));
            }
        }
    }
    Ok(remotes)
}

pub fn set_remote(dir: &Path, name: &str, url: &str) -> Result<(), String> {
    let remotes = list_remotes(dir)?;
    if remotes.iter().any(|(n, _)| n == name) {
        run_git(dir, &["remote", "set-url", name, url], None)?;
    } else {
        run_git(dir, &["remote", "add", name, url], None)?;
    }
    Ok(())
}

pub fn stage_all(dir: &Path) -> Result<(), String> {
    run_git(dir, &["add", "-A"], None)?;
    Ok(())
}

pub fn stage_files(dir: &Path, files: &[String]) -> Result<(), String> {
    let mut args = vec!["add", "--"];
    for f in files {
        args.push(f.as_str());
    }
    run_git(dir, &args, None)?;
    Ok(())
}

pub fn commit(dir: &Path, message: &str, amend: bool) -> Result<(), String> {
    let mut args = vec!["commit"];
    if amend {
        args.push("--amend");
    }
    args.push("-m");
    args.push(message);
    run_git(dir, &args, None)?;
    Ok(())
}

pub fn pull_rebase(
    dir: &Path,
    remote: &str,
    branch: &str,
    auth: Option<&GitAuth>,
) -> Result<(), String> {
    run_git(dir, &["pull", "--rebase", remote, branch], auth)?;
    Ok(())
}

pub fn push(
    dir: &Path,
    remote: &str,
    branch: &str,
    opts: PushOptions,
    auth: Option<&GitAuth>,
) -> Result<PushOutcome, String> {
    let mut args: Vec<&str> = vec!["push", "-u"];
    if opts.force_with_lease {
        args.push("--force-with-lease");
    }
    if opts.dry_run {
        args.push("--dry-run");
    }
    args.push(remote);
    args.push(branch);

    let mut cmd = build_git_command(dir, &args, auth);
    let out = cmd
        .output()
        .map_err(|e| format!("Gagal menjalankan git push: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let combined = format!("{stdout}\n{stderr}").trim().to_string();

    if !out.status.success() {
        let lower = combined.to_lowercase();
        if lower.contains("non-fast-forward")
            || lower.contains("fetch first")
            || lower.contains("[rejected]")
        {
            return Ok(PushOutcome::RejectedNonFastForward(combined));
        }
        return Err(format!("git push gagal:\n{combined}"));
    }

    if opts.push_tags {
        let mut tag_args = vec!["push", remote, "--tags"];
        if opts.dry_run {
            tag_args.push("--dry-run");
        }
        run_git(dir, &tag_args, auth)?;
    }

    Ok(PushOutcome::Pushed(combined))
}

pub fn suggest_commit_message(status: &RepoStatus) -> String {
    let mut files = BTreeSet::new();
    for f in &status.staged {
        files.insert(f.path.as_str());
    }
    for f in &status.unstaged {
        files.insert(f.path.as_str());
    }
    for u in &status.untracked {
        files.insert(u.as_str());
    }

    if !status.has_commits {
        return "chore: initial commit".to_string();
    }

    let list: Vec<&str> = files.into_iter().collect();
    match list.len() {
        0 => "chore: update repository".to_string(),
        1 => format!("chore: update {}", list[0]),
        2..=3 => format!("chore: update {}", list.join(", ")),
        n => format!("chore: update {n} files ({}, {})", list[0], list[1]),
    }
}

pub fn parse_github_repo_slug(input: &str) -> Option<(String, String)> {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() {
        return None;
    }

    let path = if let Some(rest) = s.strip_prefix("git@github.com:") {
        rest
    } else if let Some(rest) = s.strip_prefix("ssh://git@github.com/") {
        rest
    } else if s.starts_with("https://") || s.starts_with("http://") {
        let without_scheme = s
            .strip_prefix("https://")
            .or_else(|| s.strip_prefix("http://"))?;
        let host_and_path = match without_scheme.find('@') {
            Some(at) => match without_scheme.find('/') {
                Some(slash) if at < slash => &without_scheme[at + 1..],
                None => &without_scheme[at + 1..],
                _ => without_scheme,
            },
            None => without_scheme,
        };
        host_and_path.strip_prefix("github.com/")?
    } else if !s.contains("://") && !s.contains(':') && !s.contains(' ') {
        s
    } else {
        return None;
    };

    let clean = path.strip_suffix(".git").unwrap_or(path).trim_end_matches('/');
    let mut parts = clean.split('/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

pub fn build_remote_url(owner: &str, repo: &str, ssh: bool) -> String {
    if ssh {
        format!("git@github.com:{owner}/{repo}.git")
    } else {
        format!("https://github.com/{owner}/{repo}.git")
    }
}

pub fn to_browser_url(remote_url: &str) -> Option<String> {
    parse_github_repo_slug(remote_url)
        .map(|(owner, repo)| format!("https://github.com/{owner}/{repo}"))
}

fn build_git_command(dir: &Path, args: &[&str], auth: Option<&GitAuth>) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    if let Some(auth) = auth {
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.env("GIT_CONFIG_COUNT", "1");
        cmd.env("GIT_CONFIG_KEY_0", "http.https://github.com/.extraheader");
        cmd.env("GIT_CONFIG_VALUE_0", auth.extraheader_value());
    }
    cmd
}

fn run_git(dir: &Path, args: &[&str], auth: Option<&GitAuth>) -> Result<String, String> {
    let mut cmd = build_git_command(dir, args, auth);
    let out = cmd
        .output()
        .map_err(|e| format!("Gagal menjalankan `git {}`: {e}", args.join(" ")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let msg = if stderr.is_empty() { stdout } else { stderr };
        return Err(format!("`git {}` gagal: {msg}", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_slugs_and_urls() {
        assert_eq!(
            parse_github_repo_slug("octocat/hello-world"),
            Some(("octocat".into(), "hello-world".into()))
        );
        assert_eq!(
            parse_github_repo_slug("https://github.com/octocat/hello-world.git"),
            Some(("octocat".into(), "hello-world".into()))
        );
        assert_eq!(
            parse_github_repo_slug("git@github.com:octocat/hello-world.git"),
            Some(("octocat".into(), "hello-world".into()))
        );
        assert_eq!(
            parse_github_repo_slug("https://user@github.com/octocat/hello-world/"),
            Some(("octocat".into(), "hello-world".into()))
        );
        assert_eq!(parse_github_repo_slug("https://gitlab.com/a/b"), None);
        assert_eq!(parse_github_repo_slug("invalid"), None);
    }

    #[test]
    fn parses_porcelain_v2_status() {
        let sample = "\
# branch.oid (initial)
# branch.head main
1 A. N... 000000 100644 100644 0000000 e69de29 Cargo.toml
1 .M N... 100644 100644 100644 e69de29 e69de29 src/main file.rs
? README.md
";
        let st = parse_porcelain_v2(sample).unwrap();
        assert!(!st.has_commits);
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert_eq!(st.staged.len(), 1);
        assert_eq!(st.staged[0].path, "Cargo.toml");
        assert_eq!(st.unstaged.len(), 1);
        assert_eq!(st.unstaged[0].path, "src/main file.rs");
        assert_eq!(st.untracked, vec!["README.md"]);
    }

    #[test]
    fn encodes_base64_rfc4648() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }
}

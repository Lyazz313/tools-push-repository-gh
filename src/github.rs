use std::io::Write;
use std::process::{Command, Stdio};

use crate::json::{self, JsonValue};

#[derive(Debug, Clone)]
pub struct GitHubClient {
    token: String,
}

#[derive(Debug, Clone)]
pub struct GitHubUser {
    pub login: String,
}

#[derive(Debug, Clone)]
pub struct GitHubRepo {
    pub full_name: String,
    pub html_url: String,
    pub clone_url: String,
    pub ssh_url: String,
    pub private: bool,
}

#[derive(Debug, Clone)]
pub struct CreateRepoRequest {
    pub org: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub private: bool,
}

impl GitHubClient {
    pub fn new(token: String) -> Self {
        Self { token }
    }

    pub fn get_authenticated_user(&self) -> Result<GitHubUser, String> {
        let (status, body) = self.request("GET", "https://api.github.com/user", None)?;
        if status != 200 {
            return Err(format_api_error(status, &body));
        }
        let json = json::parse(&body)?;
        let login = json
            .get_str("login")
            .ok_or_else(|| "Respons GitHub API tidak memiliki field 'login'".to_string())?
            .to_string();
        Ok(GitHubUser { login })
    }

    pub fn get_repo(&self, owner: &str, repo: &str) -> Result<Option<GitHubRepo>, String> {
        let url = format!("https://api.github.com/repos/{owner}/{repo}");
        let (status, body) = self.request("GET", &url, None)?;
        if status == 404 {
            return Ok(None);
        }
        if status != 200 {
            return Err(format_api_error(status, &body));
        }
        let json = json::parse(&body)?;
        parse_repo(&json).map(Some)
    }

    pub fn create_repo(&self, req: &CreateRepoRequest) -> Result<GitHubRepo, String> {
        let url = match &req.org {
            Some(org) => format!("https://api.github.com/orgs/{org}/repos"),
            None => "https://api.github.com/user/repos".to_string(),
        };

        let mut fields = vec![
            ("name".to_string(), JsonValue::String(req.name.clone())),
            ("private".to_string(), JsonValue::Bool(req.private)),
        ];
        if let Some(desc) = &req.description {
            if !desc.trim().is_empty() {
                fields.push((
                    "description".to_string(),
                    JsonValue::String(desc.trim().to_string()),
                ));
            }
        }
        let payload = JsonValue::Object(fields).to_string();

        let (status, body) = self.request("POST", &url, Some(&payload))?;
        if status != 201 {
            return Err(format_api_error(status, &body));
        }
        let json = json::parse(&body)?;
        parse_repo(&json)
    }

    fn request(&self, method: &str, url: &str, json_body: Option<&str>) -> Result<(u16, String), String> {
        let curl_bin = if cfg!(windows) { "curl.exe" } else { "curl" };
        let mut cmd = Command::new(curl_bin);
        cmd.args([
            "--silent",
            "--show-error",
            "--location",
            "--request",
            method,
            "--write-out",
            "\n%{http_code}",
            "--config",
            "-",
        ]);

        if let Some(body) = json_body {
            cmd.args(["--header", "Content-Type: application/json"]);
            cmd.args(["--data-raw", body]);
        }
        cmd.arg(url);

        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| {
            format!("Gagal menjalankan `{curl_bin}` untuk GitHub API: {e}")
        })?;

        if let Some(mut stdin) = child.stdin.take() {
            let cfg = format_curl_config(&self.token);
            stdin
                .write_all(cfg.as_bytes())
                .map_err(|e| format!("Gagal mengirim header otorisasi ke curl: {e}"))?;
        }

        let out = child
            .wait_with_output()
            .map_err(|e| format!("Gagal menunggu respons curl: {e}"))?;

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(format!("Permintaan ke GitHub API gagal: {stderr}"));
        }

        let text = String::from_utf8_lossy(&out.stdout);
        let (body, code_str) = text
            .trim_end_matches(&['\r', '\n'][..])
            .rsplit_once('\n')
            .ok_or_else(|| "Format respons HTTP dari curl tidak terduga".to_string())?;
        let status: u16 = code_str
            .trim()
            .parse()
            .map_err(|_| format!("Kode status HTTP tidak valid: '{code_str}'"))?;

        Ok((status, body.to_string()))
    }
}

fn format_curl_config(token: &str) -> String {
    let escaped = token.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "header = \"Accept: application/vnd.github+json\"\n\
         header = \"Authorization: Bearer {escaped}\"\n\
         header = \"User-Agent: ghpush/0.1.0\"\n\
         header = \"X-GitHub-Api-Version: 2022-11-28\"\n"
    )
}

fn parse_repo(json: &JsonValue) -> Result<GitHubRepo, String> {
    let full_name = json
        .get_str("full_name")
        .ok_or_else(|| "Respons GitHub repo tidak memiliki 'full_name'".to_string())?
        .to_string();
    let html_url = json
        .get_str("html_url")
        .ok_or_else(|| "Respons GitHub repo tidak memiliki 'html_url'".to_string())?
        .to_string();
    let clone_url = json
        .get_str("clone_url")
        .ok_or_else(|| "Respons GitHub repo tidak memiliki 'clone_url'".to_string())?
        .to_string();
    let ssh_url = json
        .get_str("ssh_url")
        .ok_or_else(|| "Respons GitHub repo tidak memiliki 'ssh_url'".to_string())?
        .to_string();
    let private = json.get_bool("private").unwrap_or(false);

    Ok(GitHubRepo {
        full_name,
        html_url,
        clone_url,
        ssh_url,
        private,
    })
}

fn format_api_error(status: u16, body: &str) -> String {
    if let Ok(parsed) = json::parse(body) {
        let msg = parsed.get_str("message").unwrap_or("Unknown error");
        let detail = parsed
            .get("errors")
            .and_then(JsonValue::as_array)
            .and_then(|arr| arr.first())
            .and_then(|item| item.get_str("message"));
        if let Some(detail) = detail {
            return format!("GitHub API HTTP {status}: {msg} ({detail})");
        }
        return format!("GitHub API HTTP {status}: {msg}");
    }
    format!("GitHub API HTTP {status}: {}", body.trim())
}

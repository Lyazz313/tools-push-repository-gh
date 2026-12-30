use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

pub const WARN_SIZE_BYTES: u64 = 50 * 1024 * 1024; // 50 MiB
pub const MAX_SIZE_BYTES: u64 = 100 * 1024 * 1024; // 100 MiB (batas GitHub)

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindingKind {
    SensitiveFile,
    OversizedBlocker(u64),
    LargeWarning(u64),
    BuildArtifactDir,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyFinding {
    pub path: String,
    pub kind: FindingKind,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct SafetyReport {
    pub findings: Vec<SafetyFinding>,
}

impl SafetyReport {
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }

    pub fn has_blockers(&self) -> bool {
        self.findings
            .iter()
            .any(|f| matches!(f.kind, FindingKind::OversizedBlocker(_)))
    }

    pub fn suggested_gitignore_entries(&self) -> Vec<String> {
        let mut entries = BTreeSet::new();
        for f in &self.findings {
            let trimmed = f.path.trim_end_matches('/');
            if matches!(f.kind, FindingKind::BuildArtifactDir) {
                entries.insert(format!("{trimmed}/"));
            } else {
                entries.insert(f.path.clone());
            }
        }
        entries.into_iter().collect()
    }
}

pub fn scan_paths(root: &Path, candidate_paths: &[String]) -> SafetyReport {
    let mut report = SafetyReport::default();
    let mut seen = BTreeSet::new();

    for rel in candidate_paths {
        let normalized = rel.replace('\\', "/");
        if !seen.insert(normalized.clone()) {
            continue;
        }
        let full = root.join(rel);
        if is_unignored_artifact_dir(&normalized, &full) {
            report.findings.push(SafetyFinding {
                path: normalized,
                kind: FindingKind::BuildArtifactDir,
                reason: "Direktori dependensi/build besar belum masuk .gitignore".to_string(),
            });
            continue;
        }

        if full.is_dir() {
            scan_dir_limited(root, &full, &mut report, &mut seen, 0);
            continue;
        }

        inspect_file(&normalized, &full, &mut report);
    }

    report
}

fn scan_dir_limited(
    root: &Path,
    dir: &Path,
    report: &mut SafetyReport,
    seen: &mut BTreeSet<String>,
    depth: usize,
) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(500) {
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str == ".git" || rel_str.starts_with(".git/") {
            continue;
        }
        if !seen.insert(rel_str.clone()) {
            continue;
        }
        if is_unignored_artifact_dir(&rel_str, &path) {
            report.findings.push(SafetyFinding {
                path: format!("{rel_str}/"),
                kind: FindingKind::BuildArtifactDir,
                reason: "Direktori dependensi/build besar belum masuk .gitignore".to_string(),
            });
            continue;
        }
        if path.is_dir() {
            scan_dir_limited(root, &path, report, seen, depth + 1);
        } else {
            inspect_file(&rel_str, &path, report);
        }
    }
}

fn inspect_file(rel_path: &str, full_path: &Path, report: &mut SafetyReport) {
    if let Some(reason) = sensitive_reason(rel_path) {
        report.findings.push(SafetyFinding {
            path: rel_path.to_string(),
            kind: FindingKind::SensitiveFile,
            reason,
        });
    }

    if let Ok(meta) = fs::metadata(full_path) {
        if meta.is_file() {
            let len = meta.len();
            if len >= MAX_SIZE_BYTES {
                report.findings.push(SafetyFinding {
                    path: rel_path.to_string(),
                    kind: FindingKind::OversizedBlocker(len),
                    reason: format!(
                        "Ukuran {} melebihi batas 100 MiB GitHub",
                        format_bytes(len)
                    ),
                });
            } else if len >= WARN_SIZE_BYTES {
                report.findings.push(SafetyFinding {
                    path: rel_path.to_string(),
                    kind: FindingKind::LargeWarning(len),
                    reason: format!(
                        "File berukuran besar ({}), disarankan pakai Git LFS",
                        format_bytes(len)
                    ),
                });
            }
        }
    }
}

fn is_unignored_artifact_dir(rel_path: &str, full_path: &Path) -> bool {
    if !rel_path.ends_with('/') && !full_path.is_dir() {
        return false;
    }
    let trimmed = rel_path.trim_end_matches('/');
    let name = trimmed.rsplit('/').next().unwrap_or(trimmed);
    matches!(
        name,
        "node_modules" | "target" | ".venv" | "venv" | "__pycache__"
    )
}

pub fn sensitive_reason(rel_path: &str) -> Option<String> {
    let lower = rel_path.replace('\\', "/").to_lowercase();
    let filename = lower.rsplit('/').next().unwrap_or(&lower);

    if matches!(
        filename,
        ".env.example" | ".env.sample" | ".env.template" | ".env.schema"
    ) || filename.ends_with(".tfvars.example")
    {
        return None;
    }

    if filename == ".env" || filename.starts_with(".env.") {
        return Some("File environment (.env) berpotensi berisi rahasia/API key".to_string());
    }

    let key_exts = [".pem", ".key", ".p12", ".pfx", ".jks", ".ppk"];
    if key_exts.iter().any(|ext| filename.ends_with(ext)) {
        return Some("File private key / sertifikat".to_string());
    }

    if matches!(
        filename,
        "id_rsa"
            | "id_dsa"
            | "id_ecdsa"
            | "id_ed25519"
            | "credentials.json"
            | "secrets.json"
            | "secrets.yaml"
            | "secrets.yml"
            | ".npmrc"
            | ".pypirc"
            | ".netrc"
    ) {
        return Some("File kredensial sensitif".to_string());
    }

    if filename.ends_with(".tfvars")
        || (filename.contains("service-account") && filename.ends_with(".json"))
        || (filename.contains("service_account") && filename.ends_with(".json"))
    {
        return Some("File konfigurasi kredensial/rahasia".to_string());
    }

    None
}

pub fn append_to_gitignore(root: &Path, entries: &[String]) -> Result<usize, String> {
    if entries.is_empty() {
        return Ok(0);
    }
    let path = root.join(".gitignore");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let existing_lines: BTreeSet<&str> = existing.lines().map(str::trim).collect();

    let mut to_add = Vec::new();
    for entry in entries {
        let normalized = entry.trim();
        if !normalized.is_empty() && !existing_lines.contains(normalized) {
            to_add.push(normalized.to_string());
        }
    }

    if to_add.is_empty() {
        return Ok(0);
    }

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("Gagal membuka .gitignore: {e}"))?;

    if !existing.is_empty() && !existing.ends_with('\n') {
        writeln!(file).map_err(|e| format!("Gagal menulis .gitignore: {e}"))?;
    }
    for item in &to_add {
        writeln!(file, "{item}").map_err(|e| format!("Gagal menulis .gitignore: {e}"))?;
    }
    Ok(to_add.len())
}

pub fn format_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_secrets_and_allows_examples() {
        assert!(sensitive_reason(".env").is_some());
        assert!(sensitive_reason("backend/.env.production").is_some());
        assert!(sensitive_reason(".env.example").is_none());
        assert!(sensitive_reason("certs/server.pem").is_some());
        assert!(sensitive_reason("keys/id_ed25519").is_some());
        assert!(sensitive_reason("src/main.rs").is_none());
    }

    #[test]
    fn appends_unique_gitignore_entries() {
        let temp = std::env::temp_dir().join(format!("ghpush_safety_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();
        fs::write(temp.join(".gitignore"), "/target/").unwrap();

        let added = append_to_gitignore(
            &temp,
            &[
                "/target/".to_string(),
                ".env".to_string(),
                "node_modules/".to_string(),
            ],
        )
        .unwrap();
        assert_eq!(added, 2);

        let content = fs::read_to_string(temp.join(".gitignore")).unwrap();
        assert_eq!(content, "/target/\n.env\nnode_modules/\n");

        let _ = fs::remove_dir_all(&temp);
    }
}

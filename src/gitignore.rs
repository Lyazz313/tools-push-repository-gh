use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TemplateKind {
    Rust,
    Node,
    Python,
    Go,
    General,
}

impl TemplateKind {
    pub fn parse(raw: &str) -> Result<Option<Self>, String> {
        match raw.trim().to_lowercase().as_str() {
            "auto" => Ok(None),
            "rust" => Ok(Some(Self::Rust)),
            "node" | "js" | "ts" | "javascript" | "typescript" => Ok(Some(Self::Node)),
            "python" | "py" => Ok(Some(Self::Python)),
            "go" | "golang" => Ok(Some(Self::Go)),
            "general" | "default" => Ok(Some(Self::General)),
            other => Err(format!(
                "Template .gitignore tidak dikenal: '{other}'. Pilihan: auto, rust, node, python, go, general"
            )),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Node => "Node.js",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::General => "General",
        }
    }
}

pub fn detect_templates(dir: &Path) -> Vec<TemplateKind> {
    let mut detected = BTreeSet::new();
    if dir.join("Cargo.toml").exists() {
        detected.insert(TemplateKind::Rust);
    }
    if dir.join("package.json").exists() {
        detected.insert(TemplateKind::Node);
    }
    if dir.join("pyproject.toml").exists()
        || dir.join("requirements.txt").exists()
        || dir.join("setup.py").exists()
    {
        detected.insert(TemplateKind::Python);
    }
    if dir.join("go.mod").exists() {
        detected.insert(TemplateKind::Go);
    }
    if detected.is_empty() {
        detected.insert(TemplateKind::General);
    }
    detected.into_iter().collect()
}

pub fn build_gitignore_content(templates: &[TemplateKind]) -> String {
    let mut sections: Vec<(&str, &[&str])> = vec![(
        "Umum & Rahasia",
        &[
            ".env",
            ".env.local",
            ".env.*.local",
            "!.env.example",
            ".DS_Store",
            "Thumbs.db",
            "*.log",
        ],
    )];

    for kind in templates {
        match kind {
            TemplateKind::Rust => sections.push(("Rust", &["/target/", "**/*.rs.bk", "*.pdb"])),
            TemplateKind::Node => sections.push((
                "Node.js",
                &[
                    "node_modules/",
                    "dist/",
                    "build/",
                    ".next/",
                    ".nuxt/",
                    "coverage/",
                    ".eslintcache",
                ],
            )),
            TemplateKind::Python => sections.push((
                "Python",
                &[
                    "__pycache__/",
                    "*.py[cod]",
                    ".venv/",
                    "venv/",
                    "*.egg-info/",
                    ".pytest_cache/",
                    ".mypy_cache/",
                ],
            )),
            TemplateKind::Go => {
                sections.push(("Go", &["bin/", "*.exe", "*.test", "*.out"]))
            }
            TemplateKind::General => {}
        }
    }

    let mut seen = BTreeSet::new();
    let mut out = String::from("# Dihasilkan oleh ghpush\n");
    for (title, entries) in sections {
        let mut added_header = false;
        for entry in entries {
            if seen.insert(*entry) {
                if !added_header {
                    out.push('\n');
                    out.push_str("# ");
                    out.push_str(title);
                    out.push('\n');
                    added_header = true;
                }
                out.push_str(entry);
                out.push('\n');
            }
        }
    }
    out
}

pub fn ensure_gitignore_if_missing(
    dir: &Path,
    explicit: Option<TemplateKind>,
) -> Result<Option<Vec<TemplateKind>>, String> {
    let path = dir.join(".gitignore");
    if path.exists() {
        return Ok(None);
    }
    let templates = match explicit {
        Some(kind) => vec![kind],
        None => detect_templates(dir),
    };
    let content = build_gitignore_content(&templates);
    fs::write(&path, content).map_err(|e| format!("Gagal menulis .gitignore: {e}"))?;
    Ok(Some(templates))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_deduplicated_rust_node_gitignore() {
        let content = build_gitignore_content(&[TemplateKind::Rust, TemplateKind::Node]);
        assert!(content.contains("/target/"));
        assert!(content.contains("node_modules/"));
        assert!(content.contains(".env"));
        assert!(content.contains("!.env.example"));
    }

    #[test]
    fn detects_templates_in_temp_dir() {
        let temp = std::env::temp_dir().join(format!(
            "ghpush_gitignore_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();
        fs::write(temp.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        fs::write(temp.join("package.json"), "{}").unwrap();

        let detected = detect_templates(&temp);
        assert_eq!(detected, vec![TemplateKind::Rust, TemplateKind::Node]);

        let _ = fs::remove_dir_all(&temp);
    }
}

use std::path::Path;

use crate::cli::{CreateArgs, InitArgs, PushArgs, StatusArgs};
use crate::git::{self, GitAuth, PushOptions, PushOutcome, RepoStatus};
use crate::github::{CreateRepoRequest, GitHubClient};
use crate::gitignore::{self, TemplateKind};
use crate::safety::{self, FindingKind};
use crate::ui::Ui;

pub fn run_status(args: &StatusArgs, ui: &Ui) -> Result<(), String> {
    validate_dir(&args.global.dir)?;
    git::ensure_git_installed()?;

    let status = git::status(&args.global.dir)?;
    ui.header("Status Repositori");
    print_status_summary(&status, ui);

    let candidates = status.candidate_paths(true, &[]);
    let report = safety::scan_paths(&status.root, &candidates);
    if report.is_clean() {
        ui.ok("Scan keamanan: tidak ditemukan file sensitif atau file melebihi batas ukuran.");
    } else {
        println!();
        ui.warn("Hasil scan keamanan:");
        for f in &report.findings {
            println!("  - {} ({})", ui.yellow(&f.path), f.reason);
        }
    }
    Ok(())
}

pub fn run_init(args: &InitArgs, ui: &Ui) -> Result<(), String> {
    validate_dir(&args.global.dir)?;
    git::ensure_git_installed()?;

    if let Some(root) = git::repo_root(&args.global.dir)? {
        ui.info(&format!(
            "Direktori sudah merupakan repo Git di {}",
            root.display()
        ));
    } else {
        git::init_repo(&args.global.dir, &args.branch)?;
        ui.ok(&format!(
            "Repositori Git diinisialisasi dengan branch '{}'",
            args.branch
        ));
    }

    match gitignore::ensure_gitignore_if_missing(&args.global.dir, args.template)? {
        Some(kinds) => {
            let names: Vec<&str> = kinds.iter().map(|k| k.label()).collect();
            ui.ok(&format!(".gitignore dibuat (template: {})", names.join(", ")));
        }
        None => ui.info(".gitignore sudah ada, tidak ditimpa."),
    }
    Ok(())
}

pub fn run_create(args: &CreateArgs, ui: &Ui) -> Result<(), String> {
    validate_dir(&args.global.dir)?;
    let token = resolve_token(args.token.as_deref(), ui, true)?
        .ok_or_else(|| "GitHub token diperlukan untuk membuat repositori.".to_string())?;
    let client = GitHubClient::new(token);

    ui.info("Memverifikasi akun GitHub...");
    let user = client.get_authenticated_user()?;
    ui.ok(&format!("Terautentikasi sebagai '{}'", user.login));

    let raw_repo = match &args.repo {
        Some(r) => r.clone(),
        None => {
            let default_name = default_repo_name(&args.global.dir);
            if args.global.yes {
                default_name
            } else {
                ui.prompt("Nama repositori (atau owner/repo)", Some(&default_name))?
            }
        }
    };

    let (org, name) = parse_target_repo(&raw_repo, &user.login)?;
    ui.info(&format!(
        "Membuat repositori {} ({})...",
        ui.bold(&format!(
            "{}/{}",
            org.as_deref().unwrap_or(&user.login),
            name
        )),
        if args.private { "private" } else { "public" }
    ));

    let created = client.create_repo(&CreateRepoRequest {
        org,
        name,
        description: args.description.clone(),
        private: args.private,
    })?;

    ui.ok(&format!(
        "Repositori berhasil dibuat ({}): {}",
        if created.private { "private" } else { "public" },
        created.html_url
    ));

    if args.link {
        if let Some(root) = git::repo_root(&args.global.dir)? {
            let url = if args.ssh {
                &created.ssh_url
            } else {
                &created.clone_url
            };
            git::set_remote(&root, &args.remote, url)?;
            ui.ok(&format!("Remote '{}' diarahkan ke {}", args.remote, url));
        }
    }

    Ok(())
}

pub fn run_push(args: &PushArgs, ui: &Ui) -> Result<(), String> {
    validate_dir(&args.global.dir)?;
    let git_ver = git::ensure_git_installed()?;
    ui.header("ghpush - GitHub Repository Push");
    ui.info(&format!("Menggunakan {git_ver}"));

    // 1. Pastikan sudah menjadi repo Git
    ui.step(1, 5, "Memeriksa repositori lokal");
    if git::repo_root(&args.global.dir)?.is_none() {
        handle_uninitialized_repo(args, ui)?;
    }

    let mut status = git::status(&args.global.dir)?;
    if status.has_conflicts {
        return Err(
            "Ditemukan merge conflict. Selesaikan conflict terlebih dahulu sebelum push."
                .to_string(),
        );
    }

    let target_branch = resolve_branch(args, &status, ui)?;
    if status.branch.as_deref() != Some(target_branch.as_str()) {
        git::ensure_branch(&status.root, &target_branch, status.has_commits)?;
        ui.ok(&format!("Beralih ke branch '{target_branch}'"));
        status = git::status(&status.root)?;
    }
    print_status_summary(&status, ui);

    // 2. Scan keamanan sebelum staging
    ui.step(2, 5, "Memeriksa keamanan & ukuran file");
    if !args.skip_safety && !args.no_add {
        run_safety_gate(&status, &args.files, ui)?;
        status = git::status(&status.root)?;
    } else {
        ui.info("Pemeriksaan keamanan dilewati.");
    }

    // 3. Stage & Commit jika ada perubahan
    ui.step(3, 5, "Staging & Commit perubahan");
    stage_and_commit(args, &mut status, ui)?;

    if !status.has_commits {
        return Err("Belum ada commit di repositori ini. Tidak ada yang bisa di-push.".to_string());
    }

    // 4. Pastikan remote GitHub tersedia
    ui.step(4, 5, "Menyiapkan remote GitHub");
    let mut token = resolve_token(args.token.as_deref(), ui, false)?;
    let remote_url = ensure_remote(args, &status, &mut token, ui)?;

    // 5. Push ke GitHub
    ui.step(5, 5, &format!("Push branch '{target_branch}' ke '{}'", args.remote));
    let auth = token.map(|t| GitAuth { token: t });
    let push_opts = PushOptions {
        force_with_lease: args.force_lease,
        push_tags: args.tags,
        dry_run: args.dry_run,
    };

    match git::push(&status.root, &args.remote, &target_branch, push_opts, auth.as_ref())? {
        PushOutcome::Pushed(output) => {
            if !output.is_empty() {
                println!("{}", ui.dim(&output));
            }
            if args.dry_run {
                ui.ok("Dry-run selesai (tidak ada data yang benar-benar dikirim).");
            } else {
                ui.ok("Push ke GitHub berhasil!");
            }
        }
        PushOutcome::RejectedNonFastForward(msg) => {
            ui.warn("Push ditolak karena remote memiliki commit yang belum ada di lokal.");
            let should_pull = if args.pull_rebase {
                true
            } else if args.global.yes {
                false
            } else {
                ui.confirm_strict("Jalankan `git pull --rebase` lalu coba push lagi?", true)?
            };

            if !should_pull {
                return Err(format!(
                    "Push ditolak (non-fast-forward). Jalankan ulang dengan `--pull` atau `--force-lease`.\nDetail:\n{msg}"
                ));
            }

            ui.info("Menarik perubahan remote dengan `git pull --rebase`...");
            git::pull_rebase(&status.root, &args.remote, &target_branch, auth.as_ref())?;
            match git::push(&status.root, &args.remote, &target_branch, push_opts, auth.as_ref())? {
                PushOutcome::Pushed(output) => {
                    if !output.is_empty() {
                        println!("{}", ui.dim(&output));
                    }
                    ui.ok("Rebase dan push ke GitHub berhasil!");
                }
                PushOutcome::RejectedNonFastForward(err) => {
                    return Err(format!("Push tetap ditolak setelah rebase:\n{err}"));
                }
            }
        }
    }

    if let Some(browser_url) = git::to_browser_url(&remote_url) {
        println!();
        println!(
            "  {} {}",
            ui.bold("URL Repositori:"),
            ui.cyan(&browser_url)
        );
    }
    Ok(())
}

fn validate_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        return Err(format!("Direktori '{}' tidak ditemukan.", dir.display()));
    }
    if !dir.is_dir() {
        return Err(format!("'{}' bukan sebuah direktori.", dir.display()));
    }
    Ok(())
}

fn print_status_summary(status: &RepoStatus, ui: &Ui) {
    let branch_label = match &status.branch {
        Some(b) => b.as_str(),
        None if status.detached => "(HEAD detached)",
        None => "(belum ada branch)",
    };
    println!("  Root     : {}", status.root.display());
    println!("  Branch   : {}", ui.cyan(branch_label));
    if let Some(up) = &status.upstream {
        println!(
            "  Upstream : {up} (ahead {}, behind {})",
            status.ahead, status.behind
        );
    }
    if status.remotes.is_empty() {
        println!("  Remote   : {}", ui.yellow("(belum ada)"));
    } else {
        for (name, url) in &status.remotes {
            println!("  Remote   : {name} -> {url}");
        }
    }
    if !status.has_uncommitted_changes() {
        println!("  Perubahan: {}", ui.green("bersih (tidak ada perubahan)"));
    } else {
        println!(
            "  Perubahan: {} staged, {} modified/unstaged, {} untracked",
            status.staged.len(),
            status.unstaged.len(),
            status.untracked.len()
        );
    }
}

fn handle_uninitialized_repo(args: &PushArgs, ui: &Ui) -> Result<(), String> {
    let should_init = if args.init {
        true
    } else if args.global.yes {
        false
    } else {
        ui.confirm_auto(
            "Direktori ini belum menjadi repositori Git. Inisialisasi sekarang (`git init`)?",
            true,
        )?
    };

    if !should_init {
        return Err("Dibatalkan. Jalankan dengan `--init` untuk inisialisasi otomatis.".to_string());
    }

    let branch = args.branch.as_deref().unwrap_or("main");
    git::init_repo(&args.global.dir, branch)?;
    ui.ok(&format!("Git repo diinisialisasi pada branch '{branch}'"));

    if !args.global.dir.join(".gitignore").exists() {
        let create_gi = if args.init || args.template.is_some() {
            true
        } else {
            ui.confirm_auto("Buat file .gitignore otomatis sesuai tipe proyek?", true)?
        };
        if create_gi {
            if let Some(kinds) = gitignore::ensure_gitignore_if_missing(&args.global.dir, args.template)? {
                let names: Vec<&str> = kinds.iter().map(TemplateKind::label).collect();
                ui.ok(&format!(".gitignore dibuat ({})", names.join(", ")));
            }
        }
    }
    Ok(())
}

fn resolve_branch(args: &PushArgs, status: &RepoStatus, ui: &Ui) -> Result<String, String> {
    if let Some(b) = &args.branch {
        return Ok(b.clone());
    }
    if let Some(b) = &status.branch {
        return Ok(b.clone());
    }
    if status.detached {
        if args.global.yes {
            return Err("HEAD dalam kondisi detached. Tentukan branch target dengan `--branch <nama>`.".to_string());
        }
        let chosen = ui.prompt("HEAD dalam kondisi detached. Masukkan nama branch target", Some("main"))?;
        if chosen.is_empty() {
            return Err("Nama branch tidak boleh kosong.".to_string());
        }
        return Ok(chosen);
    }
    Ok("main".to_string())
}

fn run_safety_gate(status: &RepoStatus, explicit_files: &[String], ui: &Ui) -> Result<(), String> {
    let candidates = status.candidate_paths(true, explicit_files);
    if candidates.is_empty() {
        ui.ok("Tidak ada file baru/berubah untuk dipindai.");
        return Ok(());
    }

    let report = safety::scan_paths(&status.root, &candidates);
    if report.is_clean() {
        ui.ok("Aman: tidak ditemukan file rahasia atau file terlalu besar.");
        return Ok(());
    }

    ui.warn("Ditemukan file yang berpotensi bermasalah sebelum staging:");
    for f in &report.findings {
        let tag = match f.kind {
            FindingKind::OversizedBlocker(_) => ui.paint("1;31", "[TERLALU BESAR]"),
            FindingKind::SensitiveFile => ui.paint("1;33", "[SENSITIF]"),
            FindingKind::LargeWarning(_) => ui.paint("33", "[BESAR]"),
            FindingKind::BuildArtifactDir => ui.paint("33", "[BUILD/DEPS]"),
        };
        println!("  {tag} {} — {}", f.path, f.reason);
    }

    if ui.is_auto_yes() {
        if report.has_blockers() {
            return Err("Dibatalkan karena ada file >= 100 MiB (batas GitHub). Tambahkan ke .gitignore atau pakai `--skip-safety`.".to_string());
        }
        return Err("Ditemukan file sensitif/build artifact. Tambahkan ke .gitignore atau jalankan ulang dengan `--skip-safety`.".to_string());
    }

    if ui.confirm_strict("Tambahkan semua file di atas ke .gitignore agar tidak ikut ter-push?", true)? {
        let entries = report.suggested_gitignore_entries();
        let added = safety::append_to_gitignore(&status.root, &entries)?;
        ui.ok(&format!("{added} entri ditambahkan ke .gitignore."));
        return Ok(());
    }

    if report.has_blockers() {
        return Err("Push dibatalkan: GitHub menolak file >= 100 MiB tanpa Git LFS.".to_string());
    }

    if ui.confirm_strict("Tetap lanjutkan staging file tersebut?", false)? {
        Ok(())
    } else {
        Err("Proses push dibatalkan oleh pengguna.".to_string())
    }
}

fn stage_and_commit(args: &PushArgs, status: &mut RepoStatus, ui: &Ui) -> Result<(), String> {
    if !args.no_add {
        if !args.files.is_empty() {
            git::stage_files(&status.root, &args.files)?;
            ui.ok(&format!("File dipilih di-stage ({})", args.files.join(", ")));
        } else if !status.unstaged.is_empty() || !status.untracked.is_empty() {
            git::stage_all(&status.root)?;
            ui.ok("Semua perubahan di-stage (`git add -A`)");
        }
        *status = git::status(&status.root)?;
    }

    if status.staged.is_empty() && !args.amend {
        ui.info("Tidak ada perubahan baru untuk di-commit; melanjutkan push commit yang ada.");
        return Ok(());
    }

    if args.amend && !status.has_commits {
        return Err(
            "Tidak dapat menggunakan `--amend` karena belum ada commit sebelumnya.".to_string(),
        );
    }

    let message = if let Some(m) = &args.message {
        m.clone()
    } else if args.auto_msg || args.global.yes {
        let suggested = git::suggest_commit_message(status);
        ui.info(&format!("Pesan commit otomatis: \"{suggested}\""));
        suggested
    } else {
        let suggested = git::suggest_commit_message(status);
        let input = ui.prompt("Pesan commit", Some(&suggested))?;
        if input.trim().is_empty() {
            return Err("Pesan commit tidak boleh kosong.".to_string());
        }
        input
    };

    if args.dry_run {
        ui.info(&format!("[dry-run] Akan membuat commit: \"{message}\""));
        return Ok(());
    }

    git::commit(&status.root, &message, args.amend)?;
    ui.ok(&format!("Commit dibuat: \"{message}\""));
    *status = git::status(&status.root)?;
    Ok(())
}

fn ensure_remote(
    args: &PushArgs,
    status: &RepoStatus,
    token: &mut Option<String>,
    ui: &Ui,
) -> Result<String, String> {
    if let Some(explicit_url) = &args.url {
        git::set_remote(&status.root, &args.remote, explicit_url)?;
        ui.ok(&format!(
            "Remote '{}' disetel ke {}",
            args.remote, explicit_url
        ));
        return Ok(explicit_url.clone());
    }

    if let Some(existing) = status.remote_url(&args.remote) {
        if !args.create && args.repo.is_none() {
            ui.ok(&format!("Menggunakan remote '{}': {existing}", args.remote));
            return Ok(existing.to_string());
        }
    }

    let should_create = args.create || args.private.is_some();

    if should_create {
        return create_and_link_remote(args, status, token, ui);
    }

    if let Some(slug) = &args.repo {
        let (owner, repo) = git::parse_github_repo_slug(slug).ok_or_else(|| {
            format!("Format `--repo` tidak valid: '{slug}'. Gunakan format `owner/repo` atau URL GitHub.")
        })?;
        let url = git::build_remote_url(&owner, &repo, args.ssh);
        git::set_remote(&status.root, &args.remote, &url)?;
        ui.ok(&format!("Remote '{}' disetel ke {url}", args.remote));
        return Ok(url);
    }

    if args.global.yes {
        return Err(format!(
            "Remote '{}' belum dikonfigurasi. Gunakan `--repo owner/repo`, `--url <URL>`, atau `--create`.",
            args.remote
        ));
    }

    println!();
    println!("Remote '{}' belum ada. Pilih cara menyiapkan remote GitHub:", args.remote);
    println!("  [1] Buat repositori baru otomatis di GitHub (membutuhkan PAT)");
    println!("  [2] Hubungkan ke repositori GitHub yang sudah ada (owner/repo atau URL)");
    let choice = ui.prompt("Pilihan", Some("1"))?;

    if choice.trim() == "1" {
        create_and_link_remote(args, status, token, ui)
    } else {
        let raw = ui.prompt("Masukkan repo (`owner/repo` atau URL GitHub)", None)?;
        let (owner, repo) = git::parse_github_repo_slug(&raw).ok_or_else(|| {
            format!("Format GitHub repo/URL tidak valid: '{raw}'")
        })?;
        let url = git::build_remote_url(&owner, &repo, args.ssh);
        git::set_remote(&status.root, &args.remote, &url)?;
        ui.ok(&format!("Remote '{}' disetel ke {url}", args.remote));
        Ok(url)
    }
}

fn create_and_link_remote(
    args: &PushArgs,
    status: &RepoStatus,
    token: &mut Option<String>,
    ui: &Ui,
) -> Result<String, String> {
    if token.is_none() {
        *token = resolve_token(args.token.as_deref(), ui, !args.global.yes)?;
    }
    let tok = token
        .clone()
        .ok_or_else(|| "GitHub Personal Access Token diperlukan untuk `--create`.".to_string())?;

    let client = GitHubClient::new(tok);
    ui.info("Memverifikasi token GitHub...");
    let user = client.get_authenticated_user()?;
    ui.ok(&format!("Login GitHub terdeteksi: {}", user.login));

    let raw_target = match &args.repo {
        Some(r) => r.clone(),
        None => {
            let def = default_repo_name(&status.root);
            if args.global.yes {
                def
            } else {
                ui.prompt("Nama repositori GitHub baru (atau org/nama)", Some(&def))?
            }
        }
    };

    let (org, repo_name) = parse_target_repo(&raw_target, &user.login)?;
    let owner_display = org.as_deref().unwrap_or(&user.login);

    let is_private = match args.private {
        Some(p) => p,
        None if args.global.yes => false,
        None => ui.confirm_strict("Jadikan repositori private?", false)?,
    };

    if args.dry_run {
        let preview_url = git::build_remote_url(owner_display, &repo_name, args.ssh);
        ui.info(&format!(
            "[dry-run] Akan membuat repo {owner_display}/{repo_name} ({}) dan set remote {}",
            if is_private { "private" } else { "public" },
            preview_url
        ));
        return Ok(preview_url);
    }

    let repo = if let Some(existing) = client.get_repo(owner_display, &repo_name)? {
        ui.info(&format!(
            "Repositori {} ({}) sudah ada di GitHub, langsung dihubungkan.",
            existing.full_name,
            if existing.private { "private" } else { "public" }
        ));
        existing
    } else {
        ui.info(&format!(
            "Membuat repositori {owner_display}/{repo_name} ({})...",
            if is_private { "private" } else { "public" }
        ));
        client.create_repo(&CreateRepoRequest {
            org,
            name: repo_name,
            description: args.description.clone(),
            private: is_private,
        })?
    };

    let url = if args.ssh {
        repo.ssh_url
    } else {
        repo.clone_url
    };
    git::set_remote(&status.root, &args.remote, &url)?;
    ui.ok(&format!("Remote '{}' diarahkan ke {url}", args.remote));
    Ok(url)
}

fn resolve_token(
    cli_token: Option<&str>,
    ui: &Ui,
    prompt_if_missing: bool,
) -> Result<Option<String>, String> {
    if let Some(t) = cli_token {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    for env_key in ["GITHUB_TOKEN", "GH_TOKEN"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed.to_string()));
            }
        }
    }
    if prompt_if_missing && !ui.is_auto_yes() {
        let input = ui.prompt_secret(
            "Masukkan GitHub Personal Access Token (PAT dengan scope `repo`)",
        )?;
        if !input.is_empty() {
            return Ok(Some(input));
        }
    }
    Ok(None)
}

fn parse_target_repo(raw: &str, current_login: &str) -> Result<(Option<String>, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Nama repositori tidak boleh kosong.".to_string());
    }
    if trimmed.contains('/') || trimmed.contains(':') {
        let (owner, name) = git::parse_github_repo_slug(trimmed).ok_or_else(|| {
            format!("Format nama repositori tidak valid: '{trimmed}'")
        })?;
        if owner.eq_ignore_ascii_case(current_login) {
            Ok((None, name))
        } else {
            Ok((Some(owner), name))
        }
    } else {
        Ok((None, trimmed.to_string()))
    }
}

fn default_repo_name(dir: &Path) -> String {
    let resolved = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    resolved
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.replace(' ', "-"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "my-repo".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_personal_and_org_repo_targets() {
        assert_eq!(
            parse_target_repo("my-app", "budi").unwrap(),
            (None, "my-app".to_string())
        );
        assert_eq!(
            parse_target_repo("Budi/my-app", "budi").unwrap(),
            (None, "my-app".to_string())
        );
        assert_eq!(
            parse_target_repo("my-org/my-app", "budi").unwrap(),
            (Some("my-org".to_string()), "my-app".to_string())
        );
    }
}

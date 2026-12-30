use std::path::PathBuf;

use crate::gitignore::TemplateKind;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Push(PushArgs),
    Status(StatusArgs),
    Init(InitArgs),
    Create(CreateArgs),
    Help,
    Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalArgs {
    pub dir: PathBuf,
    pub no_color: bool,
    pub yes: bool,
}

impl Default for GlobalArgs {
    fn default() -> Self {
        Self {
            dir: PathBuf::from("."),
            no_color: false,
            yes: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushArgs {
    pub global: GlobalArgs,
    pub message: Option<String>,
    pub auto_msg: bool,
    pub amend: bool,
    pub branch: Option<String>,
    pub remote: String,
    pub repo: Option<String>,
    pub url: Option<String>,
    pub ssh: bool,
    pub create: bool,
    pub private: Option<bool>,
    pub description: Option<String>,
    pub token: Option<String>,
    pub init: bool,
    pub template: Option<TemplateKind>,
    pub no_add: bool,
    pub files: Vec<String>,
    pub pull_rebase: bool,
    pub force_lease: bool,
    pub tags: bool,
    pub dry_run: bool,
    pub skip_safety: bool,
}

impl Default for PushArgs {
    fn default() -> Self {
        Self {
            global: GlobalArgs::default(),
            message: None,
            auto_msg: false,
            amend: false,
            branch: None,
            remote: "origin".to_string(),
            repo: None,
            url: None,
            ssh: false,
            create: false,
            private: None,
            description: None,
            token: None,
            init: false,
            template: None,
            no_add: false,
            files: Vec::new(),
            pull_rebase: false,
            force_lease: false,
            tags: false,
            dry_run: false,
            skip_safety: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusArgs {
    pub global: GlobalArgs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitArgs {
    pub global: GlobalArgs,
    pub branch: String,
    pub template: Option<TemplateKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateArgs {
    pub global: GlobalArgs,
    pub repo: Option<String>,
    pub private: bool,
    pub description: Option<String>,
    pub token: Option<String>,
    pub ssh: bool,
    pub remote: String,
    pub link: bool,
}

pub fn parse_args<I>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = String>,
{
    let raw: Vec<String> = args.into_iter().collect();
    if raw.is_empty() {
        return Ok(Command::Push(PushArgs::default()));
    }

    let mut pre_global = GlobalArgs::default();
    let mut idx = 0;
    while idx < raw.len() {
        if !try_parse_global(&raw, &mut idx, &mut pre_global)? {
            break;
        }
    }

    if idx >= raw.len() {
        return Ok(Command::Push(PushArgs {
            global: pre_global,
            ..PushArgs::default()
        }));
    }

    let first = raw[idx].as_str();
    let rest = &raw[idx + 1..];
    match first {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "-V" | "--version" | "version" => Ok(Command::Version),
        "status" => parse_status(rest, pre_global).map(Command::Status),
        "init" => parse_init(rest, pre_global).map(Command::Init),
        "create" => parse_create(rest, pre_global).map(Command::Create),
        "push" => parse_push(rest, pre_global).map(Command::Push),
        other if other.starts_with('-') => parse_push(&raw[idx..], pre_global).map(Command::Push),
        other => Err(format!(
            "Perintah tidak dikenal: '{other}'. Jalankan 'ghpush --help' untuk melihat bantuan."
        )),
    }
}

fn parse_status(args: &[String], mut global: GlobalArgs) -> Result<StatusArgs, String> {
    let mut idx = 0;
    while idx < args.len() {
        if try_parse_global(args, &mut idx, &mut global)? {
            continue;
        }
        match args[idx].as_str() {
            "-h" | "--help" => return Err("__HELP__".to_string()),
            other => return Err(format!("Opsi tidak dikenal untuk `status`: '{other}'")),
        }
    }
    Ok(StatusArgs { global })
}

fn parse_init(args: &[String], global: GlobalArgs) -> Result<InitArgs, String> {
    let mut out = InitArgs {
        global,
        branch: "main".to_string(),
        template: None,
    };
    let mut idx = 0;
    while idx < args.len() {
        if try_parse_global(args, &mut idx, &mut out.global)? {
            continue;
        }
        match args[idx].as_str() {
            "-h" | "--help" => return Err("__HELP__".to_string()),
            "-b" | "--branch" => {
                out.branch = take_value(args, &mut idx, "--branch")?;
            }
            "-t" | "--template" => {
                let raw = take_value(args, &mut idx, "--template")?;
                out.template = TemplateKind::parse(&raw)?;
            }
            other => return Err(format!("Opsi tidak dikenal untuk `init`: '{other}'")),
        }
        idx += 1;
    }
    Ok(out)
}

fn parse_create(args: &[String], global: GlobalArgs) -> Result<CreateArgs, String> {
    let mut out = CreateArgs {
        global,
        repo: None,
        private: false,
        description: None,
        token: None,
        ssh: false,
        remote: "origin".to_string(),
        link: true,
    };
    let mut idx = 0;
    while idx < args.len() {
        if try_parse_global(args, &mut idx, &mut out.global)? {
            continue;
        }
        match args[idx].as_str() {
            "-h" | "--help" => return Err("__HELP__".to_string()),
            "--repo" => out.repo = Some(take_value(args, &mut idx, "--repo")?),
            "--private" => out.private = true,
            "--public" => out.private = false,
            "-d" | "--description" => {
                out.description = Some(take_value(args, &mut idx, "--description")?)
            }
            "--token" => out.token = Some(take_value(args, &mut idx, "--token")?),
            "--ssh" => out.ssh = true,
            "-r" | "--remote" => out.remote = take_value(args, &mut idx, "--remote")?,
            "--no-link" => out.link = false,
            other if !other.starts_with('-') && out.repo.is_none() => {
                out.repo = Some(other.to_string());
            }
            other => return Err(format!("Opsi tidak dikenal untuk `create`: '{other}'")),
        }
        idx += 1;
    }
    Ok(out)
}

fn parse_push(args: &[String], global: GlobalArgs) -> Result<PushArgs, String> {
    let mut out = PushArgs {
        global,
        ..PushArgs::default()
    };
    let mut idx = 0;
    while idx < args.len() {
        if try_parse_global(args, &mut idx, &mut out.global)? {
            continue;
        }
        match args[idx].as_str() {
            "-h" | "--help" => return Err("__HELP__".to_string()),
            "-m" | "--message" => out.message = Some(take_value(args, &mut idx, "--message")?),
            "--auto-msg" => out.auto_msg = true,
            "--amend" => out.amend = true,
            "-b" | "--branch" => out.branch = Some(take_value(args, &mut idx, "--branch")?),
            "-r" | "--remote" => out.remote = take_value(args, &mut idx, "--remote")?,
            "--repo" => out.repo = Some(take_value(args, &mut idx, "--repo")?),
            "--url" => out.url = Some(take_value(args, &mut idx, "--url")?),
            "--ssh" => out.ssh = true,
            "--create" => out.create = true,
            "--private" => out.private = Some(true),
            "--public" => out.private = Some(false),
            "-d" | "--description" => {
                out.description = Some(take_value(args, &mut idx, "--description")?)
            }
            "--token" => out.token = Some(take_value(args, &mut idx, "--token")?),
            "--init" => out.init = true,
            "-t" | "--template" => {
                let raw = take_value(args, &mut idx, "--template")?;
                out.template = TemplateKind::parse(&raw)?;
            }
            "--no-add" => out.no_add = true,
            "--file" => out.files.push(take_value(args, &mut idx, "--file")?),
            "--files" => {
                let list = take_value(args, &mut idx, "--files")?;
                for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    out.files.push(item.to_string());
                }
            }
            "--pull" => out.pull_rebase = true,
            "--force-lease" => out.force_lease = true,
            "--tags" => out.tags = true,
            "--dry-run" => out.dry_run = true,
            "--skip-safety" => out.skip_safety = true,
            other => return Err(format!("Opsi tidak dikenal: '{other}'. Jalankan `ghpush --help`")),
        }
        idx += 1;
    }
    Ok(out)
}

fn try_parse_global(
    args: &[String],
    idx: &mut usize,
    global: &mut GlobalArgs,
) -> Result<bool, String> {
    match args[*idx].as_str() {
        "-C" | "--dir" => {
            let val = take_value(args, idx, "--dir")?;
            global.dir = PathBuf::from(val);
            *idx += 1;
            Ok(true)
        }
        "--no-color" => {
            global.no_color = true;
            *idx += 1;
            Ok(true)
        }
        "-y" | "--yes" => {
            global.yes = true;
            *idx += 1;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn take_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("Flag '{flag}' membutuhkan nilai."))
}

pub fn help_text() -> String {
    format!(
        "\
ghpush v{VERSION} - Tools CLI Rust untuk init, scan keamanan, commit, dan push repo ke GitHub

PENGGUNAAN:
  ghpush [OPSI]                  Jalankan workflow push (default)
  ghpush push [OPSI]             Stage, commit, siapkan remote, dan push ke GitHub
  ghpush status [OPSI]           Cek status Git & scan file sensitif/besar tanpa mengubah repo
  ghpush init [OPSI]             Inisialisasi repo Git baru + buat .gitignore otomatis
  ghpush create <REPO> [OPSI]    Buat repositori baru di GitHub melalui REST API

OPSI UMUM:
  -C, --dir <PATH>               Direktori target (default: direktori saat ini)
  -y, --yes                      Otomatis konfirmasi langkah standar (non-interaktif)
      --no-color                 Matikan warna ANSI di terminal
  -h, --help                     Tampilkan bantuan ini
  -V, --version                  Tampilkan versi

OPSI PUSH:
  -m, --message <PESAN>          Pesan commit
      --auto-msg                 Buat pesan commit otomatis dari file yang berubah
      --amend                    Ubah commit terakhir (--amend)
  -b, --branch <NAMA>            Target branch (default: branch aktif atau 'main')
  -r, --remote <NAMA>            Nama remote Git (default: 'origin')
      --repo <OWNER/REPO>        Hubungkan ke repo GitHub (contoh: budi/my-app)
      --url <URL>                URL remote GitHub eksplisit (HTTPS/SSH)
      --ssh                      Gunakan URL SSH (git@github.com:...)
      --create                   Buat repositori baru di GitHub jika remote belum ada
      --private / --public       Visibilitas repo saat memakai --create
  -d, --description <TEKS>       Deskripsi repo saat memakai --create
      --token <PAT>              GitHub Personal Access Token (atau env GITHUB_TOKEN / GH_TOKEN)
      --init                     Otomatis `git init` jika folder belum menjadi repo Git
  -t, --template <JENIS>         Template .gitignore (auto|rust|node|python|go|general)
      --no-add                   Jangan jalankan `git add`; hanya commit staged / push
      --file <PATH>              Stage file tertentu (bisa diulang)
      --files <F1,F2>            Stage daftar file dipisah koma
      --pull                     Jalankan `git pull --rebase` jika remote lebih baru
      --force-lease              Push dengan `--force-with-lease`
      --tags                     Ikut push semua Git tags
      --dry-run                  Simulasi push tanpa mengirim perubahan ke GitHub
      --skip-safety              Lewati pemeriksaan file sensitif/berukuran besar

CONTOH:
  ghpush                                        Mode interaktif lengkap
  ghpush -m \"feat: tambah fitur login\"          Stage semua, commit, dan push
  ghpush --init --create --private -m \"init\"    Init repo + buat repo private + push
  ghpush --repo user/app --auto-msg -y          Hubungkan ke repo + pesan otomatis + push
  ghpush create my-new-project --private        Buat repo private di GitHub & link origin
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_default_and_push_flags() {
        let cmd = parse_args(vec_s(&[
            "-m",
            "feat: init",
            "--create",
            "--private",
            "--files",
            "src/main.rs,Cargo.toml",
            "-y",
        ]))
        .unwrap();

        match cmd {
            Command::Push(p) => {
                assert_eq!(p.message.as_deref(), Some("feat: init"));
                assert!(p.create);
                assert_eq!(p.private, Some(true));
                assert_eq!(p.files, vec!["src/main.rs", "Cargo.toml"]);
                assert!(p.global.yes);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_create_subcommand() {
        let cmd = parse_args(vec_s(&[
            "create",
            "budi/alat-rust",
            "--private",
            "-d",
            "CLI tool",
        ]))
        .unwrap();

        match cmd {
            Command::Create(c) => {
                assert_eq!(c.repo.as_deref(), Some("budi/alat-rust"));
                assert!(c.private);
                assert_eq!(c.description.as_deref(), Some("CLI tool"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
}

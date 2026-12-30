# ghpush

**ghpush** adalah CLI tool berbasis **Rust** (zero external dependencies) yang dirancang untuk mempercepat dan mengamankan proses deploy/push proyek lokal ke **GitHub**. Dalam satu perintah, `ghpush` membantu inisialisasi repo Git, membuat `.gitignore` otomatis, memindai file sensitif atau berukuran besar sebelum staging, membuat commit, menyiapkan remote (termasuk membuat repo baru via GitHub REST API), hingga melakukan push ke GitHub.

## Deskripsi Project

Project ini dibuat untuk menghilangkan langkah berulang saat mengunggah folder kode ke GitHub (`git init`, `git add`, `git commit`, `git remote add`, `git push`) sekaligus mencegah kebocoran file sensitif seperti `.env`, private key, atau folder dependensi besar (`node_modules/`, `target/`) ikut ter-push ke repositori. Karena ditulis murni dengan Rust standard library (`std`), binary `ghpush` ringan, cepat dikompilasi, dan dapat dijalankan langsung di Windows, Linux, maupun macOS.

## Fitur Utama

- **One-Command Push**: Menggabungkan `git init`, pembuatan `.gitignore`, scan keamanan, `git add`, `git commit`, setup remote, dan `git push` dalam satu alur.
- **Safety Scanner Sebelum Staging**: Mendeteksi file sensitif (`.env`, `*.pem`, `*.key`, `id_rsa`, `credentials.json`, dll.), folder dependensi yang lupa di-ignore (`node_modules/`, `target/`, `.venv/`), serta file berukuran besar (`>= 50 MiB` peringatan, `>= 100 MiB` blokir batas GitHub) dan menawarkan menambahkannya ke `.gitignore`.
- **Auto-Create Repo GitHub**: Dapat membuat repositori GitHub baru (`public` / `private`, personal maupun organisasi) langsung lewat GitHub REST API menggunakan `GITHUB_TOKEN` / `GH_TOKEN` / `--token`.
- **Penanganan Token Aman**: Token tidak pernah disimpan ke `.git/config` atau URL remote. Header otorisasi dikirim sementara ke proses `git` melalui `GIT_CONFIG_COUNT` dan ke `curl` melalui stdin (`--config -`).
- **Auto-Rebase Saat Non-Fast-Forward**: Mendukung `--pull` (atau konfirmasi interaktif) untuk `git pull --rebase` otomatis saat remote memiliki commit lebih baru.
- **Template `.gitignore` Otomatis**: Mendeteksi proyek Rust, Node.js, Python, dan Go secara otomatis.

## Prasyarat & Setup Awal

- **Rust & Cargo** (untuk kompilasi / `cargo run`)
- **Git** terpasang di `PATH`
- **curl** (bawaan Windows 10/11, macOS, dan Linux) jika memakai fitur buat repo otomatis (`--create` / `create`)

Jika Anda baru pertama kali menggunakan Git di perangkat ini, atur identitas Git terlebih dahulu (ganti dengan nama dan email Anda):

```powershell
git config --global user.name "Nama Anda"
git config --global user.email "email-anda@example.com"
```

Saat melakukan push pertama kali ke GitHub via HTTPS, Git Credential Manager akan meminta login (melalui browser atau Personal Access Token). Pastikan Anda login dengan akun yang memiliki akses ke repositori tujuan.

## Build & Instalasi

```powershell
# Jalankan unit test & integration test
cargo test

# Build versi release yang teroptimasi
cargo build --release

# (Opsional) Install global ke PATH Cargo (~/.cargo/bin) agar bisa dipanggil dari mana saja
cargo install --path .
```

Binary hasil build release berada di `target/release/ghpush.exe` (Windows) atau `target/release/ghpush` (Linux/macOS).

## Cara Menjalankan

### 1. Menggunakan `cargo run` (langsung dari folder project ini)
Gunakan `--` untuk meneruskan argumen ke `ghpush`:

```powershell
# Lihat bantuan / daftar opsi
cargo run -- --help

# Cek status repo di folder target
cargo run -- status -C "C:\path\ke\folder-proyek"

# Push repo di folder target (mode interaktif)
cargo run -- -C "C:\path\ke\folder-proyek"

# Init + buat repo private di GitHub + push langsung
$env:GITHUB_TOKEN = "ghp_***"
cargo run -- -C "C:\path\ke\folder-proyek" --init --create --private -m "chore: initial commit"
```

### 2. Menjalankan Binary `.exe` Hasil Build Release
```powershell
.\target\release\ghpush.exe --help
.\target\release\ghpush.exe -C "C:\path\ke\folder-proyek" -m "feat: update"
```

### 3. Menggunakan Perintah Global `ghpush` (Setelah `cargo install --path .`)
Masuk (`cd`) ke folder proyek mana saja lalu jalankan:
```powershell
ghpush                 # mode interaktif
ghpush -m "update"     # stage semua, commit, dan push
ghpush status          # cek status & scan keamanan file
```

## Contoh Penggunaan Lainnya

### Push Cepat dalam Satu Baris
```powershell
ghpush -m "feat: tambah halaman dashboard"
```

### Proyek Baru: Init + Buat Repo Private di GitHub + Push
```powershell
$env:GITHUB_TOKEN = "ghp_***"
ghpush --init --create --private -d "Deskripsi project baru" -m "chore: initial commit"
```

### Hubungkan ke Repo yang Sudah Ada & Pesan Otomatis
```powershell
ghpush --repo username/nama-repo --auto-msg -y
```

### Cek Status & Scan Keamanan Tanpa Mengubah Apapun
```powershell
ghpush status
```

### Hanya Inisialisasi Git & `.gitignore`
```powershell
ghpush init --branch main --template rust
```

### Buat Repo di GitHub Saja
```powershell
ghpush create username/proyek-baru --private --description "Repo dibuat dari CLI Rust"
```

## Contoh Alur Interaktif (Ringkasan Output)

```text
=== ghpush - GitHub Repository Push ===
[1/5] Memeriksa repositori lokal
[2/5] Memeriksa keamanan & ukuran file
[OK] Aman: tidak ditemukan file rahasia atau file terlalu besar.
[3/5] Staging & Commit perubahan
Pesan commit [chore: initial commit]:
[OK] Commit dibuat: "chore: initial commit"
[4/5] Menyiapkan remote GitHub
Remote 'origin' belum ada. Pilih cara menyiapkan remote GitHub:
  [1] Buat repositori baru otomatis di GitHub (membutuhkan PAT)
  [2] Hubungkan ke repositori GitHub yang sudah ada (owner/repo atau URL)
Pilihan [1]: 2
Masukkan repo (`owner/repo` atau URL GitHub): https://github.com/username/nama-repo
[OK] Remote 'origin' disetel ke https://github.com/username/nama-repo.git
[5/5] Push branch 'main' ke 'origin'
[OK] Push ke GitHub berhasil!
```

## Daftar Opsi Penting

- `-C, --dir <PATH>`: Jalankan pada direktori tertentu.
- `-m, --message <PESAN>`: Pesan commit.
- `--auto-msg`: Generate pesan commit otomatis dari daftar file yang berubah.
- `-b, --branch <NAMA>`: Tentukan branch target.
- `--repo <OWNER/REPO>` / `--url <URL>`: Tentukan remote GitHub.
- `--ssh`: Gunakan URL SSH (`git@github.com:...`).
- `--create`, `--private`, `--public`: Buat repo baru di GitHub jika remote belum ada.
- `--pull`: Otomatis `git pull --rebase` bila push ditolak karena non-fast-forward.
- `--force-lease`: Push menggunakan `--force-with-lease`.
- `--dry-run`: Simulasi proses tanpa commit atau mengirim data ke GitHub.
- `--skip-safety`: Lewati scanner file sensitif/besar.

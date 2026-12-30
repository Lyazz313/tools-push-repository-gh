use std::io::{self, BufRead, IsTerminal, Write};

#[derive(Debug, Clone)]
pub struct Ui {
    color: bool,
    auto_yes: bool,
}

impl Ui {
    pub fn new(no_color: bool, auto_yes: bool) -> Self {
        let no_color_env = std::env::var_os("NO_COLOR").is_some();
        let is_tty = io::stdout().is_terminal();
        let vt_ready = if !no_color && !no_color_env && is_tty {
            enable_vt_output()
        } else {
            false
        };
        Self {
            color: vt_ready,
            auto_yes,
        }
    }

    pub fn is_auto_yes(&self) -> bool {
        self.auto_yes
    }

    pub fn header(&self, title: &str) {
        println!();
        println!("{}", self.paint("1;36", &format!("=== {title} ===")));
    }

    pub fn step(&self, current: usize, total: usize, text: &str) {
        let prefix = self.paint("1;34", &format!("[{current}/{total}]"));
        println!("{prefix} {}", self.paint("1", text));
    }

    pub fn ok(&self, text: &str) {
        let icon = self.paint("1;32", "[OK]");
        println!("{icon} {text}");
    }

    pub fn info(&self, text: &str) {
        let icon = self.paint("36", "[INFO]");
        println!("{icon} {text}");
    }

    pub fn warn(&self, text: &str) {
        let icon = self.paint("1;33", "[PERINGATAN]");
        eprintln!("{icon} {text}");
    }

    pub fn err(&self, text: &str) {
        let icon = self.paint("1;31", "[ERROR]");
        eprintln!("{icon} {text}");
    }

    pub fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }

    pub fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }

    pub fn green(&self, text: &str) -> String {
        self.paint("32", text)
    }

    pub fn yellow(&self, text: &str) -> String {
        self.paint("33", text)
    }

    pub fn cyan(&self, text: &str) -> String {
        self.paint("36", text)
    }

    pub fn paint(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn prompt(&self, label: &str, default: Option<&str>) -> Result<String, String> {
        let mut stdout = io::stdout();
        match default {
            Some(def) if !def.is_empty() => {
                write!(stdout, "{} [{}]: ", self.paint("1", label), def)
                    .map_err(|e| format!("Gagal menulis prompt: {e}"))?;
            }
            _ => {
                write!(stdout, "{}: ", self.paint("1", label))
                    .map_err(|e| format!("Gagal menulis prompt: {e}"))?;
            }
        }
        stdout
            .flush()
            .map_err(|e| format!("Gagal flush stdout: {e}"))?;

        let mut line = String::new();
        io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|e| format!("Gagal membaca input: {e}"))?;
        let trimmed = line.trim().to_string();
        if trimmed.is_empty() {
            Ok(default.unwrap_or("").to_string())
        } else {
            Ok(trimmed)
        }
    }

    pub fn prompt_secret(&self, label: &str) -> Result<String, String> {
        let mut stdout = io::stdout();
        write!(stdout, "{}: ", self.paint("1", label))
            .map_err(|e| format!("Gagal menulis prompt: {e}"))?;
        stdout
            .flush()
            .map_err(|e| format!("Gagal flush stdout: {e}"))?;

        let _guard = EchoGuard::disable();
        let mut line = String::new();
        let res = io::stdin().lock().read_line(&mut line);
        drop(_guard);
        println!();
        res.map_err(|e| format!("Gagal membaca input rahasia: {e}"))?;
        Ok(line.trim().to_string())
    }

    /// Konfirmasi yang mengikuti flag `-y/--yes` untuk langkah normal.
    pub fn confirm_auto(&self, question: &str, default_yes: bool) -> Result<bool, String> {
        if self.auto_yes {
            return Ok(default_yes);
        }
        self.confirm_strict(question, default_yes)
    }

    /// Konfirmasi interaktif yang tidak dilewati oleh `--yes` untuk aksi berisiko.
    pub fn confirm_strict(&self, question: &str, default_yes: bool) -> Result<bool, String> {
        let hint = if default_yes { "Y/n" } else { "y/N" };
        let mut stdout = io::stdout();
        write!(stdout, "{} [{}]: ", self.paint("1", question), hint)
            .map_err(|e| format!("Gagal menulis prompt: {e}"))?;
        stdout
            .flush()
            .map_err(|e| format!("Gagal flush stdout: {e}"))?;

        let mut line = String::new();
        io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|e| format!("Gagal membaca input: {e}"))?;
        let ans = line.trim().to_lowercase();
        if ans.is_empty() {
            return Ok(default_yes);
        }
        Ok(matches!(ans.as_str(), "y" | "yes" | "ya"))
    }
}

#[cfg(windows)]
mod win_console {
    use core::ffi::c_void;

    const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
    const ENABLE_ECHO_INPUT: u32 = 0x0004;

    extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
        fn GetConsoleMode(h_console_handle: *mut c_void, lp_mode: *mut u32) -> i32;
        fn SetConsoleMode(h_console_handle: *mut c_void, dw_mode: u32) -> i32;
    }

    fn is_valid(handle: *mut c_void) -> bool {
        !handle.is_null() && handle != (-1isize as *mut c_void)
    }

    pub fn enable_vt_output() -> bool {
        unsafe {
            let handle = GetStdHandle(STD_OUTPUT_HANDLE);
            if !is_valid(handle) {
                return false;
            }
            let mut mode = 0u32;
            if GetConsoleMode(handle, &mut mode) == 0 {
                return false;
            }
            if (mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0 {
                return true;
            }
            SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
        }
    }

    pub struct EchoGuard {
        handle: *mut c_void,
        prev_mode: Option<u32>,
    }

    impl EchoGuard {
        pub fn disable() -> Self {
            unsafe {
                let handle = GetStdHandle(STD_INPUT_HANDLE);
                if !is_valid(handle) {
                    return Self {
                        handle,
                        prev_mode: None,
                    };
                }
                let mut mode = 0u32;
                if GetConsoleMode(handle, &mut mode) == 0 {
                    return Self {
                        handle,
                        prev_mode: None,
                    };
                }
                if SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) != 0 {
                    Self {
                        handle,
                        prev_mode: Some(mode),
                    }
                } else {
                    Self {
                        handle,
                        prev_mode: None,
                    }
                }
            }
        }
    }

    impl Drop for EchoGuard {
        fn drop(&mut self) {
            if let Some(prev) = self.prev_mode {
                unsafe {
                    let _ = SetConsoleMode(self.handle, prev);
                }
            }
        }
    }
}

#[cfg(windows)]
use win_console::{enable_vt_output, EchoGuard};

#[cfg(not(windows))]
fn enable_vt_output() -> bool {
    true
}

#[cfg(not(windows))]
struct EchoGuard {
    active: bool,
}

#[cfg(not(windows))]
impl EchoGuard {
    fn disable() -> Self {
        let active = if io::stdin().is_terminal() {
            std::process::Command::new("stty")
                .arg("-echo")
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        } else {
            false
        };
        Self { active }
    }
}

#[cfg(not(windows))]
impl Drop for EchoGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = std::process::Command::new("stty").arg("echo").status();
        }
    }
}

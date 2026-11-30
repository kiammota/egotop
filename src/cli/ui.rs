use crate::packages::PublishProgress;
use std::io::IsTerminal;

/// Reusable CLI presentation helper inspired by npm/pip with automatic color detection
/// and clean plain-text fallback when stdout is not a TTY or `NO_COLOR` is set.
#[derive(Debug, Clone, Copy)]
pub struct CliLogger {
    color: bool,
}

impl Default for CliLogger {
    fn default() -> Self {
        Self::detect()
    }
}

impl CliLogger {
    pub fn detect() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some();
        let is_tty = std::io::stdout().is_terminal();
        Self {
            color: is_tty && !no_color,
        }
    }

    pub fn plain() -> Self {
        Self { color: false }
    }

    pub fn header(&self, title: &str) {
        if self.color {
            println!("\n  \x1b[1;36m{title}\x1b[0m\n");
        } else {
            println!("\n  {title}\n");
        }
    }

    pub fn subtitle(&self, text: &str) {
        if self.color {
            println!("  \x1b[1m{text}\x1b[0m\n");
        } else {
            println!("  {text}\n");
        }
    }

    pub fn step_ok(&self, msg: &str) {
        if self.color {
            println!("  \x1b[32m✔\x1b[0m {msg}");
        } else {
            println!("  [OK] {msg}");
        }
    }

    pub fn step_warn(&self, msg: &str) {
        if self.color {
            println!("  \x1b[33m!\x1b[0m {msg}");
        } else {
            println!("  [WARN] {msg}");
        }
    }

    pub fn step_err(&self, msg: &str) {
        if self.color {
            eprintln!("  \x1b[31m✖\x1b[0m {msg}");
        } else {
            eprintln!("  [FAIL] {msg}");
        }
    }

    pub fn success(&self, msg: &str) {
        if self.color {
            println!("\n  \x1b[1;32m{msg}\x1b[0m\n");
        } else {
            println!("\n  {msg}\n");
        }
    }

    pub fn kv(&self, label: &str, value: &str) {
        if self.color {
            println!("  \x1b[2m{label:<10}\x1b[0m {value}");
        } else {
            println!("  {label:<10} {value}");
        }
    }

    pub fn note(&self, msg: &str) {
        if self.color {
            println!("  \x1b[2m{msg}\x1b[0m");
        } else {
            println!("  {msg}");
        }
    }

    pub fn format_size(bytes: u64) -> String {
        if bytes < 1024 {
            format!("{bytes} B")
        } else if bytes < 1024 * 1024 {
            format!("{} KB", (bytes as f64 / 1024.0).ceil() as u64)
        } else {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        }
    }
}

impl PublishProgress for CliLogger {
    fn on_step(&mut self, message: &str) {
        self.step_ok(message);
    }
}

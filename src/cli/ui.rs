use crate::cli::parser::{CliColorWhen, detect_color_enabled_from_env};
use crate::packages::PublishProgress;
use std::io::{self, Write};

/// Writes text to stdout, treating `BrokenPipe` (EPIPE) cleanly without panicking or error messages.
/// Returns `Ok(false)` if stdout was closed (`EPIPE`), `Ok(true)` otherwise.
pub fn write_stdout(text: &str) -> io::Result<bool> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(err) => Err(err),
    }
}

/// Writes a line to stdout, treating `BrokenPipe` (EPIPE) cleanly without panicking or error messages.
pub fn writeln_stdout(line: &str) -> io::Result<bool> {
    let mut out = io::stdout().lock();
    match out
        .write_all(line.as_bytes())
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.flush())
    {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(err) => Err(err),
    }
}

/// Writes a line to stderr, ignoring `BrokenPipe`.
pub fn writeln_stderr(line: &str) {
    let mut err_out = io::stderr().lock();
    let _ = err_out
        .write_all(line.as_bytes())
        .and_then(|()| err_out.write_all(b"\n"))
        .and_then(|()| err_out.flush());
}

/// Reusable CLI presentation helper respecting `--color` > `NO_COLOR` > `TERM=dumb` > TTY
/// precedence, routing progress/warnings/errors strictly to stderr and respecting `--quiet`.
#[derive(Debug, Clone, Copy)]
pub struct CliLogger {
    color: bool,
    quiet: bool,
}

impl Default for CliLogger {
    fn default() -> Self {
        Self::detect()
    }
}

impl CliLogger {
    pub fn detect() -> Self {
        Self::from_policy(CliColorWhen::Auto, false)
    }

    pub fn from_policy(color_when: CliColorWhen, quiet: bool) -> Self {
        Self {
            color: detect_color_enabled_from_env(color_when),
            quiet,
        }
    }

    pub fn plain() -> Self {
        Self {
            color: false,
            quiet: false,
        }
    }

    pub fn color_enabled(&self) -> bool {
        self.color
    }

    pub fn is_quiet(&self) -> bool {
        self.quiet
    }

    pub fn header(&self, title: &str) {
        if self.quiet {
            return;
        }
        if self.color {
            writeln_stderr(&format!("\n  \x1b[1;36m{title}\x1b[0m\n"));
        } else {
            writeln_stderr(&format!("\n  {title}\n"));
        }
    }

    pub fn subtitle(&self, text: &str) {
        if self.quiet {
            return;
        }
        if self.color {
            writeln_stderr(&format!("  \x1b[1m{text}\x1b[0m\n"));
        } else {
            writeln_stderr(&format!("  {text}\n"));
        }
    }

    pub fn step_ok(&self, msg: &str) {
        if self.quiet {
            return;
        }
        if self.color {
            writeln_stderr(&format!("  \x1b[32m✔\x1b[0m {msg}"));
        } else {
            writeln_stderr(&format!("  [OK] {msg}"));
        }
    }

    pub fn step_warn(&self, msg: &str) {
        if self.color {
            writeln_stderr(&format!("  \x1b[33m!\x1b[0m {msg}"));
        } else {
            writeln_stderr(&format!("  [WARN] {msg}"));
        }
    }

    pub fn step_err(&self, msg: &str) {
        self.error(msg);
    }

    /// Prints an execution error on stderr in the standard `egotop: <message>` format.
    /// Errors are never suppressed by `--quiet`.
    pub fn error(&self, msg: &str) {
        let trimmed = msg.strip_prefix("egotop: ").unwrap_or(msg);
        if self.color {
            writeln_stderr(&format!("\x1b[31megotop: {trimmed}\x1b[0m"));
        } else {
            writeln_stderr(&format!("egotop: {trimmed}"));
        }
    }

    pub fn success(&self, msg: &str) {
        if self.quiet {
            return;
        }
        if self.color {
            writeln_stderr(&format!("\n  \x1b[1;32m{msg}\x1b[0m\n"));
        } else {
            writeln_stderr(&format!("\n  {msg}\n"));
        }
    }

    pub fn kv(&self, label: &str, value: &str) {
        if self.quiet {
            return;
        }
        if self.color {
            writeln_stderr(&format!("  \x1b[2m{label:<10}\x1b[0m {value}"));
        } else {
            writeln_stderr(&format!("  {label:<10} {value}"));
        }
    }

    pub fn note(&self, msg: &str) {
        if self.quiet {
            return;
        }
        if self.color {
            writeln_stderr(&format!("  \x1b[2m{msg}\x1b[0m"));
        } else {
            writeln_stderr(&format!("  {msg}"));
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

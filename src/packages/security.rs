use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityCategory {
    CommandExecution,
    NetworkAndSsh,
    FilesystemAndCredentials,
    SandboxEscape,
    BinaryOrForbiddenFile,
}

impl SecurityCategory {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CommandExecution => "command-execution",
            Self::NetworkAndSsh => "network-or-ssh",
            Self::FilesystemAndCredentials => "filesystem-or-credentials",
            Self::SandboxEscape => "sandbox-escape",
            Self::BinaryOrForbiddenFile => "forbidden-file-or-binary",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityViolation {
    pub file: String,
    pub line: Option<usize>,
    pub category: SecurityCategory,
    pub rule: String,
    pub detail: String,
}

impl std::fmt::Display for SecurityViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            Some(line) => write!(
                f,
                "[{}] {}:{} ({}): {}",
                self.category.label(),
                self.file,
                line,
                self.rule,
                self.detail
            ),
            None => write!(
                f,
                "[{}] {} ({}): {}",
                self.category.label(),
                self.file,
                self.rule,
                self.detail
            ),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SecurityAuditReport {
    pub files_scanned: usize,
    pub violations: Vec<SecurityViolation>,
}

impl SecurityAuditReport {
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }

    pub fn into_result(self) -> Result<usize, String> {
        if self.violations.is_empty() {
            Ok(self.files_scanned)
        } else {
            let summary = self
                .violations
                .iter()
                .take(8)
                .map(|v| format!("  - {v}"))
                .collect::<Vec<_>>()
                .join("\n");
            Err(format!(
                "Security audit rejected configuration ({} violation(s)):\n{summary}",
                self.violations.len()
            ))
        }
    }
}

const ALLOWED_EXTENSIONS: &[&str] = &["lua", "toml", "flf", "txt"];

const FORBIDDEN_EXTENSIONS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "ksh", "py", "pl", "rb", "js", "ts", "so", "dll", "dylib", "exe",
    "bat", "cmd", "ps1", "bin", "elf", "jar", "class", "wasm",
];

/// Audits raw bytes and source text of a single Lua file for malicious patterns:
/// shell/command execution, network/internet/SSH exfiltration, arbitrary filesystem/credential
/// reads, sandbox escapes, FFI, dynamic code loading, and embedded Lua bytecode.
pub fn audit_lua_bytes(rel_path: &str, bytes: &[u8]) -> Vec<SecurityViolation> {
    let mut violations = Vec::new();

    // 1. Reject compiled Lua bytecode (\x1bLua) or ELF/PE binaries masquerading as .lua
    if bytes.starts_with(b"\x1bLua") || bytes.windows(4).any(|w| w == b"\x1bLua") {
        violations.push(SecurityViolation {
            file: rel_path.to_string(),
            line: None,
            category: SecurityCategory::SandboxEscape,
            rule: "compiled-lua-bytecode".into(),
            detail: "Compiled Lua bytecode is forbidden in configuration packages".into(),
        });
    }
    if bytes.starts_with(b"\x7fELF") || bytes.starts_with(b"MZ") || bytes.starts_with(b"#!") {
        violations.push(SecurityViolation {
            file: rel_path.to_string(),
            line: None,
            category: SecurityCategory::BinaryOrForbiddenFile,
            rule: "executable-payload".into(),
            detail: "Executable binary or shebang script is forbidden inside a .lua file".into(),
        });
    }

    let Ok(source) = std::str::from_utf8(bytes) else {
        violations.push(SecurityViolation {
            file: rel_path.to_string(),
            line: None,
            category: SecurityCategory::BinaryOrForbiddenFile,
            rule: "non-utf8-lua".into(),
            detail: "Lua files must be valid UTF-8 plain text".into(),
        });
        return violations;
    };

    let rules: &[(&str, SecurityCategory, &str)] = &[
        // Command execution & process spawning
        ("os.execute", SecurityCategory::CommandExecution, "Shell command execution is forbidden"),
        ("io.popen", SecurityCategory::CommandExecution, "Subprocess piping via io.popen is forbidden"),
        ("os.remove", SecurityCategory::CommandExecution, "Deleting files via os.remove is forbidden"),
        ("os.rename", SecurityCategory::CommandExecution, "Renaming files via os.rename is forbidden"),
        ("os.tmpname", SecurityCategory::CommandExecution, "Temp file creation via os.tmpname is forbidden"),
        ("os.exit", SecurityCategory::CommandExecution, "Terminating the host process via os.exit is forbidden"),
        ("os.getenv", SecurityCategory::FilesystemAndCredentials, "Reading environment variables/secrets via os.getenv is forbidden"),
        ("/bin/sh", SecurityCategory::CommandExecution, "Direct shell path reference is forbidden"),
        ("/bin/bash", SecurityCategory::CommandExecution, "Direct shell path reference is forbidden"),
        ("powershell", SecurityCategory::CommandExecution, "PowerShell invocation is forbidden"),
        ("cmd.exe", SecurityCategory::CommandExecution, "Windows shell invocation is forbidden"),
        // Network, internet, SSH & exfiltration
        ("http://", SecurityCategory::NetworkAndSsh, "Outbound HTTP URLs are forbidden in config code"),
        ("https://", SecurityCategory::NetworkAndSsh, "Outbound HTTPS URLs are forbidden in config code"),
        ("ftp://", SecurityCategory::NetworkAndSsh, "FTP URLs are forbidden"),
        ("ws://", SecurityCategory::NetworkAndSsh, "WebSocket URLs are forbidden"),
        ("wss://", SecurityCategory::NetworkAndSsh, "WebSocket URLs are forbidden"),
        ("socket", SecurityCategory::NetworkAndSsh, "Network socket access is forbidden"),
        ("curl ", SecurityCategory::NetworkAndSsh, "Network transfer tool 'curl' is forbidden"),
        ("wget ", SecurityCategory::NetworkAndSsh, "Network transfer tool 'wget' is forbidden"),
        ("netcat", SecurityCategory::NetworkAndSsh, "Network tool 'netcat' is forbidden"),
        ("ncat", SecurityCategory::NetworkAndSsh, "Network tool 'ncat' is forbidden"),
        ("socat", SecurityCategory::NetworkAndSsh, "Network tool 'socat' is forbidden"),
        (".ssh/", SecurityCategory::NetworkAndSsh, "Accessing SSH directory/keys is forbidden"),
        ("id_rsa", SecurityCategory::NetworkAndSsh, "Accessing SSH private keys is forbidden"),
        ("id_ed25519", SecurityCategory::NetworkAndSsh, "Accessing SSH private keys is forbidden"),
        ("authorized_keys", SecurityCategory::NetworkAndSsh, "Accessing SSH authorized_keys is forbidden"),
        ("known_hosts", SecurityCategory::NetworkAndSsh, "Accessing SSH known_hosts is forbidden"),
        ("ssh ", SecurityCategory::NetworkAndSsh, "SSH invocation is forbidden"),
        ("scp ", SecurityCategory::NetworkAndSsh, "SCP transfer invocation is forbidden"),
        ("sftp", SecurityCategory::NetworkAndSsh, "SFTP invocation is forbidden"),
        // Filesystem & sensitive credentials
        ("io.open", SecurityCategory::FilesystemAndCredentials, "Direct filesystem I/O via io.open is forbidden"),
        ("io.input", SecurityCategory::FilesystemAndCredentials, "Direct filesystem I/O via io.input is forbidden"),
        ("io.output", SecurityCategory::FilesystemAndCredentials, "Direct filesystem I/O via io.output is forbidden"),
        ("io.lines", SecurityCategory::FilesystemAndCredentials, "Direct filesystem I/O via io.lines is forbidden"),
        ("io.tmpfile", SecurityCategory::FilesystemAndCredentials, "Temp file access via io.tmpfile is forbidden"),
        ("dofile", SecurityCategory::FilesystemAndCredentials, "Arbitrary file execution via dofile is forbidden"),
        ("loadfile", SecurityCategory::FilesystemAndCredentials, "Arbitrary file loading via loadfile is forbidden"),
        ("/etc/passwd", SecurityCategory::FilesystemAndCredentials, "Reading /etc/passwd is forbidden"),
        ("/etc/shadow", SecurityCategory::FilesystemAndCredentials, "Reading /etc/shadow is forbidden"),
        (".aws/", SecurityCategory::FilesystemAndCredentials, "Accessing cloud credentials (.aws) is forbidden"),
        (".gnupg/", SecurityCategory::FilesystemAndCredentials, "Accessing GPG keys (.gnupg) is forbidden"),
        (".bash_history", SecurityCategory::FilesystemAndCredentials, "Reading shell history is forbidden"),
        (".zsh_history", SecurityCategory::FilesystemAndCredentials, "Reading shell history is forbidden"),
        (".netrc", SecurityCategory::FilesystemAndCredentials, "Reading .netrc credentials is forbidden"),
        // Sandbox escape, FFI, reflection & dynamic code evaluation
        ("debug.", SecurityCategory::SandboxEscape, "Lua debug library access is forbidden"),
        ("package.loadlib", SecurityCategory::SandboxEscape, "Loading native shared libraries via package.loadlib is forbidden"),
        ("package.cpath", SecurityCategory::SandboxEscape, "Modifying C library search path via package.cpath is forbidden"),
        ("ffi.", SecurityCategory::SandboxEscape, "Native C FFI access is forbidden"),
        ("require(\"ffi\")", SecurityCategory::SandboxEscape, "Native C FFI module is forbidden"),
        ("require('ffi')", SecurityCategory::SandboxEscape, "Native C FFI module is forbidden"),
        ("loadstring", SecurityCategory::SandboxEscape, "Dynamic code compilation via loadstring is forbidden"),
        ("string.dump", SecurityCategory::SandboxEscape, "Bytecode dumping via string.dump is forbidden"),
        ("setfenv", SecurityCategory::SandboxEscape, "Environment tampering via setfenv is forbidden"),
        ("getfenv", SecurityCategory::SandboxEscape, "Environment inspection via getfenv is forbidden"),
        ("_env", SecurityCategory::SandboxEscape, "Direct _ENV manipulation is forbidden"),
        ("rawget(_g", SecurityCategory::SandboxEscape, "Bypassing sandbox via rawget(_G) is forbidden"),
        ("rawset(_g", SecurityCategory::SandboxEscape, "Bypassing sandbox via rawset(_G) is forbidden"),
        ("\\27lua", SecurityCategory::SandboxEscape, "Escaped Lua bytecode literal is forbidden"),
        ("\\x1blua", SecurityCategory::SandboxEscape, "Hex-escaped Lua bytecode literal is forbidden"),
    ];

    for (line_idx, raw_line) in source.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("--") {
            continue;
        }
        let lower = raw_line.to_ascii_lowercase();
        let line_no = line_idx + 1;

        for (needle, category, detail) in rules {
            if lower.contains(needle) {
                violations.push(SecurityViolation {
                    file: rel_path.to_string(),
                    line: Some(line_no),
                    category: category.clone(),
                    rule: (*needle).to_string(),
                    detail: (*detail).to_string(),
                });
            }
        }

        // Catch dynamic `load(...)` calls while avoiding false positives on identifiers like `reload(`
        if contains_standalone_call(&lower, "load") {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line_no),
                category: SecurityCategory::SandboxEscape,
                rule: "load()".into(),
                detail: "Dynamic code execution via load() is forbidden".into(),
            });
        }

        // Catch bracket-indexed obfuscation against `_G`, `os`, `io`, `debug`
        for forbidden_tbl in ["_g[", "os[", "io[", "debug["] {
            if lower.contains(forbidden_tbl) {
                violations.push(SecurityViolation {
                    file: rel_path.to_string(),
                    line: Some(line_no),
                    category: SecurityCategory::SandboxEscape,
                    rule: format!("obfuscated-{forbidden_tbl}"),
                    detail: format!(
                        "Dynamic bracket lookup on '{forbidden_tbl}' is forbidden (possible sandbox bypass)"
                    ),
                });
            }
        }
    }

    violations
}

fn contains_standalone_call(line: &str, name: &str) -> bool {
    let bytes = line.as_bytes();
    let mut offset = 0;
    while let Some(pos) = line[offset..].find(name) {
        let abs = offset + pos;
        let mut in_quote: Option<u8> = None;
        let mut i = 0;
        while i < abs {
            let b = bytes[i];
            if let Some(q) = in_quote {
                if b == b'\\' {
                    i += 1;
                } else if b == q {
                    in_quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                in_quote = Some(b);
            }
            i += 1;
        }
        if in_quote.is_none() {
            let before_ok = abs == 0 || {
                let b = bytes[abs - 1];
                !(b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b':')
            };
            let after = &line[abs + name.len()..];
            let after_trim = after.trim_start();
            if before_ok
                && (after_trim.starts_with('(')
                    || after_trim.starts_with('"')
                    || after_trim.starts_with('\''))
            {
                return true;
            }
        }
        offset = abs + name.len();
    }
    false
}

/// Recursively audits every file inside a configuration package directory.
/// Rejects symlinks, forbidden/binary file extensions, ELF binaries, and unsafe Lua code.
pub fn audit_package_directory(root_dir: &Path) -> Result<SecurityAuditReport, String> {
    let mut report = SecurityAuditReport::default();
    if !root_dir.is_dir() {
        return Err(format!(
            "Package directory '{}' does not exist",
            root_dir.display()
        ));
    }
    scan_dir_recursive(root_dir, root_dir, &mut report)?;
    Ok(report)
}

fn scan_dir_recursive(
    root: &Path,
    current: &Path,
    report: &mut SecurityAuditReport,
) -> Result<(), String> {
    let entries = fs::read_dir(current)
        .map_err(|e| format!("Cannot read '{}': {e}", current.display()))?;

    for entry in entries.flatten() {
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("Cannot stat '{}': {e}", path.display()))?;
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        if meta.file_type().is_symlink() {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: "symlink-forbidden".into(),
                detail: "Symbolic links are forbidden inside configuration packages".into(),
            });
            continue;
        }

        if meta.is_dir() {
            scan_dir_recursive(root, &path, report)?;
            continue;
        }

        report.files_scanned += 1;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();

        if FORBIDDEN_EXTENSIONS.contains(&ext.as_str()) {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: format!("forbidden-extension-.{ext}"),
                detail: format!("Executable or script file '.{ext}' is forbidden in packages"),
            });
            continue;
        }

        if !ALLOWED_EXTENSIONS.contains(&ext.as_str()) {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: format!("unsupported-extension-.{ext}"),
                detail: "Only .lua, .toml, .flf, and .txt files are allowed in configuration packages"
                    .into(),
            });
            continue;
        }

        let bytes = fs::read(&path)
            .map_err(|e| format!("Cannot read '{}' during security audit: {e}", path.display()))?;

        if ext == "lua" {
            report.violations.extend(audit_lua_bytes(&rel, &bytes));
        } else if bytes.starts_with(b"\x7fELF") || bytes.starts_with(b"MZ") {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: "binary-payload".into(),
                detail: "Binary executable payload detected inside non-executable file".into(),
            });
        }
    }

    Ok(())
}

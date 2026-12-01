//! Static security analyzer for shareable Egotop configuration packages.
//!
//! Performs lexical/token-based analysis of Lua files WITHOUT executing any code,
//! alongside strict filesystem, size, depth, collision, and binary payload checks.
//!
//! **Important limitation**: Static analysis cannot prove that arbitrary Lua code is
//! completely safe. It serves as a conservative first line of defense complemented by
//! Egotop's runtime Lua 5.4 VM sandbox (capability restriction + memory & instruction limits).

use crate::packages::limits::{
    ALLOWED_PACKAGE_EXTENSIONS, DEFAULT_SECURITY_LIMITS, FORBIDDEN_EXECUTABLE_EXTENSIONS,
    NESTED_ARCHIVE_EXTENSIONS, PackageSecurityLimits, security_reject,
};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityCategory {
    CommandExecution,
    NetworkAndSsh,
    FilesystemAndCredentials,
    SandboxEscape,
    ResourceExhaustion,
    Obfuscation,
    BinaryOrForbiddenFile,
}

impl SecurityCategory {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CommandExecution => "command-execution",
            Self::NetworkAndSsh => "network-or-ssh",
            Self::FilesystemAndCredentials => "filesystem-or-credentials",
            Self::SandboxEscape => "sandbox-escape",
            Self::ResourceExhaustion => "resource-exhaustion",
            Self::Obfuscation => "obfuscation",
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
    pub total_bytes_scanned: u64,
    pub violations: Vec<SecurityViolation>,
}

impl SecurityAuditReport {
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }

    pub fn limitations_note() -> &'static str {
        "Static analysis checks known unsafe capabilities and patterns without executing code; runtime isolation is additionally enforced by Egotop's Lua 5.4 VM sandbox (restricted globals, memory limit, and instruction budget)."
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
            let reason = if self
                .violations
                .iter()
                .any(|v| v.category == SecurityCategory::BinaryOrForbiddenFile)
            {
                format!(
                    "Forbidden file or binary payload detected ({} violation(s)):\n{summary}",
                    self.violations.len()
                )
            } else if self
                .violations
                .iter()
                .any(|v| v.category == SecurityCategory::ResourceExhaustion)
            {
                format!(
                    "Unsafe resource-exhaustion pattern detected ({} violation(s)):\n{summary}",
                    self.violations.len()
                )
            } else {
                format!(
                    "Unsafe Lua capability detected ({} violation(s)):\n{summary}",
                    self.violations.len()
                )
            };
            Err(security_reject(reason))
        }
    }
}

// ── Lua Lexical Tokenizer (zero execution) ─────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Ident(String),
    StringLit(String),
    Number(String),
    Punct(char),
}

#[derive(Debug, Clone)]
struct LuaToken {
    kind: TokenKind,
    line: usize,
}

fn match_long_bracket(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    if bytes.get(start) != Some(&b'[') {
        return None;
    }
    let mut i = start + 1;
    let mut eq_count = 0usize;
    while i < bytes.len() && bytes[i] == b'=' {
        eq_count += 1;
        i += 1;
    }
    if bytes.get(i) == Some(&b'[') {
        Some((eq_count, i + 1))
    } else {
        None
    }
}

fn consume_long_bracket_body(
    bytes: &[u8],
    mut i: usize,
    eq_count: usize,
    line: &mut usize,
) -> (String, usize) {
    let mut out = String::new();
    while i < bytes.len() {
        if bytes[i] == b']' {
            let mut j = i + 1;
            let mut count = 0;
            while j < bytes.len() && bytes[j] == b'=' && count < eq_count {
                count += 1;
                j += 1;
            }
            if count == eq_count && bytes.get(j) == Some(&b']') {
                return (out, j + 1);
            }
        }
        if bytes[i] == b'\n' {
            *line += 1;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    (out, i)
}

fn tokenize_lua(source: &str) -> Vec<LuaToken> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Comments: `--` or `--[=[...]=]`
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            i += 2;
            if let Some((eq_count, body_start)) = match_long_bracket(bytes, i) {
                let (_, next_i) = consume_long_bracket_body(bytes, body_start, eq_count, &mut line);
                i = next_i;
            } else {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            continue;
        }

        // Long bracket string literals `[[...]]` / `[=[...]=]`
        if b == b'['
            && let Some((eq_count, body_start)) = match_long_bracket(bytes, i)
        {
            let tok_line = line;
            let (content, next_i) =
                consume_long_bracket_body(bytes, body_start, eq_count, &mut line);
            tokens.push(LuaToken {
                kind: TokenKind::StringLit(content),
                line: tok_line,
            });
            i = next_i;
            continue;
        }

        // Short string literals `"..."` / `'...'`
        if b == b'"' || b == b'\'' {
            let quote = b;
            let tok_line = line;
            i += 1;
            let mut raw = String::new();
            while i < bytes.len() {
                let ch = bytes[i];
                if ch == b'\\' {
                    raw.push('\\');
                    i += 1;
                    if i < bytes.len() {
                        if bytes[i] == b'\n' {
                            line += 1;
                        }
                        raw.push(bytes[i] as char);
                        i += 1;
                    }
                    continue;
                }
                if ch == quote {
                    i += 1;
                    break;
                }
                if ch == b'\n' {
                    line += 1;
                    i += 1;
                    break;
                }
                raw.push(ch as char);
                i += 1;
            }
            tokens.push(LuaToken {
                kind: TokenKind::StringLit(raw),
                line: tok_line,
            });
            continue;
        }

        // Identifiers / keywords
        if b.is_ascii_alphabetic() || b == b'_' {
            let tok_line = line;
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = String::from_utf8_lossy(&bytes[start..i]).to_string();
            tokens.push(LuaToken {
                kind: TokenKind::Ident(ident),
                line: tok_line,
            });
            continue;
        }

        // Numbers (decimal or hex)
        if b.is_ascii_digit() {
            let tok_line = line;
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            let num = String::from_utf8_lossy(&bytes[start..i]).to_string();
            tokens.push(LuaToken {
                kind: TokenKind::Number(num),
                line: tok_line,
            });
            continue;
        }

        // Single-character punctuation
        tokens.push(LuaToken {
            kind: TokenKind::Punct(b as char),
            line,
        });
        i += 1;
    }

    tokens
}

fn is_binary_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"#!")
        || bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xce])
        || bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xcf])
        || bytes.starts_with(&[0xce, 0xfa, 0xed, 0xfe])
        || bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
        || bytes.starts_with(&[0xca, 0xfe, 0xba, 0xbe])
}

/// Audits raw bytes and source text of a single Lua file using lexical/token analysis
/// WITHOUT executing any code.
pub fn audit_lua_bytes(rel_path: &str, bytes: &[u8]) -> Vec<SecurityViolation> {
    let mut violations = Vec::new();

    // 1. Reject compiled Lua bytecode (\x1bLua) or executable binaries masquerading as .lua
    if bytes.starts_with(b"\x1bLua") || bytes.windows(4).any(|w| w == b"\x1bLua") {
        violations.push(SecurityViolation {
            file: rel_path.to_string(),
            line: None,
            category: SecurityCategory::SandboxEscape,
            rule: "compiled-lua-bytecode".into(),
            detail: "Compiled Lua bytecode is forbidden in configuration packages".into(),
        });
    }
    if is_binary_magic(bytes) {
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

    let tokens = tokenize_lua(source);
    let len = tokens.len();

    let mut i = 0usize;
    while i < len {
        let tok = &tokens[i];
        match &tok.kind {
            TokenKind::StringLit(lit) => {
                audit_string_literal(rel_path, tok.line, lit, &mut violations);
            }
            TokenKind::Ident(ident) => {
                let prev_is_member = i > 0
                    && matches!(
                        tokens[i - 1].kind,
                        TokenKind::Punct('.') | TokenKind::Punct(':')
                    );

                // Direct environment tampering
                if ident == "_ENV" {
                    violations.push(SecurityViolation {
                        file: rel_path.to_string(),
                        line: Some(tok.line),
                        category: SecurityCategory::SandboxEscape,
                        rule: "_ENV".into(),
                        detail: "Direct _ENV environment manipulation is forbidden".into(),
                    });
                }

                // Standalone dangerous builtins (not table fields like `obj.load`)
                if !prev_is_member {
                    let next_is_call = tokens.get(i + 1).is_some_and(|n| {
                        matches!(n.kind, TokenKind::Punct('(') | TokenKind::StringLit(_))
                    });
                    match ident.as_str() {
                        "dofile" | "loadfile" => {
                            violations.push(SecurityViolation {
                                file: rel_path.to_string(),
                                line: Some(tok.line),
                                category: SecurityCategory::FilesystemAndCredentials,
                                rule: ident.clone(),
                                detail: format!(
                                    "Arbitrary file loading via '{ident}' is forbidden"
                                ),
                            });
                        }
                        "loadstring" | "setfenv" | "getfenv" => {
                            violations.push(SecurityViolation {
                                file: rel_path.to_string(),
                                line: Some(tok.line),
                                category: SecurityCategory::SandboxEscape,
                                rule: ident.clone(),
                                detail: format!(
                                    "Dynamic code/environment manipulation via '{ident}' is forbidden"
                                ),
                            });
                        }
                        "load" if next_is_call => {
                            violations.push(SecurityViolation {
                                file: rel_path.to_string(),
                                line: Some(tok.line),
                                category: SecurityCategory::SandboxEscape,
                                rule: "load()".into(),
                                detail: "Dynamic code compilation via load() is forbidden".into(),
                            });
                        }
                        "rawget" | "rawset" | "getmetatable" | "setmetatable" => {
                            if let (Some(p), Some(arg)) = (tokens.get(i + 1), tokens.get(i + 2))
                                && p.kind == TokenKind::Punct('(')
                                && matches!(&arg.kind, TokenKind::Ident(a) if a == "_G")
                            {
                                violations.push(SecurityViolation {
                                    file: rel_path.to_string(),
                                    line: Some(tok.line),
                                    category: SecurityCategory::SandboxEscape,
                                    rule: format!("{ident}(_G)"),
                                    detail: format!(
                                        "Bypassing sandbox via {ident}(_G, ...) is forbidden"
                                    ),
                                });
                            }
                        }
                        "require" => {
                            audit_require_call(rel_path, &tokens, i, &mut violations);
                        }
                        _ => {}
                    }

                    // Dynamic bracket lookup obfuscation on restricted tables: `_G[...]`, `os[...]`, `io[...]`, `debug[...]`, `package[...]`, `ffi[...]`
                    if matches!(
                        ident.as_str(),
                        "_G" | "os" | "io" | "debug" | "package" | "ffi"
                    ) && tokens
                        .get(i + 1)
                        .is_some_and(|n| n.kind == TokenKind::Punct('['))
                    {
                        violations.push(SecurityViolation {
                            file: rel_path.to_string(),
                            line: Some(tok.line),
                            category: SecurityCategory::SandboxEscape,
                            rule: format!("obfuscated-{ident}["),
                            detail: format!(
                                "Dynamic bracket lookup on '{ident}[...]' is forbidden (possible sandbox bypass)"
                            ),
                        });
                    }

                    // Member access on restricted modules: `os.X`, `io.X`, `debug.X`, `package.X`, `ffi.X`, `posix.X`, `string.X`
                    if let (Some(dot), Some(member_tok)) = (tokens.get(i + 1), tokens.get(i + 2))
                        && matches!(dot.kind, TokenKind::Punct('.') | TokenKind::Punct(':'))
                        && let TokenKind::Ident(member) = &member_tok.kind
                    {
                        audit_member_access(
                            rel_path,
                            tok.line,
                            ident,
                            member,
                            &tokens,
                            i,
                            &mut violations,
                        );
                    }
                }

                // Unbounded infinite loops: `while true do ... end` / `while 1 do ... end`
                if ident == "while" {
                    audit_while_loop(rel_path, &tokens, i, &mut violations);
                }
                // Unbounded repeat-until-false loops: `repeat ... until false`
                if ident == "repeat" {
                    audit_repeat_loop(rel_path, &tokens, i, &mut violations);
                }
                // Direct unconditional self-recursion (stack/CPU bomb)
                if ident == "function" {
                    audit_unbounded_recursion(rel_path, &tokens, i, &mut violations);
                }
            }
            _ => {}
        }
        i += 1;
    }

    violations
}

fn audit_member_access(
    rel_path: &str,
    line: usize,
    obj: &str,
    member: &str,
    tokens: &[LuaToken],
    idx: usize,
    violations: &mut Vec<SecurityViolation>,
) {
    match (obj, member) {
        ("os", "execute" | "remove" | "rename" | "tmpname" | "exit" | "setlocale") => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::CommandExecution,
                rule: format!("os.{member}"),
                detail: format!("Unsafe OS capability 'os.{member}' is forbidden"),
            });
        }
        ("os", "getenv") => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::FilesystemAndCredentials,
                rule: "os.getenv".into(),
                detail: "Reading environment variables/secrets via os.getenv is forbidden".into(),
            });
        }
        ("io", "popen") => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::CommandExecution,
                rule: "io.popen".into(),
                detail: "Subprocess spawning via io.popen is forbidden".into(),
            });
        }
        ("io", _) => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::FilesystemAndCredentials,
                rule: format!("io.{member}"),
                detail: format!("Direct filesystem I/O via 'io.{member}' is forbidden"),
            });
        }
        ("debug", _) => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::SandboxEscape,
                rule: format!("debug.{member}"),
                detail: format!("Lua debug library access ('debug.{member}') is forbidden"),
            });
        }
        ("package", "loadlib" | "cpath" | "searchers" | "loaders" | "preload") => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::SandboxEscape,
                rule: format!("package.{member}"),
                detail: format!(
                    "Modifying/loading native modules via 'package.{member}' is forbidden"
                ),
            });
        }
        ("ffi", _) => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::SandboxEscape,
                rule: format!("ffi.{member}"),
                detail: "Native C FFI access is forbidden".into(),
            });
        }
        ("posix", "fork" | "exec" | "execp" | "spawn" | "kill" | "system") => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::CommandExecution,
                rule: format!("posix.{member}"),
                detail: "Process creation / fork bomb capability is forbidden".into(),
            });
        }
        ("string", "dump") => {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: SecurityCategory::SandboxEscape,
                rule: "string.dump".into(),
                detail: "Bytecode dumping via string.dump is forbidden".into(),
            });
        }
        ("string", "char") => {
            // Count numeric arguments inside `string.char(...)` to flag obfuscated payloads
            if tokens
                .get(idx + 3)
                .is_some_and(|t| t.kind == TokenKind::Punct('('))
            {
                let mut arg_count = 0usize;
                let mut j = idx + 4;
                while j < tokens.len() && tokens[j].kind != TokenKind::Punct(')') {
                    if matches!(tokens[j].kind, TokenKind::Number(_)) {
                        arg_count += 1;
                    }
                    j += 1;
                }
                if arg_count > 12 {
                    violations.push(SecurityViolation {
                        file: rel_path.to_string(),
                        line: Some(line),
                        category: SecurityCategory::Obfuscation,
                        rule: "obfuscated-string.char".into(),
                        detail: format!(
                            "Obfuscated string.char(...) chain ({arg_count} bytes) is forbidden"
                        ),
                    });
                }
            }
        }
        ("string", "rep") => {
            // Detect obvious memory bomb like `string.rep("a", 10000000)`
            if tokens
                .get(idx + 3)
                .is_some_and(|t| t.kind == TokenKind::Punct('('))
            {
                let mut j = idx + 4;
                let mut saw_comma = false;
                while j < tokens.len() && tokens[j].kind != TokenKind::Punct(')') {
                    if tokens[j].kind == TokenKind::Punct(',') {
                        saw_comma = true;
                    } else if saw_comma
                        && let TokenKind::Number(n) = &tokens[j].kind
                        && let Ok(val) = n.replace('_', "").parse::<f64>()
                        && val >= 100_000.0
                    {
                        violations.push(SecurityViolation {
                            file: rel_path.to_string(),
                            line: Some(line),
                            category: SecurityCategory::ResourceExhaustion,
                            rule: "string.rep-memory-bomb".into(),
                            detail: format!(
                                "Excessive string.rep repetition count ({n}) risks memory exhaustion"
                            ),
                        });
                        break;
                    }
                    j += 1;
                }
            }
        }
        _ => {}
    }
}

fn audit_require_call(
    rel_path: &str,
    tokens: &[LuaToken],
    idx: usize,
    violations: &mut Vec<SecurityViolation>,
) {
    let mod_name = match (tokens.get(idx + 1), tokens.get(idx + 2)) {
        (
            Some(LuaToken {
                kind: TokenKind::StringLit(s),
                ..
            }),
            _,
        ) => Some(s.as_str()),
        (
            Some(LuaToken {
                kind: TokenKind::Punct('('),
                ..
            }),
            Some(LuaToken {
                kind: TokenKind::StringLit(s),
                ..
            }),
        ) => Some(s.as_str()),
        _ => None,
    };
    let Some(name) = mod_name else {
        return;
    };
    let lower = name.to_ascii_lowercase();
    let blocked_modules = [
        "ffi",
        "socket",
        "luasocket",
        "http",
        "https",
        "ssl",
        "luasec",
        "posix",
        "lfs",
        "io",
        "os",
        "debug",
        "curl",
        "cqueues",
        "uv",
        "luv",
    ];
    for blocked in blocked_modules {
        if lower == blocked || lower.starts_with(&format!("{blocked}.")) {
            let category = match blocked {
                "socket" | "luasocket" | "http" | "https" | "ssl" | "luasec" | "curl" => {
                    SecurityCategory::NetworkAndSsh
                }
                "posix" | "uv" | "luv" | "os" => SecurityCategory::CommandExecution,
                "lfs" | "io" => SecurityCategory::FilesystemAndCredentials,
                _ => SecurityCategory::SandboxEscape,
            };
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(tokens[idx].line),
                category,
                rule: format!("require({name})"),
                detail: format!(
                    "Requiring restricted external/native module '{name}' is forbidden"
                ),
            });
            return;
        }
    }
}

fn audit_string_literal(
    rel_path: &str,
    line: usize,
    raw_lit: &str,
    violations: &mut Vec<SecurityViolation>,
) {
    let lower = raw_lit.to_ascii_lowercase();

    let patterns: &[(&str, SecurityCategory, &str)] = &[
        // Shell & fork bomb payloads
        (
            ":(){:|:&};:",
            SecurityCategory::CommandExecution,
            "Shell fork bomb pattern detected",
        ),
        (
            "/bin/sh",
            SecurityCategory::CommandExecution,
            "Direct shell path reference is forbidden",
        ),
        (
            "/bin/bash",
            SecurityCategory::CommandExecution,
            "Direct shell path reference is forbidden",
        ),
        (
            "powershell",
            SecurityCategory::CommandExecution,
            "PowerShell invocation is forbidden",
        ),
        (
            "cmd.exe",
            SecurityCategory::CommandExecution,
            "Windows shell invocation is forbidden",
        ),
        // Network, internet & SSH exfiltration
        (
            "http://",
            SecurityCategory::NetworkAndSsh,
            "Outbound HTTP URLs are forbidden in config code",
        ),
        (
            "https://",
            SecurityCategory::NetworkAndSsh,
            "Outbound HTTPS URLs are forbidden in config code",
        ),
        (
            "ftp://",
            SecurityCategory::NetworkAndSsh,
            "FTP URLs are forbidden",
        ),
        (
            "ws://",
            SecurityCategory::NetworkAndSsh,
            "WebSocket URLs are forbidden",
        ),
        (
            "wss://",
            SecurityCategory::NetworkAndSsh,
            "WebSocket URLs are forbidden",
        ),
        (
            "curl ",
            SecurityCategory::NetworkAndSsh,
            "Network transfer tool 'curl' is forbidden",
        ),
        (
            "wget ",
            SecurityCategory::NetworkAndSsh,
            "Network transfer tool 'wget' is forbidden",
        ),
        (
            "netcat",
            SecurityCategory::NetworkAndSsh,
            "Network tool 'netcat' is forbidden",
        ),
        (
            "ncat ",
            SecurityCategory::NetworkAndSsh,
            "Network tool 'ncat' is forbidden",
        ),
        (
            "socat ",
            SecurityCategory::NetworkAndSsh,
            "Network tool 'socat' is forbidden",
        ),
        (
            ".ssh/",
            SecurityCategory::NetworkAndSsh,
            "Accessing SSH directory/keys is forbidden",
        ),
        (
            "id_rsa",
            SecurityCategory::NetworkAndSsh,
            "Accessing SSH private keys is forbidden",
        ),
        (
            "id_ed25519",
            SecurityCategory::NetworkAndSsh,
            "Accessing SSH private keys is forbidden",
        ),
        (
            "authorized_keys",
            SecurityCategory::NetworkAndSsh,
            "Accessing SSH authorized_keys is forbidden",
        ),
        (
            "known_hosts",
            SecurityCategory::NetworkAndSsh,
            "Accessing SSH known_hosts is forbidden",
        ),
        (
            "ssh ",
            SecurityCategory::NetworkAndSsh,
            "SSH invocation is forbidden",
        ),
        (
            "scp ",
            SecurityCategory::NetworkAndSsh,
            "SCP transfer invocation is forbidden",
        ),
        (
            "sftp ",
            SecurityCategory::NetworkAndSsh,
            "SFTP invocation is forbidden",
        ),
        // Sensitive credentials
        (
            "/etc/passwd",
            SecurityCategory::FilesystemAndCredentials,
            "Reading /etc/passwd is forbidden",
        ),
        (
            "/etc/shadow",
            SecurityCategory::FilesystemAndCredentials,
            "Reading /etc/shadow is forbidden",
        ),
        (
            ".aws/",
            SecurityCategory::FilesystemAndCredentials,
            "Accessing cloud credentials (.aws) is forbidden",
        ),
        (
            ".gnupg/",
            SecurityCategory::FilesystemAndCredentials,
            "Accessing GPG keys (.gnupg) is forbidden",
        ),
        (
            ".bash_history",
            SecurityCategory::FilesystemAndCredentials,
            "Reading shell history is forbidden",
        ),
        (
            ".zsh_history",
            SecurityCategory::FilesystemAndCredentials,
            "Reading shell history is forbidden",
        ),
        (
            ".netrc",
            SecurityCategory::FilesystemAndCredentials,
            "Reading .netrc credentials is forbidden",
        ),
        // Escaped Lua bytecode
        (
            "\\27lua",
            SecurityCategory::SandboxEscape,
            "Escaped Lua bytecode literal is forbidden",
        ),
        (
            "\\x1blua",
            SecurityCategory::SandboxEscape,
            "Hex-escaped Lua bytecode literal is forbidden",
        ),
    ];

    for (needle, category, detail) in patterns {
        if lower.contains(needle) {
            violations.push(SecurityViolation {
                file: rel_path.to_string(),
                line: Some(line),
                category: category.clone(),
                rule: (*needle).to_string(),
                detail: (*detail).to_string(),
            });
        }
    }

    // Detect heavily byte-escaped obfuscated strings (e.g. `\111\115\46...`)
    let escape_count = raw_lit.matches("\\x").count()
        + raw_lit
            .as_bytes()
            .windows(2)
            .filter(|w| w[0] == b'\\' && w[1].is_ascii_digit())
            .count();
    if escape_count > 20 {
        violations.push(SecurityViolation {
            file: rel_path.to_string(),
            line: Some(line),
            category: SecurityCategory::Obfuscation,
            rule: "obfuscated-escape-payload".into(),
            detail: format!(
                "Heavily obfuscated escape sequence string ({escape_count} escapes) is forbidden"
            ),
        });
    }
}

fn is_block_opener(ident: &str) -> bool {
    matches!(ident, "do" | "then" | "function" | "repeat")
}

fn audit_while_loop(
    rel_path: &str,
    tokens: &[LuaToken],
    while_idx: usize,
    violations: &mut Vec<SecurityViolation>,
) {
    let Some(cond) = tokens.get(while_idx + 1) else {
        return;
    };
    let Some(do_tok) = tokens.get(while_idx + 2) else {
        return;
    };
    let always_true = matches!(&cond.kind, TokenKind::Ident(s) if s == "true")
        || matches!(&cond.kind, TokenKind::Number(n) if n == "1");
    if !always_true || !matches!(&do_tok.kind, TokenKind::Ident(s) if s == "do") {
        return;
    }

    // Scan balanced block until matching `end`
    let mut depth = 1usize;
    let mut has_exit = false;
    let mut j = while_idx + 3;
    while j < tokens.len() && depth > 0 {
        if let TokenKind::Ident(id) = &tokens[j].kind {
            if is_block_opener(id) {
                depth += 1;
            } else if id == "end" || id == "until" {
                depth = depth.saturating_sub(1);
            } else if id == "break" || id == "return" {
                has_exit = true;
            }
        }
        j += 1;
    }
    if !has_exit {
        violations.push(SecurityViolation {
            file: rel_path.to_string(),
            line: Some(tokens[while_idx].line),
            category: SecurityCategory::ResourceExhaustion,
            rule: "infinite-while-loop".into(),
            detail: "Unbounded 'while true do' loop without break/return is forbidden".into(),
        });
    }
}

fn audit_repeat_loop(
    rel_path: &str,
    tokens: &[LuaToken],
    repeat_idx: usize,
    violations: &mut Vec<SecurityViolation>,
) {
    let mut depth = 1usize;
    let mut has_exit = false;
    let mut j = repeat_idx + 1;
    while j < tokens.len() && depth > 0 {
        if let TokenKind::Ident(id) = &tokens[j].kind {
            if is_block_opener(id) {
                depth += 1;
            } else if id == "end" {
                depth = depth.saturating_sub(1);
            } else if id == "until" {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let always_false = tokens.get(j + 1).is_some_and(
                        |t| matches!(&t.kind, TokenKind::Ident(s) if s == "false" || s == "nil"),
                    );
                    if always_false && !has_exit {
                        violations.push(SecurityViolation {
                            file: rel_path.to_string(),
                            line: Some(tokens[repeat_idx].line),
                            category: SecurityCategory::ResourceExhaustion,
                            rule: "infinite-repeat-loop".into(),
                            detail: "Unbounded 'repeat ... until false' loop without break/return is forbidden".into(),
                        });
                    }
                    return;
                }
            } else if id == "break" || id == "return" {
                has_exit = true;
            }
        }
        j += 1;
    }
}

fn audit_unbounded_recursion(
    rel_path: &str,
    tokens: &[LuaToken],
    fn_idx: usize,
    violations: &mut Vec<SecurityViolation>,
) {
    // Match `function name(...)` (skip anonymous functions and table methods)
    let Some(TokenKind::Ident(fn_name)) = tokens.get(fn_idx + 1).map(|t| &t.kind) else {
        return;
    };
    if !tokens
        .get(fn_idx + 2)
        .is_some_and(|t| t.kind == TokenKind::Punct('('))
    {
        return;
    }
    // Advance past parameter list `)`
    let mut j = fn_idx + 3;
    while j < tokens.len() && tokens[j].kind != TokenKind::Punct(')') {
        j += 1;
    }
    if j >= tokens.len() {
        return;
    }
    j += 1;

    let mut depth = 1usize;
    let mut has_conditional = false;
    let mut has_self_call = false;
    while j < tokens.len() && depth > 0 {
        if let TokenKind::Ident(id) = &tokens[j].kind {
            if id == "if" {
                has_conditional = true;
            }
            if is_block_opener(id) {
                depth += 1;
            } else if id == "end" || id == "until" {
                depth = depth.saturating_sub(1);
            } else if id == fn_name
                && tokens
                    .get(j + 1)
                    .is_some_and(|t| t.kind == TokenKind::Punct('('))
            {
                has_self_call = true;
            }
        }
        j += 1;
    }

    if has_self_call && !has_conditional {
        violations.push(SecurityViolation {
            file: rel_path.to_string(),
            line: Some(tokens[fn_idx].line),
            category: SecurityCategory::ResourceExhaustion,
            rule: format!("unbounded-recursion-{fn_name}"),
            detail: format!(
                "Unconditional self-recursion in function '{fn_name}' without a base-case branch is forbidden"
            ),
        });
    }
}

/// Recursively audits every file inside a configuration package directory using default limits.
pub fn audit_package_directory(root_dir: &Path) -> Result<SecurityAuditReport, String> {
    audit_package_directory_with_limits(root_dir, &DEFAULT_SECURITY_LIMITS)
}

/// Recursively audits every file inside a configuration package directory under explicit limits.
/// Rejects symlinks, special files, case-insensitive collisions, nested archives, forbidden/binary
/// extensions, oversized files, excessive depth/file count, validation timeout, and unsafe Lua code.
pub fn audit_package_directory_with_limits(
    root_dir: &Path,
    limits: &PackageSecurityLimits,
) -> Result<SecurityAuditReport, String> {
    let mut report = SecurityAuditReport::default();
    if !root_dir.is_dir() {
        return Err(security_reject(format!(
            "Package directory '{}' does not exist.",
            root_dir.display()
        )));
    }
    let started = Instant::now();
    let mut seen_ci_paths = BTreeSet::new();
    scan_dir_recursive(
        root_dir,
        root_dir,
        0,
        limits,
        &started,
        &mut seen_ci_paths,
        &mut report,
    )?;
    Ok(report)
}

fn scan_dir_recursive(
    root: &Path,
    current: &Path,
    depth: usize,
    limits: &PackageSecurityLimits,
    started: &Instant,
    seen_ci_paths: &mut BTreeSet<String>,
    report: &mut SecurityAuditReport,
) -> Result<(), String> {
    if started.elapsed().as_millis() as u64 > limits.max_validation_ms {
        return Err(security_reject(format!(
            "Package validation exceeded maximum allowed time ({} ms).",
            limits.max_validation_ms
        )));
    }
    if depth > limits.max_dir_depth {
        report.violations.push(SecurityViolation {
            file: current
                .strip_prefix(root)
                .unwrap_or(current)
                .to_string_lossy()
                .replace('\\', "/"),
            line: None,
            category: SecurityCategory::BinaryOrForbiddenFile,
            rule: "max-dir-depth".into(),
            detail: format!(
                "Directory depth exceeds maximum allowed depth ({})",
                limits.max_dir_depth
            ),
        });
        return Ok(());
    }

    let entries =
        fs::read_dir(current).map_err(|e| format!("Cannot read '{}': {e}", current.display()))?;

    for entry in entries.flatten() {
        if started.elapsed().as_millis() as u64 > limits.max_validation_ms {
            return Err(security_reject(format!(
                "Package validation exceeded maximum allowed time ({} ms).",
                limits.max_validation_ms
            )));
        }

        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("Cannot stat '{}': {e}", path.display()))?;
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        if rel.len() > limits.max_path_len {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: "max-path-length".into(),
                detail: format!(
                    "Path exceeds maximum allowed length ({} bytes)",
                    limits.max_path_len
                ),
            });
            continue;
        }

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
            scan_dir_recursive(
                root,
                &path,
                depth + 1,
                limits,
                started,
                seen_ci_paths,
                report,
            )?;
            continue;
        }

        if !meta.file_type().is_file() {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: "special-file-forbidden".into(),
                detail: "Special files (FIFOs, sockets, device nodes) are forbidden".into(),
            });
            continue;
        }

        let lower_rel = rel.to_ascii_lowercase();
        if !seen_ci_paths.insert(lower_rel) {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: "case-insensitive-collision".into(),
                detail: "Case-insensitive filename collision detected across OSes".into(),
            });
            continue;
        }

        report.files_scanned += 1;
        if report.files_scanned > limits.max_file_count {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::ResourceExhaustion,
                rule: "max-file-count".into(),
                detail: format!(
                    "Package exceeds maximum allowed file count ({})",
                    limits.max_file_count
                ),
            });
            return Ok(());
        }

        let file_len = meta.len();
        if file_len > limits.max_file_bytes {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::ResourceExhaustion,
                rule: "max-file-size".into(),
                detail: format!(
                    "File size ({file_len} bytes) exceeds maximum allowed ({} bytes)",
                    limits.max_file_bytes
                ),
            });
            continue;
        }

        report.total_bytes_scanned = report.total_bytes_scanned.saturating_add(file_len);
        if report.total_bytes_scanned > limits.max_uncompressed_bytes {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::ResourceExhaustion,
                rule: "max-total-size".into(),
                detail: format!(
                    "Total package size exceeds maximum allowed ({} bytes)",
                    limits.max_uncompressed_bytes
                ),
            });
            return Ok(());
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();

        if NESTED_ARCHIVE_EXTENSIONS.contains(&ext.as_str()) {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: format!("nested-archive-.{ext}"),
                detail: format!("Nested archive '.{ext}' is forbidden inside packages"),
            });
            continue;
        }

        if FORBIDDEN_EXECUTABLE_EXTENSIONS.contains(&ext.as_str()) {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: format!("forbidden-extension-.{ext}"),
                detail: format!("Executable or script file '.{ext}' is forbidden in packages"),
            });
            continue;
        }

        if !ALLOWED_PACKAGE_EXTENSIONS.contains(&ext.as_str()) {
            report.violations.push(SecurityViolation {
                file: rel,
                line: None,
                category: SecurityCategory::BinaryOrForbiddenFile,
                rule: format!("unsupported-extension-.{ext}"),
                detail:
                    "Only .lua, .toml, .flf, and .txt files are allowed in configuration packages"
                        .into(),
            });
            continue;
        }

        let bytes = fs::read(&path).map_err(|e| {
            format!(
                "Cannot read '{}' during security audit: {e}",
                path.display()
            )
        })?;

        if ext == "lua" {
            report.violations.extend(audit_lua_bytes(&rel, &bytes));
        } else if is_binary_magic(&bytes) {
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

# Egotop — Package Security, Manifest Validation & `EDITED` Detection

This document describes Egotop's architecture for validating shareable configuration packages, enforcing resource and sandbox limits, and distinguishing remote integrity failures from legitimate local user edits (`[EDITED]`).

> **Important**: `manifest.toml` is strictly a **package metadata file**. Egotop's runtime configuration system remains 100% Lua (`egotop.lua` and its Lua modules).

---

## 1. Local Modification Detection (`EDITED`)

Egotop clearly separates **three distinct cryptographic hashes** so local customization never corrupts package identity and never weakens remote integrity checks:

1. **Published Original Identity Hash (`manifest.toml` -> `[identity].hash`)**:
   - Deterministic SHA-256 of normalized `(name, version, author, egotop.lua)`.
   - Defines the immutable directory name `~/.config/egotop/configs/<name>-<identity_hash>/`.
   - Never mutated by local edits.
2. **Installed Baseline Integrity Hash (`registry.toml` -> `installed_files` & `integrity_hash`, corroborated by `manifest.toml` -> `[integrity]`)**:
   - Captures the exact per-file SHA-256 map and aggregate integrity hash verified at install time.
   - Never silently overwritten when the user edits files inside `configs/<dir>/`.
3. **Current Live Content Hash (computed dynamically from disk)**:
   - Calculated by hashing the actual byte contents of every managed file inside `configs/<dir>/` (excluding `manifest.toml` and hidden dotfiles), independent of file timestamps (`mtime`).

### Behavior
- **Modified, added, or removed managed files**: `inspect_local_modifications()` compares the live SHA-256 map against the installed baseline and marks the package `EDITED` (`sakura [EDITED]` in `egotop config`, `active (EDITED)` in status, `[WARN] Local modifications` in `egotop doctor`).
- **Usable without false SHA errors**: Locally `EDITED` configurations remain selectable and usable via `egotop config <name>`, `egotop --config <name>`, and `:config <name>` (still subject to manifest, dependency, security audit, and sandboxed Lua validation).
- **Automatic clear on revert**: Restoring the exact original file contents automatically clears the `EDITED` badge.
- **Overwrite protection on updates**: Updating a locally `EDITED` configuration refuses to overwrite user changes unless `--force` is explicitly provided.
- **Remote tampering stays rejected**: An external `.zip` archive whose SHA-256 does not match its `manifest.toml` is **always rejected** with `[SECURITY] Integrity verification failed.` — `EDITED` applies exclusively to already-installed local directories.

---

## 2. Strict `manifest.toml` Schema Validation

Parsed strictly via the `toml` crate (`serde` with `#[serde(deny_unknown_fields)]`, no regex parsers). Before installing or applying any package, Egotop verifies:
- `manifest.toml` exists as a regular file (not a symlink or special file).
- Valid UTF-8 text without NUL bytes and within `max_manifest_bytes` (`64 KiB`).
- Valid TOML syntax with all required sections (`[package]`, `[egotop]`, `[identity]`, `[integrity]`) and exact field types.
- No unknown or duplicate fields (`deny_unknown_fields`).
- Valid package name (`1..=64` ASCII alphanumeric / `-` / `_` / `.`, no leading `.` or `-`, no `..`).
- Valid Semantic Versioning (`MAJOR.MINOR.PATCH`) for `[package].version` and `[egotop].min_version`, plus compatibility with the running Egotop version.
- Valid lowercase 64-char hex SHA-256 digests for `[identity].hash`, `[integrity].hash`, and every entry in `[integrity.files]`.
- Every declared file in `[integrity.files]` exists in the archive, and no unlisted extra files exist.

---

## 3. Centralized Resource Limits & Archive Protections

All bounds are defined centrally in `src/packages/limits.rs` (`PackageSecurityLimits` / `DEFAULT_SECURITY_LIMITS`) and enforced **during** streaming extraction and auditing:

| Limit | Default | Purpose |
| :--- | :--- | :--- |
| `max_archive_bytes` | `10 MiB` | Maximum compressed `.zip` archive size |
| `max_uncompressed_bytes` | `25 MiB` | Maximum cumulative decompressed bytes |
| `max_file_bytes` | `2 MiB` | Maximum size of any single file |
| `max_manifest_bytes` | `64 KiB` | Maximum size of `manifest.toml` |
| `max_file_count` | `200` | Maximum number of files per package |
| `max_dir_depth` | `8` | Maximum directory nesting depth |
| `max_compression_ratio` | `100.0x` (for files >= `64 KiB`) | ZIP bomb ratio detection |
| `max_path_len` | `240 bytes` | Maximum relative path length |
| `max_validation_ms` | `5000 ms` | Wall-clock deadline for package validation |
| `lua_memory_limit_bytes` | `32 MiB` | Hard Lua 5.4 VM memory ceiling |
| `lua_instruction_limit` | `2,000,000` | Hard Lua VM instruction budget per config load |
| `lua_execution_timeout_ms` | `1500 ms` | Wall-clock timeout per config load |

### ZIP Bomb & Path Protections
- **Controlled streaming decompression**: Entries are read in 8 KiB chunks, aborting immediately if per-file size, cumulative uncompressed size, or compression ratio exceeds limits.
- **No nested archives**: `.zip`, `.tar`, `.gz`, `.tgz`, `.bz2`, `.xz`, `.7z`, `.rar`, `.zst`, `.lz4`, `.cab`, `.iso` are rejected.
- **Path & filesystem safety**: Rejects `../` traversal, absolute paths, backslashes, control characters, Unix symlinks (`S_IFLNK`), special files (FIFOs/sockets/devices), duplicate normalized paths, case-insensitive OS filename collisions, and verifies canonical destination containment inside the quarantine directory.

### Allowed File Formats
Only plain-text configuration and asset extensions are permitted:
- `.lua` (UTF-8 Lua scripts)
- `.toml` (`manifest.toml`)
- `.flf` (FIGlet typography fonts)
- `.txt` (licenses / plain-text notes)

Executables, shared libraries, scripts (`.sh`, `.py`, `.js`, `.so`, `.dll`, `.exe`, `.wasm`, etc.), compiled Lua bytecode (`\x1bLua`), and ELF/PE/Mach-O/shebang payloads are rejected.

---

## 4. Quarantined Inspection & Atomic Installation Pipeline

1. Inspect archive size and `manifest.toml` under strict byte limits.
2. Verify Egotop version compatibility.
3. Extract into an isolated temporary quarantine directory (`.install-tmp-*`) using streaming limits and path containment checks.
4. Verify manifest schema, file completeness, absence of unlisted files, per-file SHA-256, aggregate integrity SHA-256, and deterministic identity SHA-256 (**zero Lua code executed yet**).
5. Run static lexical/token security audit across every file in the quarantine directory (**still zero Lua code executed**).
6. Only after all static and integrity checks pass, validate `egotop.lua` inside the sandboxed Lua 5.4 VM (memory + instruction + time limits).
7. Atomically move the verified quarantine directory into `~/.config/egotop/configs/<name>-<sha256>/` and persist `registry.toml`.
8. On **any** failure at any step, remove the quarantine directory completely, leaving zero partial files and preserving the prior Egotop state.

---

## 5. Static Lua Analysis & Runtime Sandbox

### Static Lexical/Token Analysis (`src/packages/security.rs`)
Tokenizes Lua source without executing it (properly skipping comments and distinguishing string literals from code identifiers) and blocks:
- **Command & process execution**: `os.execute`, `io.popen`, `os.remove`, `os.rename`, `os.tmpname`, `os.exit`, `os.setlocale`, `posix.fork`/`exec`/`spawn`, shell fork bombs (`:(){:|:&};:`), `/bin/sh`, `/bin/bash`, `powershell`, `cmd.exe`.
- **Filesystem & credentials**: `io.*`, `dofile`, `loadfile`, `os.getenv`, `/etc/passwd`, `/etc/shadow`, `.ssh/`, `id_rsa`, `id_ed25519`, `.aws/`, `.gnupg/`, `.netrc`, shell history.
- **Network & SSH**: `http://`, `https://`, `ftp://`, `ws://`, `wss://`, `curl`, `wget`, `netcat`, `ncat`, `socat`, `ssh`, `scp`, `sftp`, `require("socket"|"http"|"ssl"|"luasocket"|"luasec")`.
- **Sandbox escapes & native code**: `debug.*`, `ffi.*`, `package.loadlib`, `package.cpath`, `package.searchers`, `package.preload`, `load()`, `loadstring`, `string.dump`, `setfenv`, `getfenv`, `_ENV`, `rawget(_G)`, `rawset(_G)`, bracket obfuscation (`_G[...]`, `os[...]`, `io[...]`, `debug[...]`, `package[...]`), compiled bytecode.
- **Resource exhaustion & obfuscation**: unbounded `while true do` / `repeat ... until false` without `break`/`return`, unconditional direct self-recursion, excessive `string.rep(...)`, long `string.char(...)` chains, dense byte-escape strings.

### Limitations of Static Analysis
Static analysis cannot mathematically prove that arbitrary Lua code is benign (for example, complex indirect control flow or subtle runtime CPU spikes). Therefore, passing static analysis is **never** presented as an absolute safety guarantee — it is paired with mandatory runtime isolation.

### Runtime Lua 5.4 VM Sandbox (`src/lua/mod.rs`)
Every Lua VM removes `io`, `debug`, `dofile`, `loadfile`, `load`, `loadstring`, `package.loadlib`, and `package.cpath`, restricts `os` strictly to `{ time, date, clock, difftime }`, enforces a `32 MiB` hard memory cap (`set_memory_limit`), and enforces an instruction/wall-clock hook (`every_nth_instruction`) that aborts infinite loops cleanly without hanging Egotop.

---

## 6. Standardized User Error Messages

- Hard security rejections:
  - `[SECURITY] Package rejected.\nReason: Invalid manifest.toml: ...`
  - `[SECURITY] Package rejected.\nReason: Archive exceeds the maximum allowed size ...`
  - `[SECURITY] Package rejected.\nReason: Unsafe Lua capability detected ...`
  - `[SECURITY] Package rejected.\nReason: Path traversal attempt detected ...`
- Remote integrity failures:
  - `[SECURITY] Integrity verification failed.\nThe downloaded package does not match its published SHA-256 ...`
- Local edit warnings (non-fatal):
  - `[WARN] Local modifications (EDITED ...)` in `egotop doctor` and `[EDITED]` badge in `egotop config`.

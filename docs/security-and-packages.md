# Egotop — Package Security, `hash.egotop` Integrity & `EDITED` Detection

This document describes Egotop's architecture for validating shareable configuration packages, enforcing quarantine/sandbox security limits, computing deterministic package integrity via `hash.egotop`, and detecting local user edits (`[EDITED]`).

> **Important**: `manifest.toml` is strictly a **package metadata file**. Egotop's runtime configuration system remains 100% Lua (`egotop.lua` and its Lua modules).

---

## 1. Threat Model & Trust Boundaries (`hash.egotop` vs. Security)

Egotop strictly separates **integrity/edit detection** from **security**:

- **`hash.egotop` is NOT a security or authenticity mechanism**: Because `hash.egotop` travels inside the same ZIP archive as the package files, anyone modifying a ZIP archive can recompute `hash.egotop`. Authenticity/provenance verification would require cryptographic signatures (out of scope and an explicit non-goal of `hash.egotop`).
- **`hash.egotop` detects corruption, incomplete transfers, and local edits (`EDITED`)**: It ensures an archive was not truncated/corrupted and tracks whether installed files differ from their installed baseline.
- **Security is enforced independently** by:
  1. Strict archive & manifest limits, ZIP Slip protection, extension allowlists, and quarantine staging.
  2. Static lexical/token Lua auditing (`src/packages/security.rs`) with zero code execution.
  3. Sandboxed Lua 5.4 VM execution (`src/lua/mod.rs`) with stripped unsafe globals, 32 MiB memory cap, instruction budget, and wall-clock deadline.

---

## 2. Format & Construction of `hash.egotop`

### File Format & Placement
- Located exclusively at the package root: `hash.egotop` (`<= 128` bytes, regular file, not a symlink or directory).
- Any other `.egotop` file or a `hash.egotop` inside a subdirectory is rejected.
- Generated **only** by `egotop --publish` inside the distributable `.zip` archive; never committed under `packages/<package>/` (listed in `.gitignore`).
- Exact syntax: `sha256:<64-lowercase-hex-chars>\n` (strict reader allows an omitted trailing `\n`, and rejects uppercase hex, CRLF, whitespace, multiple lines, trailing garbage, empty input, or >128 bytes). Future algorithm/construction changes require a new algorithm prefix.

### Deterministic Hash Algorithm (`compute_package_hash`)
Used identically across `publish`, `install`, and `EDITED` checks:

1. **Managed file set**: Regular managed files under the package root, **including** `manifest.toml` and **excluding** `hash.egotop` and hidden entries/dotfiles (components starting with `.`). Directories, permissions, ownership, and `mtime` are ignored.
2. **Relative path normalization & validation**: Forward slashes (`/`) relative to package root, no `./`, no trailing `/`, printable ASCII only (`0x20..=0x7E`), and no case-insensitive filename collisions. Non-ASCII paths are rejected to prevent cross-OS Unicode normalization mismatches.
3. **Per-file raw SHA-256**: Raw file bytes streamed in 8 KiB chunks (no line-ending or BOM normalization), formatted as 64 lowercase hex characters.
4. **Canonical file list**: One line per file in `sha256sum` format `<hex>  <path>\n` (exactly two ASCII spaces between digest and path, trailing `\n` on every line including the last), sorted strictly bytewise by `<path>` (never locale-dependent).
5. **Final package hash**: SHA-256 of the entire canonical list byte stream, formatted as 64 lowercase hex digits. Hash computation time counts toward `max_validation_ms`.

### Step-by-Step Golden Test Vector

Given two files in a package root:

- `egotop.lua` (`33` bytes, LF terminated):
  ```lua
  egotop.config({ name = "golden" })
  ```
  Raw SHA-256: `25ece250fa4b7290ec26b828810d0e553832791f0da2ee76ac994e6e23aae4d9`

- `manifest.toml` (`179` bytes, LF terminated):
  ```toml
  [package]
  name = "golden"
  version = "1.0.0"
  authors = ["Egotop"]
  description = "Golden test package"
  license = "MIT"

  [egotop]
  min_version = "0.1.0"

  [dependencies]
  official = []
  ```
  Raw SHA-256: `003d4cb30746822f024e6e4d3960a074a06ab840a9904dc79795159c7c95b613`

- Bytewise-sorted canonical list:
  ```text
  25ece250fa4b7290ec26b828810d0e553832791f0da2ee76ac994e6e23aae4d9  egotop.lua
  003d4cb30746822f024e6e4d3960a074a06ab840a9904dc79795159c7c95b613  manifest.toml
  ```
  (with trailing `\n` on the last line)

- Resulting `hash.egotop` content:
  ```text
  sha256:6e2ce6d6957a33b86f6b603ee71e292254fa97b42432a3104f19d2cb7f9dbb24
  ```

---

## 3. Local Modification Detection (`EDITED`) & Registry Baseline

- `registry.toml` records only `active_package` and each entry's install-time `package_hash` baseline (plus package metadata and `dir_name`).
- Legacy `registry.toml` files using older schemas emit a warning to `stderr` and are conservatively ignored without modifying or deleting the file on disk.
- `inspect_local_modifications()` recomputes `compute_package_hash` directly over the installed directory (excluding `hash.egotop` and dotfiles) and compares it with the `package_hash` baseline (and also checks an installed root `hash.egotop` if present).
- **Independent of metadata timestamps & mode bits**: Touching `mtime` or file permissions never triggers `EDITED`. Modifying/adding/removing any managed file or altering `hash.egotop` marks `EDITED`. Reverting exact original bytes clears `EDITED`.
- **Usable without false errors**: Locally `EDITED` configurations remain selectable via `egotop --activate <name>`, `egotop -c <name>`, and `:config <name>` (still subject to manifest, dependency, static audit, and Lua sandbox checks).
- **Overwrite protection on updates**: Updating a locally `EDITED` package via `egotop -u` never discards edits silently (including under `--non-interactive` or `--quiet`); interactive updates prompt once to fork modified packages (`forked-<package-hash>` with independent `hash.egotop`), replace all (`--force`), or abort cleanly. Local forks are blocked unconditionally inside `publish_configuration()`.

---

## 4. Strict `manifest.toml` Schema Validation

Parsed strictly via the `toml` crate (`serde` with `#[serde(deny_unknown_fields)]`). Only `[package]`, `[egotop]`, and `[dependencies]` sections are permitted:
- `manifest.toml` must be a regular file (not a symlink or special file), valid UTF-8 without NUL bytes, and `<= max_manifest_bytes` (`64 KiB`).
- Any unknown section or field (including removed legacy sections) is rejected cleanly by `deny_unknown_fields`.
- Valid package name (`1..=64` ASCII alphanumeric / `-` / `_` / `.`, no leading `.` or `-`, no `..`), Semantic Versioning (`MAJOR.MINOR.PATCH`) for `[package].version` and `[egotop].min_version`, and optional `[egotop].api` version gate (`1..=2` during transition; `2` for Render Core v2 packages).

---

## 5. Centralized Resource Limits & Quarantine Inspection

All bounds are defined centrally in `src/packages/limits.rs` (`PackageSecurityLimits` / `DEFAULT_SECURITY_LIMITS`):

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
| `max_validation_ms` | `5000 ms` | Wall-clock deadline for extraction + hashing + validation |
| `lua_memory_limit_bytes` | `32 MiB` | Hard Lua 5.4 VM memory ceiling |
| `lua_instruction_limit` | `2,000,000` | Hard Lua VM instruction budget per config load |
| `lua_execution_timeout_ms` | `1500 ms` | Wall-clock timeout per config load |
| `max_native_bytes_per_container` | `64 MiB` | Hard Render Core v2 native allocation cap per container (`ResourceTracker`) |
| `max_frame_work_units` | `24,000,000` | Base per-frame native `WorkBudget` (scaled by `quality`) |

### Allowed Files & Path Safety
Only plain-text assets (`.lua`, `.toml`, `.flf`, `.txt`) and root `hash.egotop` are permitted. Nested archives, executables/libraries (`.sh`, `.py`, `.so`, `.dll`, `.exe`, etc.), compiled bytecode (`\x1bLua`), symlinks, special files, path traversal, non-ASCII paths, and case-insensitive filename collisions are rejected.

---

## 6. Atomic 8-Step ZIP Installation Pipeline

1. **Limits & manifest check**: Inspect archive size and `manifest.toml` schema/bounds (`deny_unknown_fields`).
2. **Version compatibility**: Verify `egotop.min_version <= CURRENT_EGOTOP_VERSION`.
3. **Quarantine extraction**: Stream entries into an isolated staging directory (`.install-tmp-*`) enforcing size, ratio, depth, traversal, ASCII path, collision, symlink, and allowlist rules.
4. **Package integrity check (`hash.egotop`)**: Verify `hash.egotop` is present at root and strictly well-formed, recompute `compute_package_hash` over quarantine, and reject any mismatch **with zero Lua audit/execution**.
5. **Static security audit**: Run lexical/token analysis across all extracted files (**still zero Lua executed**).
6. **Sandboxed Lua 5.4 validation**: Evaluate `egotop.lua` under memory, instruction, and timeout limits.
7. **Atomic commit**: Move verified quarantine directory to `~/.config/egotop/packages/<name>-<package_hash>/` and persist `registry.toml` (`package_hash`).
8. **Fail-closed cleanup**: On any failure in Steps 1–7, remove the entire quarantine directory leaving zero partial state.

---

## 7. Standardized User Messages

- **Security rejections (`[SECURITY]`)** — reserved strictly for path traversal, limit violations, disallowed file types, and unsafe Lua capabilities:
  - `[SECURITY] Package rejected.\nReason: Invalid manifest.toml: ...`
  - `[SECURITY] Package rejected.\nReason: Archive exceeds the maximum allowed size ...`
  - `[SECURITY] Package rejected.\nReason: Unsafe Lua capability detected ...`
  - `[SECURITY] Package rejected.\nReason: Path traversal attempt detected ...`
- **Integrity / corruption errors** — non-`[SECURITY]` messages for archive corruption or missing/malformed `hash.egotop`:
  - `egotop: package is corrupted or incomplete (hash mismatch)` followed by `expected sha256:...` and `computed sha256:...`
  - `egotop: package has no hash.egotop`
  - `egotop: hash.egotop is malformed`
- **Local edit warnings (non-fatal)**:
  - `[WARN] Local modifications (EDITED ...)` in `egotop -d` and `[EDITED]` badge in `egotop -l`.

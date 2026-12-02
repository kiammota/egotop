# Typography and fonts

Egotop uses a font catalog for FIGlet-style text and supports Lua font modules, custom FIGlet `.flf` files, and built-in font rendering. The main app setting `font` selects the primary font used by the configured UI; the native typography schema also has a logo font and logo-related settings.

## Configuration fields

`egotop.config()` exposes these typography-related fields:

- `font`: primary font name (base default `ANSI Shadow`).
- `use_nerd_fonts`: boolean (base default `true`).
- `ascii_fallback`: boolean (base default `false`).
- `marquee_speed`: number (schema default `12`).

The underlying `TypographyConfig` also stores `logo_font` (default `Standard`), `logo_preset` (default `auto`), `custom_logo`, and `custom_logo_file`; these are not currently parsed as top-level options by `egotop.config()`.

## Lua font modules

Built-in Lua font modules live in `lua/fonts/`. User Lua font modules (`fonts/*.lua`) and custom FIGlet font files (`fonts/*.flf`) are supported under the user `fonts/` directory. Lua modules provide a table of character glyphs; `.flf` files use the standard FIGlet format. A font name can be resolved through the font catalog. Module implementation details belong to `src/lua/fonts.rs`, `src/runtime/pipeline.rs`, and `src/ui/typography.rs`.

Use the CLI to list available fonts:

```sh
egotop --list-fonts
```

## FIGlet in Lua animations

The Lua animation API exposes:

```lua
local lines = api.figlet("Egotop", "Standard")
```

The font argument is optional and defaults to `Standard`. The function returns a sequence of rendered text lines. It is part of the startup/programmed animation API, not a general `egotop.figlet()` function in the main configuration API.

## Limitations

The main `egotop.config()` function does not expose every field stored by the native typography schema. Do not assume that a schema field is a Lua option unless `src/lua/api.rs` parses it.

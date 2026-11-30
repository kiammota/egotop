# Input, keyboard controls, and commands

Egotop runs as a full-screen terminal interface. `TerminalGuard` enables raw mode, the alternate screen, mouse capture, and a hidden cursor; it restores terminal state when the guard is dropped and from its panic/termination recovery paths.

## Normal screen keys

| Key | Action |
| --- | --- |
| `Ctrl+C` | Quit. |
| `:` | Open the interactive command line. |
| `q` / `Q` | Quit. |
| `Esc` | Stop an active intro/transition when one is running; otherwise quit (context-dependent when a popup is open). |
| `g` / `G` or `F2` | Open the customizer on its theme tab. |
| `h` / `H` or `?` | Toggle help. |
| `r` / `R` | Refresh system metrics immediately. |
| `p` / `P` | Pause or resume animations. |
| `c` / `C` | Reload configuration/resources. |
| `m` / `M` | Cycle the view mode. |

Startup wait-for-input can use mouse, keyboard, or either, according to `egotop.wait({ trigger = ... })` and the startup settings.

## Cursor startup mode

Launch with `egotop --startup cursor` to use the cursor-position startup screen. The cursor follows mouse movement and drag events. Its input behavior is:

- A left mouse click starts the transition at the click coordinates when the configured trigger is `mouse` or `any`.
- `Enter` or `Space` starts the transition at the current cursor position.
- When the startup wait-for-input gate is enabled, any key press also releases the wait.
- `q`, `Esc`, or `Ctrl+C` exits immediately.

This is a startup interaction, not a persistent mouse-controlled layout mode. The regular dashboard does not support dragging containers to move or resize them.

## Command-line editing

Open the command line with `:`. Type a command without needing to repeat the colon if the command state already contains it. The command editor supports:

- `Enter`: execute the command.
- `Esc`: close an open completion popup, or cancel command entry when the popup is closed.
- `Tab` / `Shift+Tab`: select the next/previous completion suggestion.
- `Up` / `Down`: navigate completion/history suggestions.
- `Left` / `Right`, `Home` / `End`: move the cursor.
- `Backspace` / `Delete`: edit text.
- `Ctrl+P` / `Ctrl+N`: previous/next command history entry.

## Registered commands

The command registry in `src/command/registry.rs` defines the commands that appear in help and completion. The parser also accepts `:wq` as a quit alias, although it is not listed as a separate registry entry.

| Command | Aliases | Usage / purpose |
| --- | --- | --- |
| `:colorscheme [name]` | `:theme` | Apply a named theme; without a name, open the theme picker. |
| `:set <property> <value>` | — | Set supported runtime theme/background/border properties. |
| `:animation [action] [arg]` | `:anim` | Open animation picker or control supported scene playback. |
| `:background <action> [arg]` | `:bg` | List, select, add, remove, pause, resume, toggle, stop, or speed-scale background layers. |
| `:intro <name/set/replay/off>` | — | Play a named intro, explicitly set a name, replay, or disable the startup intro. |
| `:canvas <container-id> <name/off/pause/resume>` | — | Assign/control a container Canvas script. |
| `:border [target/style] [style/color]` | `:borders` | Change global border style, target a container/background border, or set a border glyph property. |
| `:layout [load\|mode] [name]` | — | Change view mode or load a layout preset. |
| `:container <subcommand> ...` | — | List, inspect, add, remove, set, gradient, or reset containers. |
| `:restore` | — | Restore the official default configuration and container layout, then save it. |
| `:check` | — | Run terminal compatibility diagnostics. |
| `:reload` | `:r` | Revalidate and reload watched configuration/resources. |
| `:messages` | `:msg` | View configuration history, logs, and diagnostics. |
| `:errors` | `:err` | View active validation/load errors. |
| `:help` | `:h` | Open help and keybindings. |
| `:quit` | `:q` | Quit and restore the terminal. |

## Useful command examples

```text
:colorscheme nord
:animation list
:animation pause
:animation speed 1.5
:background list
:background set matrix
:background add starfield
:background remove matrix
:intro curtains
:intro replay
:canvas system delorean
:border double
:border system ascii
:border system color #39FF88
:layout compact
:container list
:reload
```

` :animation play <name>` is for supported user scene entries; built-in intro transitions belong to `:intro <name>`. Container Canvas assignment uses `:canvas`.

The `:set` command currently recognizes background properties such as `background` and `background.transparent`, container presentation properties such as `containers.transparent` and `containers.background`, global `border.style`, and theme border glyph properties under `border.<property>`. Unknown property names are rejected with a toast.

The embedded default configuration still displays a `:write / :quit` hint in one panel, but `:write` is not a registered command in the current parser. Configuration is edited on disk and picked up by the file watcher; use `:reload` when a manual full reload is needed.

## Customizer and diagnostics views

The customizer opens with `g`/`F2` on the Themes tab. It has three tabs: Themes, Animations, and Layout. Use `Tab`/`Right` to move to the next tab, `Shift+Tab`/`Left` to move to the previous tab, `Up`/`Down` or `j`/`k` to move through items, and `Enter`/`Space` to apply or toggle the selected item. On the Animations tab, `p` previews the selected animation. Press `s` to save the current application configuration (including the current view mode and theme state) to `egotop.lua`. Press `Esc`/`q` to close.

The diagnostics window is opened by `:messages` or `:errors`. `Tab` switches the view, `Up`/`k` and `Down`/`j` scroll, and `Esc`/`q` closes it.

Egotop captures mouse input for startup and supported UI interactions, but it is not a general-purpose draggable/resizable window manager. The current container layout is defined through Lua/native layout rules rather than drag-to-move panel controls.

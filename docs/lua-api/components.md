# Components & Nodes

[← Containers & Layouts](containers.md) · [Lua API Index](README.md) · [Canvas & Drawing →](canvas.md)

Every Container owns a Canvas that tiles typed visual nodes (`LuaCanvasNode`) or hosts a Lua Canvas panel module.

## `LuaCanvasNode` (UserData)

Returned by `egotop.text()` and `egotop.animation()`.

- **Field `node.node_type`** (`string`, read-only): `"text"` or `"animation"`.
- **Method `node:type()`** -> `string`: Returns `"text"` or `"animation"`.

---

## `egotop.text(options)`

Constructs a native Rust `TextNode` with Unicode display-width-accurate wrapping, alignment, and composited colors.

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `content` | `string` | Yes | — | UTF-8 text (supports `\n`, CJK/emoji double-width cells, combining marks). |
| `alignment` / `align` | `string` | No | `"left"` | `"left"`, `"center"`, `"right"`, or `"justify"`. |
| `wrap` | `boolean` | No | `true` | Wraps lines exceeding the node's allocated width. |
| `foreground` | `table\|string` | No | Theme text | Hex color string or `{ color = "#RRGGBB", opacity = 0.0..1.0 }`. |
| `background` | `table\|string` | No | Transparent | Hex color string or `{ color = "#RRGGBB", opacity = 0.0..1.0 }`. |
| `layout` | `table` | No | Equal share | `{ weight, min_size, max_size, align / alignment }`. |

- **Returns**: `LuaCanvasNode` (`node_type == "text"`).
- **Errors**: Rejects unknown keys in `options` and `options.layout`.

```lua
egotop.text({
    content = "Egotop System Monitor\nAll systems nominal",
    alignment = "left",
    foreground = { color = "#39FF88", opacity = 1.0 },
    layout = { weight = 70, min_size = 4 },
})
```

---

## `egotop.animation(options)`

Constructs a native Rust `AnimationNode` (spinner, typewriter, frame sequence, or custom Lua panel/animation script).

| Parameter | Type | Required | Default | Description |
| :--- | :--- | :--- | :--- | :--- |
| `type` / `kind` | `string` | Yes | — | `"spinner"`, `"typewriter"`, `"frames"`, `"script"`, `"matrix"`, `"particles"`, `"scanlines"`, `"water"`, `"geometry"`. |
| `script` | `string` | Conditional | `nil` | Lua module path (e.g., `"panels.live_telemetry"` or `"delorean"`) when `type = "script"`. |
| `style` | `string` | No | `"braille"` | Spinner style (`"braille"`, `"dots"`, `"line"`, etc.). |
| `text` | `string` | No | `""` | Label or typewriter text. |
| `frames` | `table` | Conditional | `nil` | Array of frame strings when `type = "frames"`. |
| `fps` | `integer` | No | `12` | Visual update rate for this node (decoupled from input responsiveness). |
| `speed` | `number` | No | `1.0` | Speed multiplier. |
| `density` | `number` | No | `1.0` | Effect density (`0.0..=1.0`). |
| `loop` / `loop_anim` | `boolean` | No | `true` | Whether the animation repeats. |
| `color` | `string` | No | Theme primary | Foreground color. |
| `alignment` / `align` | `string` | No | `"left"` | Alignment within allocated rect. |
| `layout` | `table` | No | Equal share | `{ weight, min_size, max_size, align / alignment }`. |

- **Returns**: `LuaCanvasNode` (`node_type == "animation"`).
- **Errors**: Rejects unknown keys.

```lua
egotop.animation({
    type = "script",
    script = "panels.live_telemetry",
    fps = 6,
})
```

---

## `egotop.telemetry(fields)`

Creates a renderable built-in telemetry panel declaration backed by `lua/panels/telemetry.lua` (with automatic viewport scrolling when rows exceed height).

- **Parameters**: `fields` (`table` — 1-based array of field keys, required).
- **Supported field keys**:
  - System: `"os"`, `"host"`, `"kernel"`, `"uptime"`, `"boot_time"`, `"wm"`, `"protocol"`, `"display"`, `"terminal"`, `"shell"`
  - CPU & Load: `"cpu"`, `"topology"`, `"cpu_usage"`, `"temp"` / `"thermals"`, `"load"`, `"processes"`, `"threads"`
  - Memory & GPU: `"ram"` / `"memory"`, `"swap"`, `"gpu"`
  - Storage & Network: `"storage:<mount>"` (e.g., `"storage:/"`), `"disk_io"`, `"network"`, `"network:<iface>"` (e.g., `"network:en0"`)
  - Power & Cooling: `"battery"`, `"fans"`
- **Returns**: `table` (`{ kind = "canvas", fields = ... }` plus panel callbacks).

```lua
registry:register("sys", egotop.container({
    title = "System",
    padding = 1,
    content = egotop.telemetry({
        "os", "kernel", "uptime", "cpu", "topology",
        "cpu_usage", "temp", "ram", "swap", "gpu", "disk_io", "network", "storage:/",
    }),
}))
```

---

## `egotop.canvas(script_name)`

Creates a named Lua Canvas script declaration (`{ kind = "canvas", script = script_name }`).

- **Parameters**: `script_name` (`string`, required).
- **Returns**: `table`.

---

## `egotop.distro_logo()`

Returns a text declaration containing a default ASCII logo (`{ kind = "text", text = "    /\\\n   /__\\" }`).

- **Parameters**: none.
- **Returns**: `table`.

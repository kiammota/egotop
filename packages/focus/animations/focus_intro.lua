-- Focus — Cinematic Monochrome Startup Sequence
-- Starts in pure #050505 black, fades in a precision telemetry frame, displays
-- staged initialization diagnostics, and transitions smoothly into the dashboard.
local M = {}

local BOOT_STEPS = {
    { at = 0.10, tag = "sys.telemetry ", msg = "mounting kernel & cpu sensors" },
    { at = 0.24, tag = "mem.allocator ", msg = "calibrating page & swap counters" },
    { at = 0.38, tag = "proc.scheduler", msg = "indexing live process table" },
    { at = 0.52, tag = "net.interface ", msg = "binding rx/tx throughput probes" },
    { at = 0.66, tag = "focus.ui      ", msg = "ready" },
}

local function smoothstep(a, b, x)
    local t = math.max(0.0, math.min(1.0, (x - a) / math.max(0.0001, b - a)))
    return t * t * (3.0 - 2.0 * t)
end

local function scale_hex(canvas, hex, factor)
    local f = math.max(0.0, math.min(1.0, factor))
    if canvas.rgb_scale then
        return canvas:rgb_scale(hex, f)
    end
    return hex
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 16 or h < 8 then
        return
    end

    local t = ctx.time or 0.0
    local dur = ctx.duration or 2.4
    local p = ctx.progress or math.min(1.0, t / math.max(0.1, dur))

    local fade_in = smoothstep(0.0, 0.22, p)
    local fade_out = 1.0 - smoothstep(0.84, 1.0, p)
    local master = fade_in * fade_out

    -- 1. Pure #050505 black base fading subtly into obsidian-graphite
    local bg_bottom = scale_hex(canvas, "#151519", fade_in * (0.4 + 0.6 * fade_out))
    canvas:gradient_fill({
        axis = "vertical",
        phase = 0.0,
        z = 0.0,
        cache_tag = 505,
        stops = {
            { t = 0.00, color = "#050505" },
            { t = 0.65, color = "#070709" },
            { t = 1.00, color = bg_bottom },
        },
    })

    if master <= 0.02 then
        return
    end

    -- 2. Subtle centered frame
    local box_w = math.min(w - 4, 64)
    local box_h = math.min(h - 2, 16)
    local bx = math.floor((w - box_w) / 2)
    local by = math.floor((h - box_h) / 2)

    local border_col = scale_hex(canvas, "#34343C", master)
    local title_col = scale_hex(canvas, "#EDEDEF", master)
    local sub_col = scale_hex(canvas, "#8E8E96", master)
    local dim_col = scale_hex(canvas, "#54545C", master)

    canvas:box({
        x = bx,
        y = by,
        w = box_w,
        h = box_h,
        style = "rounded",
        color = border_col,
        bg = "#070709",
        title = " EGOTOP ",
        title_color = sub_col,
        right_title = " v0.1 ",
        right_title_color = dim_col,
        z = 1.0,
    })

    local inner_w = box_w - 4
    local ix = bx + 2
    local iy = by + 2

    -- 3. Identity header
    local brand = "F O C U S"
    local brand_x = bx + math.floor((box_w - #brand) / 2)
    canvas:text(brand_x, iy, brand, title_col, "#070709", master)

    local subtitle = "PRECISION SYSTEM TELEMETRY"
    if #subtitle <= inner_w and iy + 1 < by + box_h - 1 then
        local sx = bx + math.floor((box_w - #subtitle) / 2)
        canvas:text(sx, iy + 1, subtitle, sub_col, "#070709", master)
    end

    -- 4. Quiet monochrome harmonic oscilloscope
    local wave_y = iy + 3
    if wave_y + 1 < by + box_h - 3 and inner_w >= 16 then
        local pts = {}
        local n_pts = math.min(64, inner_w)
        for i = 1, n_pts do
            local u = (i - 1) / math.max(1, n_pts - 1)
            local env = math.sin(u * math.pi)
            local s = 0.5 + 0.35 * math.sin(u * 12.0 - t * 5.0) * env + 0.12 * math.cos(u * 23.0 + t * 3.0) * env
            pts[i] = math.max(0.0, math.min(1.0, s * master))
        end
        canvas:plot({
            x = ix,
            y = wave_y,
            w = inner_w,
            h = 2,
            values = pts,
            min = 0.0,
            max = 1.0,
            mode = "braille_line",
            gradient = { dim_col, sub_col, title_col },
            bg = "#070709",
            z = 1.2,
        })
    end

    -- 5. Staged technical boot log lines
    local log_start_y = wave_y + 3
    local max_logs = math.max(0, (by + box_h - 3) - log_start_y)
    for idx = 1, math.min(#BOOT_STEPS, max_logs) do
        local step = BOOT_STEPS[idx]
        if p >= step.at then
            local local_p = smoothstep(step.at, step.at + 0.14, p)
            local full_msg = step.msg
            local shown_len = math.max(1, math.floor(#full_msg * local_p + 0.5))
            local shown_msg = string.sub(full_msg, 1, shown_len)
            local row_y = log_start_y + idx - 1
            local prefix = string.format("[%04.2f] %s :: ", step.at * dur, step.tag)
            local line = prefix .. shown_msg
            if #line > inner_w then
                line = string.sub(line, 1, inner_w)
            end
            local msg_col = (idx == #BOOT_STEPS and local_p > 0.8) and title_col or sub_col
            canvas:text(ix, row_y, prefix, dim_col, "#070709", master)
            local rem_w = math.max(0, inner_w - #prefix)
            if rem_w > 0 then
                canvas:text(ix + #prefix, row_y, string.sub(shown_msg, 1, rem_w), msg_col, "#070709", master)
            end
        end
    end

    -- 6. Precision progress bar at bottom of frame
    local bar_y = by + box_h - 2
    if bar_y > iy and inner_w >= 10 then
        local fill_ratio = smoothstep(0.05, 0.88, p)
        canvas:bar({
            x = ix,
            y = bar_y,
            w = inner_w,
            ratio = fill_ratio,
            filled_char = "━",
            empty_char = "─",
            gradient = { dim_col, sub_col, title_col },
            empty_color = scale_hex(canvas, "#1E1E24", master),
            bg = "#070709",
            z = 1.3,
        })
    end
end

return M

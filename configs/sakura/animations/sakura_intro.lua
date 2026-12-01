-- Egotop — Sakura Twilight Startup Intro (100% Composed in Lua)
-- Runs once at startup for the configured duration_ms, then transitions cleanly into the dashboard.
-- Uses strictly domain-agnostic canvas primitives (gradient_fill, radial_field, scatter_points,
-- shaded_ellipsoid, particle_field, text).

local M = {}

local TITLE_ART = {
    "   _____ ___    __ ____  ______  ___  ",
    "  / ___//   |  / //_/ / / / __ \\/   | ",
    "  \\__ \\/ /| | / ,< / / / / /_/ / /| | ",
    " ___/ / ___ |/ /| / /_/ / _, _/ ___ | ",
    "/____/_/  |_/_/ |_\\____/_/ |_/_/  |_| ",
}

local function smoothstep(a, b, x)
    local t = math.max(0.0, math.min(1.0, (x - a) / math.max(0.0001, b - a)))
    return t * t * (3.0 - 2.0 * t)
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 12 or h < 6 then
        return
    end

    local t = ctx.time or 0.0
    local dur = ctx.duration or 2.4
    local p = ctx.progress or math.min(1.0, t / math.max(0.1, dur))

    -- Smooth fade-in (0..0.28) and gentle dissolve-out (0.78..1.0)
    local intro_in = smoothstep(0.0, 0.28, p)
    local intro_out = 1.0 - smoothstep(0.80, 1.0, p)
    local intensity = intro_in * intro_out

    canvas:set_light({
        direction = { x = -0.65, y = -0.55, z = 0.52 },
        ambient = 0.25,
        intensity = 0.9 + 0.2 * intro_in,
        color = "#FFE8D8",
    })

    -- 1. Twilight gradient backdrop
    canvas:gradient_fill({
        axis = "vertical",
        phase = 0.04 * (1.0 - intro_in),
        z = 0.0,
        cache_tag = 202,
        stops = {
            { t = 0.00, color = "#090716" },
            { t = 0.45, color = "#24143C" },
            { t = 0.80, color = "#6C325C" },
            { t = 1.00, color = "#A85E7E" },
        },
    })

    -- 2. Expanding central radial glow
    canvas:radial_field({
        u = 0.50,
        v = 0.46,
        radius = 0.035 + 0.055 * intro_in,
        halo_radius = 0.14 + 0.28 * intro_in,
        aspect = 1.9,
        inner_color = "#FFEAF4",
        outer_color = "#DF92B8",
        halo_color = "#E892B8",
        halo_strength = 0.38 * intensity,
        noise_scale = 34.0,
        z = 0.2,
        ramp = " .:-=+*",
    })

    -- 3. Twinkling background points
    canvas:scatter_points({
        time = t,
        count = 64,
        seed = 23,
        u_min = 0.0,
        u_max = 1.0,
        v_min = 0.04,
        v_max = 0.92,
        pulse_speed = 2.6,
        threshold = 0.32,
        z = 0.3,
        color = "#FCE8F6",
        glyphs = { ",", ".", "+", "*" },
    })

    -- 4. Framing volumetric blossom clouds drifting gently outward as the intro opens
    local spread = 0.10 + 0.18 * smoothstep(0.15, 0.95, p)
    local clouds = {
        { u = 0.50 - spread, v = 0.28, rx = 0.14, ry = 0.08, z = 0.6 },
        { u = 0.50 + spread, v = 0.28, rx = 0.14, ry = 0.08, z = 0.6 },
        { u = 0.50 - spread * 1.15, v = 0.70, rx = 0.13, ry = 0.07, z = 0.6 },
        { u = 0.50 + spread * 1.15, v = 0.70, rx = 0.13, ry = 0.07, z = 0.6 },
    }
    for i = 1, #clouds do
        local c = clouds[i]
        canvas:shaded_ellipsoid({
            u = c.u,
            v = c.v,
            rx = c.rx * intro_in,
            ry = c.ry * intro_in,
            z = c.z,
            occlusion = 0.82,
            density = 0.85,
            noise_seed = i * 3,
            noise_phase = t * 0.9,
            palette = { "#3D1844", "#9E4074", "#E684B0", "#FFE6F2" },
            ramp = ".,:;-~=+*#",
            bg_blend = 0.22,
        })
    end

    -- 5. Sweeping burst of drifting ASCII petals across the intro canvas
    canvas:particle_field({
        time = t,
        count = 88,
        seed = 77,
        vx = -0.22,
        vy = 0.09,
        osc_ax = 0.025,
        osc_ay = 0.012,
        osc_fx = 2.0,
        osc_fy = 2.5,
        z_min = 0.8,
        z_max = 2.2,
        palette = { "#FFE6F2", "#F7A8C6", "#E078A6" },
        glyphs = { ".", ",", "'", "*", "+", "~" },
        far_glyphs = { ".", "," },
    })

    -- 6. Centered Sakura ASCII title & progress bar
    if intensity > 0.08 then
        local cy = math.floor(h / 2)
        if w >= 42 and h >= 12 then
            local start_y = cy - 3
            for i = 1, #TITLE_ART do
                local line = TITLE_ART[i]
                local reveal_chars = math.floor(#line * smoothstep(0.08 + i * 0.04, 0.45 + i * 0.04, p) + 0.5)
                if reveal_chars > 0 then
                    local x = math.max(0, math.floor((w - #line) / 2))
                    local col = (i <= 2) and "#FFE8F4" or ((i <= 4) and "#F7A8C6" or "#D882B0")
                    canvas:text(x, start_y + i - 1, string.sub(line, 1, reveal_chars), col)
                end
            end
        else
            local lbl = "✿ SAKURA TWILIGHT ✿"
            local x = math.max(0, math.floor((w - #lbl) / 2))
            canvas:text(x, cy - 1, lbl, "#FFE8F4")
        end

        local sub = "Egotop · Twilight Telemetry"
        local sx = math.max(0, math.floor((w - #sub) / 2))
        local sy = math.min(h - 3, cy + 3)
        canvas:text(sx, sy, sub, "#D9B8D4")

        -- Crisp animated loading/intro progress bar
        local bar_w = math.min(28, math.max(10, w - 12))
        local filled = math.floor(bar_w * p + 0.5)
        local bar_str = string.rep("━", filled) .. string.rep("─", math.max(0, bar_w - filled))
        local bx = math.max(0, math.floor((w - bar_w) / 2))
        local by = math.min(h - 2, sy + 2)
        canvas:text(bx, by, bar_str, "#F7A8C4")
    end
end

return M

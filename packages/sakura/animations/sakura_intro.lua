-- Egotop — Sakura Twilight Startup Intro (100% Composed in Lua)
-- Showcases Egotop's domain-agnostic Canvas primitives: gradient_fill, radial_field,
-- scatter_points, shaded_ellipsoid, particle_field, canvas:plot (mirrored Braille harmonic wave),
-- canvas:box (ornamental reveal frame), and canvas:bar (gradient progress meter).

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

    local intro_in = smoothstep(0.0, 0.26, p)
    local intro_out = 1.0 - smoothstep(0.82, 1.0, p)
    local intensity = intro_in * intro_out

    canvas:set_light({
        direction = { x = -0.65, y = -0.55, z = 0.52 },
        ambient = 0.25,
        intensity = 0.92 + 0.22 * intro_in,
        color = "#FFE8D8",
    })

    -- 1. Twilight sky backdrop
    canvas:gradient_fill({
        axis = "vertical",
        phase = 0.05 * (1.0 - intro_in),
        z = 0.0,
        cache_tag = 202,
        stops = {
            { t = 0.00, color = "#090716" },
            { t = 0.42, color = "#24143C" },
            { t = 0.78, color = "#6C325C" },
            { t = 1.00, color = "#B06484" },
        },
    })

    -- 2. Expanding central moonlight bloom
    canvas:radial_field({
        u = 0.50,
        v = 0.46,
        radius = 0.032 + 0.060 * intro_in,
        halo_radius = 0.15 + 0.30 * intro_in,
        aspect = 1.9,
        inner_color = "#FFF0F6",
        outer_color = "#E496BC",
        halo_color = "#E892B8",
        halo_strength = 0.42 * intensity,
        noise_scale = 34.0,
        z = 0.2,
        ramp = " .:-=+*",
    })

    -- 3. Twinkling starfield
    canvas:scatter_points({
        time = t,
        count = 68,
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

    -- 4. Mirrored Braille harmonic ribbon behind the title (agnostic canvas:plot!)
    if intensity > 0.05 and h >= 10 then
        local wave_h = math.min(6, math.max(3, math.floor(h * 0.24)))
        local wave_y = math.max(1, math.floor((h - wave_h) / 2))
        local samples = {}
        local n_pts = math.min(96, math.max(24, w))
        for i = 1, n_pts do
            local u = (i - 1) / math.max(1, n_pts - 1)
            local env = math.sin(u * math.pi)
            local v = (0.45 + 0.35 * math.sin(u * 14.0 - t * 4.5) + 0.20 * math.cos(u * 29.0 + t * 2.8))
            samples[i] = math.max(0.0, env * v * intensity)
        end
        canvas:plot({
            x = 2,
            y = wave_y,
            w = math.max(4, w - 4),
            h = wave_h,
            values = samples,
            min = 0.0,
            max = 1.0,
            mode = "braille_mirror",
            gradient = { "#5A2A5E", "#C8649C", "#F7A8C6", "#FFE8F4" },
            z = 0.45,
        })
    end

    -- 5. Parting volumetric sakura blossom clouds
    local spread = 0.08 + 0.22 * smoothstep(0.12, 0.95, p)
    local clouds = {
        { u = 0.50 - spread, v = 0.26, rx = 0.14, ry = 0.08, z = 0.6 },
        { u = 0.50 + spread, v = 0.26, rx = 0.14, ry = 0.08, z = 0.6 },
        { u = 0.50 - spread * 1.15, v = 0.72, rx = 0.13, ry = 0.07, z = 0.6 },
        { u = 0.50 + spread * 1.15, v = 0.72, rx = 0.13, ry = 0.07, z = 0.6 },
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

    -- 6. Sweeping burst of drifting petals
    canvas:particle_field({
        time = t,
        count = 96,
        seed = 77,
        vx = -0.24,
        vy = 0.09,
        osc_ax = 0.028,
        osc_ay = 0.012,
        osc_fx = 2.0,
        osc_fy = 2.5,
        z_min = 0.8,
        z_max = 2.2,
        palette = { "#FFE6F2", "#F7A8C6", "#E078A6" },
        glyphs = { ".", ",", "'", "*", "+", "~" },
        far_glyphs = { ".", "," },
    })

    -- 7. Ornamental centered frame (canvas:box), Sakura ASCII title & gradient bar (canvas:bar)
    if intensity > 0.08 then
        local cy = math.floor(h / 2)
        if w >= 48 and h >= 14 then
            local box_w = math.min(46, w - 4)
            local box_h = 11
            local bx = math.floor((w - box_w) / 2)
            local by = math.max(1, cy - 5)
            canvas:box({
                x = bx,
                y = by,
                w = box_w,
                h = box_h,
                style = "rounded",
                color = "#C86C9E",
                title = " ✿ SAKURA TWILIGHT ",
                title_color = "#FFE8F4",
                right_title = string.format(" %d%% ", math.floor(p * 100 + 0.5)),
                right_title_color = "#F8D090",
                footer = " Egotop · Twilight Telemetry ",
                footer_color = "#D9B8D4",
                z = 2.4,
            })
            local start_y = by + 2
            for i = 1, #TITLE_ART do
                local line = TITLE_ART[i]
                local reveal_chars = math.floor(#line * smoothstep(0.06 + i * 0.04, 0.44 + i * 0.04, p) + 0.5)
                if reveal_chars > 0 then
                    local x = math.max(bx + 2, math.floor((w - #line) / 2))
                    local col = (i <= 2) and "#FFE8F4" or ((i <= 4) and "#F7A8C6" or "#D882B0")
                    canvas:text(x, start_y + i - 1, string.sub(line, 1, reveal_chars), col)
                end
            end
            canvas:bar({
                x = bx + 4,
                y = by + box_h - 3,
                w = box_w - 8,
                ratio = p,
                filled_char = "━",
                empty_char = "─",
                gradient = { "#9E4074", "#F7A8C6", "#F8D090", "#FFE8F4" },
                empty_color = "#4B2C52",
                z = 2.5,
            })
        else
            local lbl = "✿ SAKURA TWILIGHT ✿"
            local x = math.max(0, math.floor((w - #lbl) / 2))
            canvas:text(x, cy - 1, lbl, "#FFE8F4")
            local bar_w = math.min(26, math.max(10, w - 8))
            canvas:bar({
                x = math.max(0, math.floor((w - bar_w) / 2)),
                y = math.min(h - 2, cy + 1),
                w = bar_w,
                ratio = p,
                filled_char = "━",
                empty_char = "─",
                gradient = { "#9E4074", "#F7A8C6", "#FFE8F4" },
                empty_color = "#4B2C52",
                z = 2.5,
            })
        end
    end
end

return M

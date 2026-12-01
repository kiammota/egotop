-- Egotop — High-Density Volumetric ASCII Sakura Landscape
-- Powered natively by Egotop's Rust ASCII scene engine (3D directional lighting,
-- ambient occlusion, continuous wind field, Z-buffer occlusion, static sky cache,
-- and multi-depth coherent particle physics).

local M = {}

function M.init(ctx)
    ctx.state.speed = (ctx.options and ctx.options.speed) or 1.0
    ctx.state.density = (ctx.options and ctx.options.density) or 0.9
end

function M.update(dt, t, ctx)
    -- All motion is driven smoothly and deterministically by ctx.time and the native WindField.
    ctx.state.elapsed = (ctx.state.elapsed or 0) + dt
end

function M.render(canvas, ctx)
    local t = ctx.time * (ctx.state.speed or 1.0)
    local density = ctx.state.density or 0.9

    -- 1. Dynamic directional moonlight (gently breathing intensity & subtle angle shift)
    local light_pulse = 0.98 + 0.08 * math.sin(t * 0.35)
    canvas:set_light({
        dir = { -0.72 + 0.05 * math.sin(t * 0.2), -0.58, 0.44 },
        ambient = 0.26,
        intensity = light_pulse,
        color = "#FFE8D8",
        indirect = "#9A5286",
    })

    -- 2. Continuous spatio-temporal twilight breeze (sways trunk, boughs, canopy & petals coherently)
    canvas:set_wind({
        speed = 0.95,
        strength = 0.014,
        gust = 0.48,
        direction = -1.0,
    })

    -- 3. Cached atmospheric ASCII twilight sky, sculpted ASCII moon, mist ribbons & stars
    canvas:ascii_sky({
        time = t,
        top = "#0D0B1F",
        mid = "#2A1844",
        horizon = "#7E3C66",
        glow = "#C97E96",
        moon = { u = 0.16, v = 0.18, radius = 0.044, halo = 0.22 },
        stars = 54,
        mist = true,
    })

    -- 4. Distant Mount Fuji silhouette with crisp snow cap & atmospheric haze
    canvas:ascii_mountain({
        seed = 1,
        base_y = 0.72,
        peak_u = 0.42,
        peak_height = 0.26,
        peak_width = 5.5,
        snow_line = 0.56,
        z = 0.40,
        color = "#281B3F",
        ridge_color = "#5A4078",
        snow_color = "#EAE0F0",
        density = 0.72,
    })

    -- 5. Mid-distance rolling Japanese hills creating parallax depth
    canvas:ascii_mountain({
        seed = 7,
        base_y = 0.80,
        peak_u = 0.18,
        peak_height = 0.11,
        peak_width = 4.2,
        z = 0.65,
        color = "#201736",
        ridge_color = "#433060",
        density = 0.78,
    })

    -- 6. Foreground hillside rising on the right to anchor the Sakura roots
    canvas:ascii_ground({
        base_y = 0.87,
        right_rise = 0.09,
        z = 0.90,
        color = "#162925",
        highlight = "#395D4C",
        grass_density = 0.70,
    })

    -- 7. High-density 3D-shaded volumetric ASCII Sakura tree (trunk, boughs & 3-plane canopy)
    canvas:ascii_sakura_tree({
        time = t,
        root_u = 0.85,
        root_v = 0.98,
        scale = 1.0,
        sway = 1.0,
        z_base = 2.0,
        bark_dark = "#1F111A",
        bark_mid = "#4E2D3A",
        bark_lit = "#8C5B6C",
        blossom_shadow = "#421B46",
        blossom_mid = "#B24A80",
        blossom_pink = "#EC8CB6",
        blossom_lit = "#FFE6F2",
    })

    -- 8. Multi-depth drifting ASCII cherry blossom petals & wind motes (behind & in front of tree)
    local petal_count = math.floor(78 * density + 0.5)
    canvas:ascii_particles({
        time = t,
        count = petal_count,
        seed = 108,
        palette = { "#FFE6F2", "#F7A8C6", "#E078A6", "#C45E90" },
        glyphs = { ".", ",", "'", "*", "+", "~" },
        z_min = 0.55,
        z_max = 4.60,
    })
end

return M

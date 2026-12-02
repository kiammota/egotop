-- Egotop — Sakura Twilight Landscape with 3-Tier Chinese/East-Asian Pagoda (100% Composed in Lua)
-- Composed purely in Lua from Egotop's domain-agnostic canvas primitives:
-- twilight sky, moon & halo, twinkling stars, wispy twilight clouds, Mount Fuji with snow ridges,
-- misty layered foothills, shimmering lake with lantern reflections, 3-tier curved-eave pagoda
-- with crimson timber beams, glowing windows, finial spire & stone stairs, sculpted Sakura tree,
-- lakeside rocks/foliage, and multi-depth drifting petals.

local M = {}

local RU, RV = 0.85, 0.98
local BARK_RAMP = "M%#H=;:|"
local BLOSSOM_RAMP = ".,:;-~=+*#%@"
local BLOSSOM_PALETTE = { "#421B46", "#B24A80", "#EC8CB6", "#FFE6F2" }

-- Right-side Sakura tree geometry (normalized coordinates + flex weights)
local BRANCH_SEGMENTS = {
    -- Flared roots
    { u0 = RU - 0.050, v0 = RV + 0.01, u1 = RU - 0.008, v1 = RV - 0.07, r0 = 0.010, r1 = 0.022, z = 2.20, flex = 0.02 },
    { u0 = RU + 0.048, v0 = RV + 0.01, u1 = RU + 0.012, v1 = RV - 0.07, r0 = 0.010, r1 = 0.022, z = 2.20, flex = 0.02 },
    -- Irregular curved main trunk
    { u0 = RU + 0.004, v0 = RV,        u1 = RU - 0.004, v1 = RV - 0.16, r0 = 0.026, r1 = 0.021, z = 2.30, flex = 0.08 },
    { u0 = RU - 0.004, v0 = RV - 0.16, u1 = RU - 0.018, v1 = RV - 0.33, r0 = 0.021, r1 = 0.016, z = 2.35, flex = 0.22 },
    { u0 = RU - 0.018, v0 = RV - 0.33, u1 = RU - 0.036, v1 = RV - 0.48, r0 = 0.016, r1 = 0.011, z = 2.40, flex = 0.42 },
    -- Sweeping primary left bough
    { u0 = RU - 0.016, v0 = RV - 0.31, u1 = RU - 0.125, v1 = RV - 0.43, r0 = 0.013, r1 = 0.008, z = 2.55, flex = 0.60 },
    { u0 = RU - 0.125, v0 = RV - 0.43, u1 = RU - 0.255, v1 = RV - 0.51, r0 = 0.008, r1 = 0.004, z = 2.60, flex = 0.85 },
    { u0 = RU - 0.255, v0 = RV - 0.51, u1 = RU - 0.355, v1 = RV - 0.55, r0 = 0.004, r1 = 0.002, z = 2.62, flex = 1.00 },
    -- Secondary lower-left bough
    { u0 = RU - 0.095, v0 = RV - 0.40, u1 = RU - 0.205, v1 = RV - 0.41, r0 = 0.006, r1 = 0.003, z = 2.65, flex = 0.78 },
    -- Upper-left crown limb
    { u0 = RU - 0.032, v0 = RV - 0.46, u1 = RU - 0.135, v1 = RV - 0.63, r0 = 0.010, r1 = 0.005, z = 2.50, flex = 0.82 },
    { u0 = RU - 0.135, v0 = RV - 0.63, u1 = RU - 0.245, v1 = RV - 0.72, r0 = 0.005, r1 = 0.002, z = 2.52, flex = 1.00 },
    -- Central apex limb
    { u0 = RU - 0.035, v0 = RV - 0.48, u1 = RU - 0.055, v1 = RV - 0.71, r0 = 0.009, r1 = 0.004, z = 2.48, flex = 0.90 },
    { u0 = RU - 0.055, v0 = RV - 0.71, u1 = RU - 0.095, v1 = RV - 0.81, r0 = 0.004, r1 = 0.002, z = 2.50, flex = 1.05 },
    -- Right overhanging boughs
    { u0 = RU - 0.014, v0 = RV - 0.34, u1 = RU + 0.075, v1 = RV - 0.47, r0 = 0.011, r1 = 0.006, z = 2.52, flex = 0.62 },
    { u0 = RU + 0.075, v0 = RV - 0.47, u1 = RU + 0.135, v1 = RV - 0.54, r0 = 0.006, r1 = 0.003, z = 2.55, flex = 0.85 },
    { u0 = RU - 0.028, v0 = RV - 0.48, u1 = RU + 0.048, v1 = RV - 0.66, r0 = 0.008, r1 = 0.003, z = 2.46, flex = 0.85 },
}

-- 3-plane volumetric Sakura canopy clusters (right tree + flanking blossoms near pagoda)
local CANOPY_CLUSTERS = {
    -- Back shadow plane
    { u = RU - 0.08, v = RV - 0.58, rx = 0.16, ry = 0.12, z = 1.85, ph = 0.3, ao = 0.38, den = 0.92 },
    { u = RU - 0.22, v = RV - 0.54, rx = 0.14, ry = 0.10, z = 1.90, ph = 1.1, ao = 0.44, den = 0.88 },
    { u = RU + 0.05, v = RV - 0.56, rx = 0.13, ry = 0.11, z = 1.88, ph = 2.0, ao = 0.36, den = 0.90 },
    { u = RU - 0.14, v = RV - 0.72, rx = 0.15, ry = 0.11, z = 1.95, ph = 0.8, ao = 0.52, den = 0.88 },
    { u = RU - 0.02, v = RV - 0.74, rx = 0.14, ry = 0.10, z = 1.92, ph = 2.7, ao = 0.48, den = 0.88 },
    -- Mid structural plane
    { u = RU - 0.33, v = RV - 0.56, rx = 0.11, ry = 0.075, z = 2.42, ph = 1.6, ao = 0.78, den = 0.86 },
    { u = RU - 0.24, v = RV - 0.64, rx = 0.13, ry = 0.090, z = 2.45, ph = 0.5, ao = 0.82, den = 0.92 },
    { u = RU - 0.17, v = RV - 0.47, rx = 0.12, ry = 0.075, z = 2.38, ph = 2.3, ao = 0.62, den = 0.86 },
    { u = RU - 0.06, v = RV - 0.63, rx = 0.14, ry = 0.095, z = 2.44, ph = 3.1, ao = 0.74, den = 0.92 },
    { u = RU + 0.08, v = RV - 0.63, rx = 0.12, ry = 0.090, z = 2.40, ph = 1.9, ao = 0.66, den = 0.90 },
    { u = RU + 0.11, v = RV - 0.50, rx = 0.11, ry = 0.075, z = 2.42, ph = 4.1, ao = 0.58, den = 0.86 },
    -- Foreground sunlit crown
    { u = RU - 0.19, v = RV - 0.76, rx = 0.11, ry = 0.072, z = 2.86, ph = 0.9, ao = 0.96, den = 0.92 },
    { u = RU - 0.08, v = RV - 0.81, rx = 0.13, ry = 0.078, z = 2.92, ph = 1.8, ao = 1.00, den = 0.94 },
    { u = RU + 0.04, v = RV - 0.76, rx = 0.11, ry = 0.075, z = 2.84, ph = 2.9, ao = 0.86, den = 0.90 },
    { u = RU - 0.29, v = RV - 0.48, rx = 0.095, ry = 0.060, z = 2.90, ph = 3.6, ao = 0.84, den = 0.84 },
    { u = RU - 0.12, v = RV - 0.53, rx = 0.095, ry = 0.062, z = 2.82, ph = 1.4, ao = 0.76, den = 0.84 },
    -- Flanking low sakura blossom bushes framing the pagoda on the left promontory
    { u = 0.08, v = 0.78, rx = 0.085, ry = 0.055, z = 1.68, ph = 2.1, ao = 0.72, den = 0.82 },
    { u = 0.34, v = 0.77, rx = 0.075, ry = 0.048, z = 1.66, ph = 3.4, ao = 0.78, den = 0.80 },
}

-- Draws a detailed 3-tier Chinese / East-Asian Pagoda on the left lakeside promontory
-- using strictly domain-agnostic primitives (poly_uv, line_uv, braille_dot, put_z, shaded_ellipsoid).
local function draw_pagoda(canvas, w, h, t)
    if w < 44 or h < 16 then
        return
    end

    local cx = 0.21          -- horizontal center (left-of-Fuji golden ratio composition)
    local base_v = 0.80      -- stone terrace level
    local z_base = 1.35      -- in front of hills/lake (0.78) and behind foreground Sakura tree (2.2+)

    local roof_dark = "#1F2638"
    local roof_mid = "#35415C"
    local roof_lit = "#6E80A4"
    local beam_red = "#B8353F"
    local beam_hi = "#E05B62"
    local wall_ivory = "#E6D5CE"
    local wall_shade = "#B89FA6"
    local stone_dark = "#2D2A3C"
    local stone_mid = "#4D4862"
    local stone_lit = "#7E7896"
    local lantern_pulse = 0.84 + 0.16 * math.sin(t * 2.2)
    local win_glow = canvas:rgb_scale("#FFD88C", lantern_pulse)
    local win_core = canvas:rgb_scale("#FFF2C8", lantern_pulse)

    local function to_cell(u, v)
        return math.floor(u * (w - 1) + 0.5), math.floor(v * (h - 1) + 0.5)
    end

    local function fill_rect_uv(u0, v0, u1, v1, z, ch, fg, bg)
        local x0, y0 = to_cell(u0, v0)
        local x1, y1 = to_cell(u1, v1)
        if x0 > x1 then x0, x1 = x1, x0 end
        if y0 > y1 then y0, y1 = y1, y0 end
        for y = y0, y1 do
            for x = x0, x1 do
                canvas:put_z(x, y, z, ch, fg, bg, 1.0)
            end
        end
    end

    -- 1. Stone foundation terrace + descending stone stairway toward the lake rocks
    fill_rect_uv(cx - 0.082, base_v, cx + 0.082, base_v + 0.036, z_base, "▓", stone_mid, stone_dark)
    local sx0, sy0 = to_cell(cx - 0.082, base_v)
    local sx1, _ = to_cell(cx + 0.082, base_v)
    for x = sx0, sx1 do
        canvas:put_z(x, sy0, z_base + 0.02, "▀", stone_lit, stone_dark, 1.0)
    end

    -- Descending stone staircase (angled slightly left-downward toward foreground rocks)
    for step = 0, 5 do
        local frac = step / 5.0
        local su_c = cx - 0.028 - frac * 0.042
        local sw = 0.036 + frac * 0.018
        local sv = base_v + 0.034 + frac * 0.095
        local lx, ly = to_cell(su_c - sw * 0.5, sv)
        local rx, _ = to_cell(su_c + sw * 0.5, sv)
        for x = lx, rx do
            local ch = (step % 2 == 0) and "═" or "─"
            local col = (step % 2 == 0) and stone_lit or stone_mid
            canvas:put_z(x, ly, z_base + 0.14, ch, col, stone_dark, 1.0)
        end
    end

    -- 2. Three stacked pagoda tiers (ground -> middle -> upper) with curved upturned eaves
    local tiers = {
        { half_w = 0.068, roof_w = 0.115, v_bot = base_v,        v_top = base_v - 0.095, roof_h = 0.048, cols = 4 },
        { half_w = 0.052, roof_w = 0.094, v_bot = base_v - 0.130, v_top = base_v - 0.212, roof_h = 0.044, cols = 4 },
        { half_w = 0.038, roof_w = 0.076, v_bot = base_v - 0.244, v_top = base_v - 0.312, roof_h = 0.044, cols = 3 },
    }

    for idx = 1, #tiers do
        local tr = tiers[idx]
        local zt = z_base + idx * 0.04

        -- Ivory shoji wall core
        fill_rect_uv(cx - tr.half_w, tr.v_top, cx + tr.half_w, tr.v_bot, zt, "▒", wall_ivory, wall_shade)

        -- Glowing paper-lantern window(s) in the center of each tier
        local win_hw = tr.half_w * 0.34
        local win_vt = tr.v_top + (tr.v_bot - tr.v_top) * 0.28
        local win_vb = tr.v_bot - (tr.v_bot - tr.v_top) * 0.18
        fill_rect_uv(cx - win_hw, win_vt, cx + win_hw, win_vb, zt + 0.015, "▓", win_core, win_glow)

        -- Crimson lacquered timber columns & horizontal lintels
        local x_l, y_t = to_cell(cx - tr.half_w, tr.v_top)
        local x_r, y_b = to_cell(cx + tr.half_w, tr.v_bot)
        for c = 0, tr.cols - 1 do
            local cu = (cx - tr.half_w) + (2 * tr.half_w) * (c / math.max(1, tr.cols - 1))
            local col_x, _ = to_cell(cu, tr.v_top)
            for y = y_t, y_b do
                canvas:put_z(col_x, y, zt + 0.025, "┃", (c == 0) and beam_hi or beam_red, nil, 1.0)
            end
        end
        -- Balcony railing along bottom of each tier
        for x = x_l - 1, x_r + 1 do
            local rail_ch = ((x - x_l) % 2 == 0) and "┼" or "─"
            canvas:put_z(x, y_b, zt + 0.03, rail_ch, beam_hi, nil, 1.0)
        end
        -- Top crimson eaves beam under roof
        for x = x_l, x_r do
            canvas:put_z(x, y_t, zt + 0.03, "━", beam_red, nil, 1.0)
        end

        -- Sweeping curved upturned slate roof (filled polygon + Braille upturned eave tips)
        local r_bot = tr.v_top
        local r_top = tr.v_top - tr.roof_h
        local r_tip_v = r_bot - tr.roof_h * 0.32
        local inner_top_w = tr.half_w * 0.58

        -- Fill roof silhouette row by row with concave curve & ribbed tile shading
        local _, ry0 = to_cell(cx, r_top)
        local _, ry1 = to_cell(cx, r_bot)
        local rows = math.max(1, ry1 - ry0)
        for y = ry0, ry1 do
            local frac = (y - ry0) / rows
            -- Concave flare toward eaves
            local curve = frac * frac
            local hw = inner_top_w * (1.0 - frac) + tr.roof_w * (0.25 * frac + 0.75 * curve)
            local rx_l, _ = to_cell(cx - hw, r_bot)
            local rx_r, _ = to_cell(cx + hw, r_bot)
            for x = rx_l, rx_r do
                local side = (x - rx_l) / math.max(1, rx_r - rx_l)
                local col = (side < 0.32) and roof_lit or ((side < 0.72) and roof_mid or roof_dark)
                local ch
                if y == ry0 then
                    ch = "▄"
                elseif y == ry1 then
                    ch = ((x % 2 == 0) and "▀" or "▄")
                else
                    ch = ((x % 3 == 0) and "║" or "▓")
                end
                canvas:put_z(x, y, zt + 0.04, ch, col, roof_dark, 1.0)
            end
        end

        -- Crisp upturned eave wing tips using 2x4 Braille subpixel dots!
        local eave_l_x, eave_y = to_cell(cx - tr.roof_w, r_bot)
        local eave_r_x, _ = to_cell(cx + tr.roof_w, r_bot)
        local _, tip_y = to_cell(cx, r_tip_v)
        for step = 0, 5 do
            local f = step / 5.0
            local lsx = (eave_l_x * 2) - step
            local rsx = (eave_r_x * 2) + step
            local sy = math.floor((eave_y * 4) - (eave_y - tip_y) * 4 * (f * f) + 0.5)
            canvas:braille_dot(lsx, sy, roof_lit, nil, zt + 0.05)
            canvas:braille_dot(lsx, sy + 1, beam_hi, nil, zt + 0.045)
            canvas:braille_dot(rsx, sy, roof_mid, nil, zt + 0.05)
            canvas:braille_dot(rsx, sy + 1, beam_red, nil, zt + 0.045)
        end
    end

    -- 3. Tall ornate finial spire (sorin) crowning the 3rd tier
    local top_tier = tiers[3]
    local spire_bot_v = top_tier.v_top - top_tier.roof_h
    local spire_top_v = spire_bot_v - 0.115
    local sp_x, sp_y0 = to_cell(cx, spire_top_v)
    local _, sp_y1 = to_cell(cx, spire_bot_v)
    for y = sp_y0, sp_y1 do
        local frac = (y - sp_y0) / math.max(1, sp_y1 - sp_y0)
        local ch = (y == sp_y0) and "✦" or ((y % 2 == 0) and "╫" or "│")
        local col = (frac < 0.25) and "#FFECC0" or ((frac < 0.65) and roof_lit or roof_mid)
        canvas:put_z(sp_x, y, z_base + 0.20, ch, col, nil, 1.0)
    end

    -- 4. Warm golden lantern shimmer reflected vertically on the lake surface
    local ref_x, ref_y0 = to_cell(cx + 0.03, 0.77)
    local _, ref_y1 = to_cell(cx + 0.03, 0.85)
    for y = ref_y0, ref_y1 do
        local sway = math.floor(math.sin(t * 2.4 + y * 1.7) * 1.4 + 0.5)
        local span = math.max(1, 2 - math.floor((y - ref_y0) / 2))
        for dx = -span, span do
            canvas:put_z(ref_x + sway + dx, y, 0.84, "~", win_glow, nil, 0.65)
        end
    end

    -- 5. Foreground riverside rocks anchoring the pagoda stairs
    local rocks = {
        { u = cx - 0.11, v = 0.89, rx = 0.042, ry = 0.028 },
        { u = cx - 0.04, v = 0.91, rx = 0.048, ry = 0.030 },
        { u = cx + 0.05, v = 0.90, rx = 0.052, ry = 0.032 },
        { u = cx + 0.12, v = 0.92, rx = 0.040, ry = 0.025 },
    }
    for i = 1, #rocks do
        local rk = rocks[i]
        canvas:shaded_ellipsoid({
            u = rk.u,
            v = rk.v,
            rx = rk.rx,
            ry = rk.ry,
            z = 1.55 + i * 0.01,
            occlusion = 0.65,
            density = 0.88,
            noise_seed = 40 + i,
            noise_phase = 0.0,
            palette = { "#1A1826", "#353348", "#5E5B74", "#9894AE" },
            ramp = ".,:;=+#@",
            bg_blend = 0.50,
        })
    end
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 12 or h < 6 then
        return
    end

    local t = ctx.time or 0.0
    local density = (ctx.state and ctx.state.density) or 1.0

    -- 1. Global twilight directional lighting (moonlight from upper-left)
    canvas:set_light({
        direction = { x = -0.68, y = -0.58, z = 0.45 },
        ambient = 0.24,
        intensity = 1.06,
        color = "#FFE6D4",
    })

    -- 2. Continuous harmonic vector field (gentle mountain twilight breeze)
    canvas:set_field({
        frequency = 0.68,
        amplitude_x = 0.014,
        amplitude_y = 0.006,
        phase_x = 4.2,
        phase_y = 3.1,
        gust = 0.008,
    })

    -- 3. Rich multi-stop twilight sky gradient
    canvas:gradient_fill({
        axis = "vertical",
        phase = 0.012 * math.sin(t * 0.18),
        z = 0.0,
        cache_tag = 101,
        stops = {
            { t = 0.00, color = "#090818" },
            { t = 0.24, color = "#1A1234" },
            { t = 0.52, color = "#4A2454" },
            { t = 0.76, color = "#92466C" },
            { t = 0.90, color = "#C87686" },
            { t = 1.00, color = "#DF9A92" },
        },
    })

    -- 4. Luminous twilight moon & atmospheric halo
    canvas:radial_field({
        u = 0.38,
        v = 0.21,
        radius = 0.056,
        halo_radius = 0.21,
        aspect = 2.0,
        inner_color = "#FFF6EC",
        outer_color = "#EDD0DF",
        halo_color = "#E892B8",
        halo_strength = 0.36,
        noise_scale = 38.0,
        z = 0.12,
        ramp = " .:-=+*#",
    })

    -- 5. Subtle drifting twilight cloud wisps (soft atmospheric ellipsoids)
    local cloud_drift = 0.018 * math.sin(t * 0.14)
    local clouds = {
        { u = 0.16 + cloud_drift, v = 0.25, rx = 0.11, ry = 0.022 },
        { u = 0.62 - cloud_drift * 0.8, v = 0.19, rx = 0.13, ry = 0.020 },
        { u = 0.48 + cloud_drift * 0.6, v = 0.34, rx = 0.09, ry = 0.016 },
    }
    for i = 1, #clouds do
        local cl = clouds[i]
        canvas:shaded_ellipsoid({
            u = cl.u,
            v = cl.v,
            rx = cl.rx,
            ry = cl.ry,
            z = 0.18,
            occlusion = 0.55,
            density = 0.42,
            noise_seed = 80 + i,
            noise_phase = t * 0.12,
            palette = { "#3D204C", "#78406E", "#C47A9E", "#F0C8DA" },
            ramp = " .:-~=",
            bg_blend = 0.12,
        })
    end

    -- 6. Twinkling twilight stars
    canvas:scatter_points({
        time = t,
        count = 54,
        seed = 17,
        u_min = 0.0,
        u_max = 1.0,
        v_min = 0.02,
        v_max = 0.42,
        pulse_speed = 1.9,
        threshold = 0.34,
        z = 0.22,
        color = "#FCEBF6",
        glyphs = { ",", ".", "+", "*" },
    })

    -- 7. Far Mount Fuji ridge + snow cap & warm alpenglow
    canvas:heightfield({
        seed = 1,
        base_y = 0.72,
        z = 0.40,
        color = "#281B3F",
        edge_color = "#6A4E8C",
        density = 0.78,
        ramp = ".:;-~=+#",
        edge_glyphs = "/\\_",
        peaks = {
            { u = 0.48, height = 0.28, width = 5.2, indent = 0.014 },
        },
        harmonics = {
            { amp = 0.044, freq = 5.6, phase = 1.3 },
            { amp = 0.024, freq = 12.1, phase = -0.7 },
        },
        accent_band = {
            max_v = 0.55,
            u_center = 0.48,
            u_half_width = 0.15,
            color = "#F4E8F8",
            glyphs = ".:*#",
        },
    })

    -- 8. Mid-distance misty foothills
    canvas:heightfield({
        seed = 7,
        base_y = 0.80,
        z = 0.65,
        color = "#201736",
        edge_color = "#4B366B",
        density = 0.80,
        ramp = ".:;-~=+",
        edge_glyphs = "/\\_",
        peaks = {
            { u = 0.18, height = 0.12, width = 4.0, indent = 0.0 },
            { u = 0.72, height = 0.09, width = 3.8, indent = 0.0 },
        },
        harmonics = {
            { amp = 0.038, freq = 6.2, phase = 2.1 },
            { amp = 0.020, freq = 13.0, phase = 0.5 },
        },
    })

    -- 9. Shimmering mountain lake with moonlight reflection
    canvas:wave_band({
        time = t,
        u_min = 0.16,
        u_max = 0.68,
        top_v = 0.75,
        bottom_v = 0.87,
        z = 0.78,
        wave_speed = 0.95,
        color_dark = "#141D3C",
        color_mid = "#2B3E6B",
        highlight = "#F5C6DF",
        highlight_u = 0.38,
    })

    -- 10. Foreground grassy shoreline + fallen sakura petals
    canvas:heightfield({
        seed = 19,
        base_y = 0.87,
        z = 0.90,
        color = "#162925",
        edge_color = "#3C6350",
        density = 0.74,
        ramp = ",.;:'\"/\\~",
        edge_glyphs = "~_-",
        peaks = {
            { u = 0.88, height = 0.09, width = 2.3, indent = 0.0 },
            { u = 0.14, height = 0.06, width = 3.2, indent = 0.0 },
        },
        harmonics = {
            { amp = 0.016, freq = 8.0, phase = 0.6 },
        },
        speck_color = "#F3A8C8",
        speck_u_min = 0.52,
    })

    -- 11. 3-Tier Chinese/East-Asian Pagoda on the left lakeside promontory
    draw_pagoda(canvas, w, h, t)

    -- 12. Right-side sculpted Sakura tree trunk & sweeping boughs
    for i = 1, #BRANCH_SEGMENTS do
        local s = BRANCH_SEGMENTS[i]
        local dx0, dy0 = canvas:sample_field(s.u0, s.v0, t)
        local dx1, dy1 = canvas:sample_field(s.u1, s.v1, t)
        canvas:tapered_segment({
            u0 = s.u0 + dx0 * s.flex * 0.45,
            v0 = s.v0 + dy0 * s.flex * 0.25,
            u1 = s.u1 + dx1 * s.flex * 0.90,
            v1 = s.v1 + dy1 * s.flex * 0.45,
            r0 = s.r0,
            r1 = s.r1,
            z = s.z,
            color_dark = "#1F111A",
            color_mid = "#4E2D3A",
            color_lit = "#8C5B6C",
            bg_blend = 0.86,
            noise_scale = 0.42,
            ramp = BARK_RAMP,
        })
    end

    -- 13. 3-plane volumetric Sakura canopy + flanking pagoda blossom bushes
    for i = 1, #CANOPY_CLUSTERS do
        local c = CANOPY_CLUSTERS[i]
        local dx, dy = canvas:sample_field(c.u, c.v, t + c.ph * 0.15)
        canvas:shaded_ellipsoid({
            u = c.u + dx,
            v = c.v + dy * 0.55,
            rx = c.rx,
            ry = c.ry,
            z = c.z,
            occlusion = c.ao,
            density = c.den,
            noise_seed = i,
            noise_phase = t * 0.55 + c.ph,
            palette = BLOSSOM_PALETTE,
            ramp = BLOSSOM_RAMP,
            bg_blend = 0.30,
        })
    end

    -- 14. Multi-depth parallax drifting cherry blossom petals
    canvas:particle_field({
        time = t,
        count = math.floor(86 * density + 0.5),
        seed = 108,
        vx = -0.078,
        vy = 0.048,
        osc_ax = 0.018,
        osc_ay = 0.008,
        osc_fx = 1.4,
        osc_fy = 2.1,
        z_min = 0.55,
        z_max = 4.60,
        palette = { "#FFE6F2", "#F7A8C6", "#E078A6", "#C45E90" },
        glyphs = { ".", ",", "'", "*", "+", "~" },
        far_glyphs = { ".", "," },
    })
end

return M

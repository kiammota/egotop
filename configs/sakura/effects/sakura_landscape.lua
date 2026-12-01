-- Egotop — Sakura Twilight Landscape (100% Composed in Lua)
-- Demonstrates how an entire living scene (twilight sky, moon, stars, Mount Fuji,
-- rolling hills, shimmering mountain lake, sculpted Sakura tree with branching trunk
-- and 3-plane volumetric canopy, wind motion, and drifting petals) is authored purely
-- in Lua by combining Egotop's domain-agnostic mathematical & shading primitives.

local M = {}

local RU, RV = 0.85, 0.98
local BARK_RAMP = "M%#H=;:|"
local BLOSSOM_RAMP = ".,:;-~=+*#%@"
local BLOSSOM_PALETTE = { "#421B46", "#B24A80", "#EC8CB6", "#FFE6F2" }

-- Tree geometry defined purely in Lua (normalized root-relative segments & flex weights)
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

-- Volumetric foliage clusters arranged in 3 explicit depth planes (back shadow, mid interleaved, lit crown)
local CANOPY_CLUSTERS = {
    -- Back shadow plane (behind branches)
    { u = RU - 0.08, v = RV - 0.58, rx = 0.16, ry = 0.12, z = 1.85, ph = 0.3, ao = 0.38, den = 0.92 },
    { u = RU - 0.22, v = RV - 0.54, rx = 0.14, ry = 0.10, z = 1.90, ph = 1.1, ao = 0.44, den = 0.88 },
    { u = RU + 0.05, v = RV - 0.56, rx = 0.13, ry = 0.11, z = 1.88, ph = 2.0, ao = 0.36, den = 0.90 },
    { u = RU - 0.14, v = RV - 0.72, rx = 0.15, ry = 0.11, z = 1.95, ph = 0.8, ao = 0.52, den = 0.88 },
    { u = RU - 0.02, v = RV - 0.74, rx = 0.14, ry = 0.10, z = 1.92, ph = 2.7, ao = 0.48, den = 0.88 },
    -- Mid structural plane (interleaved with branches so wood shows through)
    { u = RU - 0.33, v = RV - 0.56, rx = 0.11, ry = 0.075, z = 2.42, ph = 1.6, ao = 0.78, den = 0.86 },
    { u = RU - 0.24, v = RV - 0.64, rx = 0.13, ry = 0.090, z = 2.45, ph = 0.5, ao = 0.82, den = 0.92 },
    { u = RU - 0.17, v = RV - 0.47, rx = 0.12, ry = 0.075, z = 2.38, ph = 2.3, ao = 0.62, den = 0.86 },
    { u = RU - 0.06, v = RV - 0.63, rx = 0.14, ry = 0.095, z = 2.44, ph = 3.1, ao = 0.74, den = 0.92 },
    { u = RU + 0.08, v = RV - 0.63, rx = 0.12, ry = 0.090, z = 2.40, ph = 1.9, ao = 0.66, den = 0.90 },
    { u = RU + 0.11, v = RV - 0.50, rx = 0.11, ry = 0.075, z = 2.42, ph = 4.1, ao = 0.58, den = 0.86 },
    -- Foreground sunlit crown & overhangs
    { u = RU - 0.19, v = RV - 0.76, rx = 0.11, ry = 0.072, z = 2.86, ph = 0.9, ao = 0.96, den = 0.92 },
    { u = RU - 0.08, v = RV - 0.81, rx = 0.13, ry = 0.078, z = 2.92, ph = 1.8, ao = 1.00, den = 0.94 },
    { u = RU + 0.04, v = RV - 0.76, rx = 0.11, ry = 0.075, z = 2.84, ph = 2.9, ao = 0.86, den = 0.90 },
    { u = RU - 0.29, v = RV - 0.48, rx = 0.095, ry = 0.060, z = 2.90, ph = 3.6, ao = 0.84, den = 0.84 },
    { u = RU - 0.14, v = RV - 0.56, rx = 0.115, ry = 0.074, z = 2.96, ph = 0.2, ao = 0.88, den = 0.90 },
    { u = RU - 0.01, v = RV - 0.55, rx = 0.110, ry = 0.072, z = 2.94, ph = 2.4, ao = 0.80, den = 0.88 },
    { u = RU + 0.09, v = RV - 0.56, rx = 0.095, ry = 0.064, z = 2.88, ph = 4.5, ao = 0.72, den = 0.84 },
    { u = RU - 0.22, v = RV - 0.41, rx = 0.085, ry = 0.052, z = 2.78, ph = 1.3, ao = 0.70, den = 0.80 },
    { u = RU - 0.09, v = RV - 0.71, rx = 0.115, ry = 0.072, z = 3.05, ph = 3.9, ao = 0.95, den = 0.92 },
}

function M.init(ctx)
    ctx.state.speed = (ctx.options and ctx.options.speed) or 1.0
    ctx.state.density = (ctx.options and ctx.options.density) or 0.9
end

function M.update(dt, t, ctx)
    ctx.state.elapsed = t
end

function M.render(canvas, ctx)
    local t = ctx.time * (ctx.state.speed or 1.0)
    local density = ctx.state.density or 0.9

    -- 1. Generic directional lighting (Lua interprets this as twilight moonlight)
    canvas:set_light({
        direction = { x = -0.72 + 0.05 * math.sin(t * 0.2), y = -0.58, z = 0.44 },
        ambient = 0.26,
        intensity = 0.98 + 0.08 * math.sin(t * 0.35),
        color = "#FFE8D8",
        indirect = "#9A5286",
    })

    -- 2. Generic continuous vector field (Lua applies this as an evening breeze)
    canvas:set_field({
        speed = 0.95,
        amplitude = 0.014,
        frequency = 3.2,
        turbulence = 0.48,
        bias_x = -0.35,
        bias_y = 0.0,
    })

    -- 3. Cached vertical gradient backdrop (Lua composes the twilight sky)
    canvas:gradient_fill({
        axis = "vertical",
        phase = 0.025 * math.sin(t * 0.22),
        z = 0.0,
        cache_tag = 101,
        stops = {
            { t = 0.00, color = "#0D0B1F" },
            { t = 0.30, color = "#2A1844" },
            { t = 0.64, color = "#7E3C66" },
            { t = 1.00, color = "#C97E96" },
        },
    })

    -- 4. Radial glow field (Lua composes the sculpted ASCII moon + soft halo)
    canvas:radial_field({
        u = 0.16,
        v = 0.18,
        radius = 0.044,
        halo_radius = 0.22,
        aspect = 1.95,
        inner_color = "#FFF0E0",
        outer_color = "#E1C4CE",
        halo_color = "#F2C6CE",
        halo_strength = 0.34,
        noise_scale = 42.0,
        z = 0.05,
        ramp = " .:-=+*#",
    })

    -- 5. Seeded scatter distribution (Lua composes twinkling upper-sky stars)
    canvas:scatter_points({
        time = t,
        count = 54,
        seed = 11,
        u_min = 0.0,
        u_max = 1.0,
        v_min = 0.02,
        v_max = 0.44,
        pulse_speed = 1.9,
        threshold = 0.42,
        z = 0.06,
        color = "#FCE8F6",
        glyphs = { ",", ".", "+", "*" },
    })

    -- 6. Far heightfield contour (Lua composes Mount Fuji + snow accent band)
    canvas:heightfield({
        seed = 1,
        base_y = 0.72,
        z = 0.40,
        color = "#281B3F",
        edge_color = "#5A4078",
        density = 0.72,
        ramp = ".:;-~=+",
        edge_glyphs = "/\\_",
        peaks = {
            { u = 0.42, height = 0.26, width = 5.5, indent = 0.013 },
        },
        harmonics = {
            { amp = 0.048, freq = 5.6, phase = 1.3 },
            { amp = 0.028, freq = 12.1, phase = -0.7 },
        },
        accent_band = {
            max_v = 0.56,
            u_center = 0.42,
            u_half_width = 0.14,
            color = "#EAE0F0",
            glyphs = ".:*",
        },
    })

    -- 7. Mid-distance heightfield (Lua composes rolling foothills)
    canvas:heightfield({
        seed = 7,
        base_y = 0.80,
        z = 0.65,
        color = "#201736",
        edge_color = "#433060",
        density = 0.78,
        ramp = ".:;-~=+",
        edge_glyphs = "/\\_",
        peaks = {
            { u = 0.18, height = 0.11, width = 4.2, indent = 0.0 },
        },
        harmonics = {
            { amp = 0.042, freq = 6.2, phase = 2.1 },
            { amp = 0.022, freq = 13.0, phase = 0.5 },
        },
    })

    -- 8. Wave-modulated shaded band (Lua composes a shimmering mountain lake)
    canvas:wave_band({
        time = t,
        u_min = 0.21,
        u_max = 0.63,
        top_v = 0.75,
        bottom_v = 0.86,
        z = 0.78,
        wave_speed = 0.95,
        color_dark = "#141D3C",
        color_mid = "#2B3E6B",
        highlight = "#F5C6DF",
        highlight_u = 0.36,
    })

    -- 9. Foreground heightfield (Lua composes the grassy hillside + fallen blossom specks)
    canvas:heightfield({
        seed = 19,
        base_y = 0.87,
        z = 0.90,
        color = "#162925",
        edge_color = "#395D4C",
        density = 0.70,
        ramp = ",.;:'\"/\\~",
        edge_glyphs = "~_-",
        peaks = {
            { u = 0.88, height = 0.09, width = 2.3, indent = 0.0 },
        },
        harmonics = {
            { amp = 0.016, freq = 8.0, phase = 0.6 },
        },
        speck_color = "#F3A8C8",
        speck_u_min = 0.56,
    })

    -- 10. Tapered cylindrical segments displaced by the generic vector field (Lua composes trunk & boughs)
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

    -- 11. 3D normal-shaded volumetric ellipsoids displaced by the field (Lua composes the Sakura canopy)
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

    -- 12. Multi-depth parallax particle field (Lua composes drifting cherry blossom petals)
    canvas:particle_field({
        time = t,
        count = math.floor(78 * density + 0.5),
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

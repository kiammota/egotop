-- Living Japanese Sakura Landscape rendered natively on Egotop's dedicated background Canvas.
-- Uses 2x vertical half-block subpixel rasterization ("▀") for smooth atmospheric sky gradients,
-- parallax mountain silhouettes (with Mount Fuji), a sculpted swaying Sakura tree on the RIGHT,
-- and multi-speed drifting cherry blossom petals.

local M = {}

local math_sin = math.sin
local math_cos = math.cos
local math_exp = math.exp
local math_floor = math.floor
local math_sqrt = math.sqrt
local math_max = math.max
local math_min = math.min

local function clamp(v, lo, hi)
    if v < lo then return lo end
    if v > hi then return hi end
    return v
end

local function lerp(a, b, t)
    return a + (b - a) * t
end

local function rgb_hex(r, g, b)
    r = math_floor(clamp(r, 0, 255) + 0.5)
    g = math_floor(clamp(g, 0, 255) + 0.5)
    b = math_floor(clamp(b, 0, 255) + 0.5)
    return string.format("#%02X%02X%02X", r, g, b)
end

local function mix_rgb(r1, g1, b1, r2, g2, b2, t)
    t = clamp(t, 0.0, 1.0)
    return r1 + (r2 - r1) * t, g1 + (g2 - g1) * t, b1 + (b2 - b1) * t
end

-- Smooth atmospheric twilight sky gradient with gentle time breathing, luminous moon, and mist.
local function sample_sky(u, v, t)
    local breathe = 0.03 * math_sin(t * 0.25)
    local tv = clamp(v + breathe, 0.0, 1.0)

    local r, g, b
    if tv < 0.28 then
        local k = tv / 0.28
        r, g, b = mix_rgb(16, 14, 38, 42, 26, 66, k)
    elseif tv < 0.56 then
        local k = (tv - 0.28) / 0.28
        r, g, b = mix_rgb(42, 26, 66, 96, 48, 86, k)
    elseif tv < 0.80 then
        local k = (tv - 0.56) / 0.24
        r, g, b = mix_rgb(96, 48, 86, 174, 94, 120, k)
    else
        local k = (tv - 0.80) / 0.20
        r, g, b = mix_rgb(174, 94, 120, 224, 158, 156, k)
    end

    -- Soft full moon + atmospheric radial halo in upper-left/center-left sky
    local du = (u - 0.24) * 1.85
    local dv = (v - 0.21)
    local dist = math_sqrt(du * du + dv * dv)
    if dist < 0.055 then
        local core = clamp(1.0 - dist / 0.055, 0.0, 1.0)
        r, g, b = mix_rgb(r, g, b, 255, 240, 224, 0.78 + 0.22 * core)
    elseif dist < 0.30 then
        local halo = math_exp(-((dist - 0.05) * 7.2))
        r, g, b = mix_rgb(r, g, b, 248, 198, 196, halo * 0.42)
    end

    -- Subtle drifting mist/cloud ribbons across the upper-mid sky
    if v > 0.14 and v < 0.58 then
        local drift = u * 6.2 - t * 0.045
        local band = math_sin(drift + v * 9.0) * math_cos(drift * 0.55 - v * 5.0)
        if band > 0.38 then
            local alpha = clamp((band - 0.38) * 0.32, 0.0, 0.22)
            r, g, b = mix_rgb(r, g, b, 238, 184, 198, alpha)
        end
    end

    return r, g, b
end

-- Far mountain range featuring Mount Fuji silhouette + snow cap.
local function far_mountain_height(u)
    local fuji = 0.26 * math_exp(-((u - 0.41) * 5.6) ^ 2)
    local crater = 0.015 * math_exp(-((u - 0.41) * 28.0) ^ 2)
    local ridge = 0.055 * math_sin(u * 5.4 + 0.8) + 0.035 * math_cos(u * 11.2 - 0.5)
    return 0.72 - (fuji - crater) - math_max(0.0, ridge)
end

-- Mid-distance rolling Japanese hills.
local function mid_mountain_height(u)
    local h1 = 0.08 * math_sin(u * 6.8 + 2.1)
    local h2 = 0.045 * math_cos(u * 13.5 + 0.4)
    local slope = 0.05 * (u - 0.5)
    return 0.78 - math_max(0.0, h1 + h2 + 0.06) + slope * 0.35
end

-- Near foreground grassy/pine hillside rising on the right to anchor the Sakura tree.
local function near_ground_height(u)
    local knoll = 0.14 * math_exp(-((u - 0.90) * 3.1) ^ 2)
    local undulate = 0.018 * math_sin(u * 9.5 + 1.2)
    return 0.90 - knoll - undulate
end

-- Distance from point (u, v) to a line segment (x1,y1)-(x2,y2) with aspect scaling.
local function segment_dist_t(u, v, x1, y1, x2, y2)
    local dx = x2 - x1
    local dy = y2 - y1
    local len2 = dx * dx + dy * dy
    if len2 < 1e-6 then
        return math_sqrt((u - x1) ^ 2 + (v - y1) ^ 2), 0.0
    end
    local proj = clamp(((u - x1) * dx + (v - y1) * dy) / len2, 0.0, 1.0)
    local px = x1 + proj * dx
    local py = y1 + proj * dy
    local ddx = (u - px) * 1.45
    local ddy = (v - py)
    return math_sqrt(ddx * ddx + ddy * ddy), proj
end

-- Predefined organic Sakura branches arching leftward and upward from the right trunk.
local BRANCHES = {
    -- Primary lower-left sweeping bough
    { x1 = 0.85, y1 = 0.58, x2 = 0.62, y2 = 0.46, w1 = 0.022, w2 = 0.005, sway = 1.0 },
    -- Primary mid-left sweeping bough
    { x1 = 0.84, y1 = 0.50, x2 = 0.56, y2 = 0.33, w1 = 0.024, w2 = 0.005, sway = 1.3 },
    -- Secondary upper-left arching branch
    { x1 = 0.74, y1 = 0.40, x2 = 0.61, y2 = 0.21, w1 = 0.014, w2 = 0.004, sway = 1.5 },
    -- Crown branch reaching upward
    { x1 = 0.85, y1 = 0.44, x2 = 0.76, y2 = 0.16, w1 = 0.020, w2 = 0.005, sway = 1.2 },
    -- Right-side balancing bough
    { x1 = 0.87, y1 = 0.49, x2 = 0.97, y2 = 0.28, w1 = 0.018, w2 = 0.005, sway = 0.9 },
    -- Outer delicate left tip twig
    { x1 = 0.65, y1 = 0.38, x2 = 0.51, y2 = 0.27, w1 = 0.010, w2 = 0.003, sway = 1.8 },
}

-- Layered blossom canopy clusters (x, y, rx, ry, depth 0..1, phase)
local CANOPY = {
    { u = 0.82, v = 0.15, rx = 0.12, ry = 0.09, depth = 0.92, ph = 0.2 },
    { u = 0.72, v = 0.19, rx = 0.13, ry = 0.09, depth = 0.85, ph = 1.1 },
    { u = 0.92, v = 0.22, rx = 0.11, ry = 0.09, depth = 0.80, ph = 2.0 },
    { u = 0.62, v = 0.25, rx = 0.12, ry = 0.08, depth = 0.88, ph = 2.9 },
    { u = 0.78, v = 0.27, rx = 0.14, ry = 0.10, depth = 0.65, ph = 0.7 },
    { u = 0.89, v = 0.32, rx = 0.13, ry = 0.09, depth = 0.72, ph = 1.7 },
    { u = 0.54, v = 0.30, rx = 0.09, ry = 0.07, depth = 0.94, ph = 3.5 },
    { u = 0.68, v = 0.34, rx = 0.13, ry = 0.09, depth = 0.55, ph = 2.4 },
    { u = 0.81, v = 0.37, rx = 0.13, ry = 0.09, depth = 0.45, ph = 0.5 },
    { u = 0.95, v = 0.40, rx = 0.10, ry = 0.08, depth = 0.50, ph = 1.4 },
    { u = 0.60, v = 0.43, rx = 0.11, ry = 0.07, depth = 0.78, ph = 3.1 },
    { u = 0.72, v = 0.45, rx = 0.11, ry = 0.07, depth = 0.40, ph = 2.1 },
    { u = 0.88, v = 0.46, rx = 0.10, ry = 0.07, depth = 0.35, ph = 0.9 },
    { u = 0.66, v = 0.50, rx = 0.08, ry = 0.06, depth = 0.62, ph = 3.9 },
}

-- Evaluates the full layered Japanese landscape color at subpixel (u, v, t).
local function sample_pixel(u, v, t)
    local r, g, b = sample_sky(u, v, t)

    -- 1. Far mountain range (Mount Fuji + atmospheric perspective)
    local far_y = far_mountain_height(u)
    if v >= far_y then
        local depth = clamp((v - far_y) / 0.24, 0.0, 1.0)
        local mr, mg, mb = mix_rgb(76, 56, 98, 48, 36, 72, depth)
        -- Snow cap on Mount Fuji's upper slope
        if math.abs(u - 0.41) < 0.095 and (v - far_y) < 0.075 then
            local snow_edge = 0.055 + 0.014 * math_sin(u * 95.0)
            if (v - far_y) < snow_edge then
                local snow_t = clamp(1.0 - (v - far_y) / snow_edge, 0.0, 1.0)
                mr, mg, mb = mix_rgb(mr, mg, mb, 238, 214, 224, 0.55 + 0.40 * snow_t)
            end
        end
        r, g, b = mr, mg, mb
    end

    -- 2. Mid mountain hills + soft valley mist
    local mid_y = mid_mountain_height(u)
    if v >= mid_y then
        local depth = clamp((v - mid_y) / 0.20, 0.0, 1.0)
        local mist = math_exp(-((v - mid_y) * 18.0))
        r, g, b = mix_rgb(44, 34, 68, 28, 26, 48, depth)
        r, g, b = mix_rgb(r, g, b, 114, 78, 112, mist * 0.34)
    end

    -- 3. Foreground pine/moss meadow & right knoll
    local ground_y = near_ground_height(u)
    if v >= ground_y then
        local depth = clamp((v - ground_y) / 0.16, 0.0, 1.0)
        r, g, b = mix_rgb(32, 54, 48, 18, 28, 30, depth)
        -- Subtle fallen petals scattered on the grass under the Sakura tree
        if u > 0.58 and depth < 0.45 then
            local speck = math_sin(u * 130.0 + v * 90.0) * math_cos(u * 77.0 - v * 60.0)
            if speck > 0.84 then
                r, g, b = mix_rgb(r, g, b, 236, 152, 184, 0.55)
            end
        end
    end

    -- 4. Sculpted Sakura tree trunk & sweeping branches (RIGHT side: u >= 0.46)
    if u >= 0.46 then
        local wind = math_sin(t * 1.15) * 0.008

        -- Curved tapered trunk rising from lower-right knoll
        if v >= 0.43 and v <= 0.98 then
            local k = clamp((v - 0.43) / 0.55, 0.0, 1.0)
            local trunk_u = 0.835 + 0.048 * k + 0.014 * math_sin(k * 3.6)
            local half_w = lerp(0.015, 0.046, k * k * 0.7 + k * 0.3)
            local dist_u = u - trunk_u
            if math.abs(dist_u) <= half_w then
                local edge = (dist_u / half_w)
                -- Moonlit left rim highlight on the bark
                if edge < -0.45 then
                    r, g, b = 82, 50, 64
                elseif edge > 0.50 then
                    r, g, b = 30, 18, 24
                else
                    r, g, b = 50, 30, 40
                end
            end
        end

        -- Sweeping branches with subtle wind sway at their tips
        for i = 1, #BRANCHES do
            local br = BRANCHES[i]
            local tip_sway_x = wind * br.sway
            local tip_sway_y = math_cos(t * 0.9 + i) * 0.004 * br.sway
            local d, prog = segment_dist_t(
                u, v,
                br.x1, br.y1,
                br.x2 + tip_sway_x, br.y2 + tip_sway_y
            )
            local bw = lerp(br.w1, br.w2, prog)
            if d <= bw then
                r, g, b = mix_rgb(56, 34, 44, 38, 22, 30, prog)
            end
        end

        -- Multi-layered Sakura blossom canopy with wind undulation and depth shading
        local best_alpha = 0.0
        local cr, cg, cb = r, g, b
        for i = 1, #CANOPY do
            local c = CANOPY[i]
            local sway_u = math_sin(t * 1.25 + c.ph) * 0.009
            local sway_v = math_cos(t * 0.95 + c.ph * 1.3) * 0.005
            local du = (u - (c.u + sway_u)) / c.rx
            local dv = (v - (c.v + sway_v)) / c.ry
            local d2 = du * du + dv * dv
            if d2 < 1.15 then
                local organic = 0.14 * math_sin(u * 48.0 + c.ph + t * 0.7) * math_cos(v * 42.0 - c.ph)
                local eff = d2 + organic
                if eff < 1.0 then
                    -- Light falls from upper-left moon/sky; bottom-right of each cluster is deeper rose
                    local light = clamp(0.55 - dv * 0.38 - du * 0.18 + c.depth * 0.28, 0.0, 1.0)
                    local br_r, br_g, br_b
                    if light < 0.35 then
                        br_r, br_g, br_b = mix_rgb(122, 46, 82, 186, 82, 126, light / 0.35)
                    elseif light < 0.72 then
                        br_r, br_g, br_b = mix_rgb(186, 82, 126, 242, 158, 192, (light - 0.35) / 0.37)
                    else
                        br_r, br_g, br_b = mix_rgb(242, 158, 192, 255, 226, 238, (light - 0.72) / 0.28)
                    end
                    -- Occasional dark-green leaf undertone on lower shaded edges
                    if light < 0.22 and math_sin(u * 90.0 + v * 70.0) > 0.45 then
                        br_r, br_g, br_b = mix_rgb(br_r, br_g, br_b, 46, 82, 66, 0.55)
                    end
                    local alpha = clamp((1.0 - eff) * 2.4, 0.0, 1.0)
                    if alpha >= best_alpha then
                        best_alpha = alpha
                        cr, cg, cb = br_r, br_g, br_b
                    end
                end
            end
        end
        if best_alpha > 0.05 then
            r, g, b = mix_rgb(r, g, b, cr, cg, cb, clamp(best_alpha * 0.96, 0.0, 1.0))
        end
    end

    return r, g, b
end

local PETAL_GLYPHS = { "❀", "✿", "✽", "·", "◦", "°", "'" }
local PETAL_COLORS = { "#FFE4EE", "#F9B8D2", "#F498BC", "#E87AA6" }

local function init_petals(state)
    local petals = {}
    local count = 34
    for i = 1, count do
        -- Deterministic pseudo-random distribution (no random jitter across restarts)
        local seed = i * 1.61803398875
        local frac1 = seed - math_floor(seed)
        local seed2 = i * 2.71828182845
        local frac2 = seed2 - math_floor(seed2)
        petals[i] = {
            u = 0.08 + frac1 * 0.90,
            v = frac2 * 0.96,
            vx = -(0.032 + frac2 * 0.048),
            vy = 0.038 + frac1 * 0.052,
            phase = i * 0.85,
            amp = 0.015 + frac2 * 0.022,
            glyph_idx = (i % #PETAL_GLYPHS) + 1,
            color_idx = (i % #PETAL_COLORS) + 1,
        }
    end
    state.petals = petals
    state.stars = {}
    for i = 1, 22 do
        local s1 = (i * 0.7548776662) % 1.0
        local s2 = (i * 0.5698402909) % 1.0
        state.stars[i] = {
            u = 0.03 + s1 * 0.52,
            v = 0.03 + s2 * 0.25,
            phase = i * 1.3,
        }
    end
end

function M.init(ctx)
    ctx.state.t = 0.0
    init_petals(ctx.state)
end

function M.update(dt, elapsed, ctx)
    ctx.state.t = elapsed or ((ctx.state.t or 0.0) + (dt or 0.04))
    if not ctx.state.petals then
        init_petals(ctx.state)
    end
    local step = clamp(dt or 0.04, 0.001, 0.25)
    local t = ctx.state.t
    local gust = math_sin(t * 0.6) * 0.018

    for i = 1, #ctx.state.petals do
        local p = ctx.state.petals[i]
        p.u = p.u + (p.vx + gust + math_sin(t * 1.8 + p.phase) * p.amp) * step
        p.v = p.v + (p.vy + math_cos(t * 1.4 + p.phase) * 0.008) * step

        -- Respawn petals organically inside the Sakura canopy on the RIGHT
        if p.v > 0.98 or p.u < -0.02 then
            local seed = ((i * 1.37 + t * 0.19) % 1.0)
            p.u = 0.56 + seed * 0.42
            p.v = 0.12 + (((i * 0.61 + t * 0.11) % 1.0) * 0.34)
        end
    end
end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w <= 0 or h <= 0 then
        return
    end
    if not ctx.state.petals then
        init_petals(ctx.state)
    end
    local t = ctx.state.t or 0.0
    local inv_w = 1.0 / math_max(w - 1, 1)
    local inv_sub_h = 1.0 / math_max(h * 2 - 1, 1)

    -- Pass 1: 2x vertical subpixel landscape using upper half-block ("▀")
    for y = 0, h - 1 do
        local v_top = (y * 2) * inv_sub_h
        local v_bot = (y * 2 + 1) * inv_sub_h
        for x = 0, w - 1 do
            local u = x * inv_w
            local tr, tg, tb = sample_pixel(u, v_top, t)
            local br, bg, bb = sample_pixel(u, v_bot, t)
            canvas:put(x, y, "▀", rgb_hex(tr, tg, tb), rgb_hex(br, bg, bb), 1.0)
        end
    end

    -- Pass 2: Subtle twinkling stars in the dark upper-left sky
    if ctx.state.stars then
        for i = 1, #ctx.state.stars do
            local s = ctx.state.stars[i]
            local sx = math_floor(s.u * (w - 1) + 0.5)
            local sy = math_floor(s.v * (h - 1) + 0.5)
            local twinkle = 0.55 + 0.45 * math_sin(t * 2.1 + s.phase)
            if twinkle > 0.65 then
                local glyph = twinkle > 0.88 and "✦" or "·"
                local sr, sg, sb = sample_sky(s.u, s.v, t)
                canvas:put(sx, sy, glyph, "#FBE8F4", rgb_hex(sr, sg, sb), twinkle)
            end
        end
    end

    -- Pass 3: Delicate swaying blossom highlights on the Sakura canopy
    for i = 1, #CANOPY do
        local c = CANOPY[i]
        local sway_u = math_sin(t * 1.25 + c.ph) * 0.009
        local sway_v = math_cos(t * 0.95 + c.ph * 1.3) * 0.005
        local bx = math_floor((c.u + sway_u) * (w - 1) + 0.5)
        local by = math_floor((c.v + sway_v) * (h - 1) + 0.5)
        local bg_r, bg_g, bg_b = sample_pixel(c.u + sway_u, c.v + sway_v, t)
        local glyph = (i % 2 == 0) and "❀" or "✿"
        canvas:put(bx, by, glyph, "#FFE6F0", rgb_hex(bg_r, bg_g, bg_b), 0.95)
    end

    -- Pass 4: Falling & drifting Sakura petals across the landscape
    for i = 1, #ctx.state.petals do
        local p = ctx.state.petals[i]
        local px = math_floor(p.u * (w - 1) + 0.5)
        local py = math_floor(p.v * (h - 1) + 0.5)
        if px >= 0 and px < w and py >= 0 and py < h then
            local bg_r, bg_g, bg_b = sample_pixel(p.u, p.v, t)
            local spin_idx = ((p.glyph_idx + math_floor(t * 2.5 + p.phase)) % #PETAL_GLYPHS) + 1
            canvas:put(
                px,
                py,
                PETAL_GLYPHS[spin_idx],
                PETAL_COLORS[p.color_idx],
                rgb_hex(bg_r, bg_g, bg_b),
                1.0
            )
        end
    end
end

return M

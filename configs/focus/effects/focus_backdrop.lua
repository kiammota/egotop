-- Focus — Subtle Obsidian-to-Graphite Background Canvas
-- Vertical gradient from pure #050505 at top to deep graphite #18181C at bottom,
-- accented with ultra-quiet monochrome micro-particles.
local M = {}

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 4 or h < 2 then
        return
    end

    local t = ctx.time or 0.0

    canvas:gradient_fill({
        axis = "vertical",
        phase = 0.0,
        z = 0.0,
        cache_tag = 404,
        stops = {
            { t = 0.00, color = "#050505" },
            { t = 0.48, color = "#09090B" },
            { t = 0.80, color = "#101013" },
            { t = 1.00, color = "#18181C" },
        },
    })

    canvas:scatter_points({
        time = t * 0.45,
        count = 28,
        seed = 71,
        u_min = 0.02,
        u_max = 0.98,
        v_min = 0.08,
        v_max = 0.94,
        pulse_speed = 0.9,
        threshold = 0.62,
        z = 0.1,
        color = "#2C2C33",
        glyphs = { "·", "." },
    })
end

return M

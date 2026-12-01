-- Detailed fastfetch-style Arch Linux ASCII Logo panel with smooth twilight-cyan-to-sakura gradient.

local M = {}

local LOGO_FULL = {
    "                  -`                    ",
    "                 .o+`                   ",
    "                `ooo/                   ",
    "               `+oooo:                  ",
    "              `+oooooo:                 ",
    "              -+oooooo+:                ",
    "            `/:-:++oooo+:               ",
    "           `/++++/+++++++:              ",
    "          `/++++++++++++++:             ",
    "         `/+++ooooooooooooo/`           ",
    "        ./ooosssso++osssssso+`          ",
    "       .oossssso-````/ossssss+`         ",
    "      -osssssso.      :ssssssso.        ",
    "     :osssssss/        osssso+++.       ",
    "    /ossssssss/        +ssssooo/-       ",
    "  `/ossssso+/:-        -:/+osssso+-     ",
    " `+sso+:-`                 `.-/+oso:    ",
    "`++:.                           `-/+/   ",
    ".`                                 `/   ",
}

local LOGO_COMPACT = {
    "         /\\         ",
    "        /  \\        ",
    "       /\\   \\       ",
    "      /  ..  \\      ",
    "     /  (  )  \\     ",
    "    / .-`  `-. \\    ",
    "   /.'        '.\\   ",
}

local function lerp_hex(c1, c2, t)
    local r1, g1, b1 = c1[1], c1[2], c1[3]
    local r2, g2, b2 = c2[1], c2[2], c2[3]
    local r = math.floor(r1 + (r2 - r1) * t + 0.5)
    local g = math.floor(g1 + (g2 - g1) * t + 0.5)
    local b = math.floor(b1 + (b2 - b1) * t + 0.5)
    return string.format("#%02X%02X%02X", r, g, b)
end

local GRAD_TOP = { 139, 233, 253 } -- crisp Arch cyan
local GRAD_MID = { 244, 152, 194 } -- sakura pink
local GRAD_BOT = { 184, 108, 174 } -- twilight plum-rose

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w < 12 or h < 4 then
        return
    end

    local sys = ctx.sys or {}
    local os_info = sys.os or {}
    local session = sys.session or {}

    local user = os_info.username or "user"
    local host = os_info.hostname or "arch"
    local header_str = user .. "@" .. host
    local sub_str = (os_info.distro or "Arch Linux") .. " · " .. (session.wm or session.desktop or "Linux")

    local use_full = (h >= #LOGO_FULL + 1) and (w >= 40)
    local lines = use_full and LOGO_FULL or LOGO_COMPACT

    local show_footer = h >= (#lines + 2)
    local total_h = #lines + (show_footer and 2 or 0)
    local top_y = math.max(0, math.floor((h - total_h) / 2))

    local pulse = 0.08 * math.sin((ctx.time or 0) * 1.1)

    for i = 1, #lines do
        local y = top_y + i - 1
        if y >= 0 and y < h then
            local line = lines[i]
            local x = math.max(0, math.floor((w - #line) / 2))
            local frac = math.max(0.0, math.min(1.0, (i - 1) / math.max(1, #lines - 1) + pulse))
            local col
            if frac < 0.55 then
                col = lerp_hex(GRAD_TOP, GRAD_MID, frac / 0.55)
            else
                col = lerp_hex(GRAD_MID, GRAD_BOT, (frac - 0.55) / 0.45)
            end
            canvas:text(x, y, line, col)
        end
    end

    if show_footer then
        local y1 = top_y + #lines
        local y2 = y1 + 1
        if y1 < h then
            local hx = math.max(0, math.floor((w - #header_str) / 2))
            canvas:text(hx, y1, header_str, "#FFE8F2")
        end
        if y2 < h then
            local sx = math.max(0, math.floor((w - #sub_str) / 2))
            canvas:text(sx, y2, sub_str, "#C2A6C0")
        end
    end
end

return M

-- Left Container Panel: Arch Linux identity with iconic emblem and balanced typography.
local M = {}

local ARCH_LOGO = {
    "        /\\        ",
    "       /  \\       ",
    "      /\\   \\      ",
    "     /  __  \\     ",
    "    /  (  )  \\    ",
    "   / __|  |__ \\   ",
    "  /.'        '.\\  ",
}

local function center_x(width, text_len)
    if width <= text_len then return 0 end
    return math.floor((width - text_len) / 2)
end

function M.init(ctx) end
function M.update(dt, elapsed, ctx) end

function M.render(canvas, ctx)
    local w = canvas.width
    local h = canvas.height
    if w <= 0 or h <= 0 then return end

    local sys = ctx.sys or {}
    local os_info = sys.os or {}
    local session = sys.session or {}
    local distro = os_info.distro or "Arch Linux"
    local arch = os_info.arch or "x86_64"
    local wm = session.wm or session.desktop or "Linux"

    local pink = (ctx.theme and ctx.theme.primary) or "#F7A8C4"
    local cyan = (ctx.theme and ctx.theme.secondary) or "#88D4C8"
    local gold = (ctx.theme and ctx.theme.accent) or "#FFD89B"
    local text = (ctx.theme and ctx.theme.text) or "#F7EEF2"
    local muted = (ctx.theme and ctx.theme.muted) or "#A492AD"

    local total_lines = #ARCH_LOGO + 5
    local start_y = math.max(0, math.floor((h - total_lines) / 2))

    -- Render Arch Linux emblem with subtle vertical cyan-to-sakura gradient
    for i = 1, #ARCH_LOGO do
        local y = start_y + i - 1
        if y >= h then break end
        local line = ARCH_LOGO[i]
        local x = center_x(w, #line)
        local col = (i <= 3) and cyan or pink
        canvas:text(x, y, line, col)
    end

    local title_y = start_y + #ARCH_LOGO + 1
    if title_y < h then
        local title = distro
        if #title > w then title = string.sub(title, 1, w) end
        canvas:text(center_x(w, #title), title_y, title, text)
    end

    local sep_y = title_y + 1
    if sep_y < h then
        local sep = "── ✿ ──"
        canvas:text(center_x(w, 7), sep_y, sep, gold)
    end

    local meta_y = sep_y + 1
    if meta_y < h then
        local meta = arch .. " · " .. wm
        if #meta > w then meta = string.sub(meta, 1, w) end
        canvas:text(center_x(w, #meta), meta_y, meta, muted)
    end
end

return M

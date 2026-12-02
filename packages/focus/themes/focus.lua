-- Focus — Monochrome Obsidian & Graphite Theme for Egotop.
-- High-contrast white/silver hierarchy over deep #050505 black and #0B0B0D charcoal panels.
local M = {}

function M.setup()
    return {
        name = "focus",
        background = "#050505",
        panel_background = "#0B0B0D",
        primary = "#F2F2F4",
        secondary = "#B4B4BC",
        accent = "#D8D8DF",
        text = "#EDEDEF",
        muted = "#72727A",
        border = "#28282E",
        danger = "#FFFFFF",
        border_type = "rounded",
        borders = {
            top_left = "╭",
            top_right = "╮",
            bottom_left = "╰",
            bottom_right = "╯",
            horizontal = "─",
            vertical = "│",
        },
    }
end

return M

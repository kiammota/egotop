-- Sakura Twilight theme for the Egotop Sakura Landscape Dashboard.
-- Designed for crisp readability over the animated twilight mountain & sakura background.
local M = {}

function M.setup()
    return {
        name = "sakura",
        background = "#141226",
        panel_background = "transparent",
        primary = "#F7A8C4",
        secondary = "#88D4C8",
        accent = "#FFD89B",
        text = "#F7EEF2",
        muted = "#A492AD",
        border = "#7B5378",
        danger = "#FF6E7F",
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

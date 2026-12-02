local reg = egotop.container_registry()
egotop.config({
    name = "FullMosaic",
    refresh_rate_ms = 1000,
    fps = 24,
    border = { enabled = true, style = "rounded", color = "#7B5378" },
})
egotop.background({ color = "#141226", opacity = 1.0 })
egotop.header({ enabled = true, format = "{name} | {time}" })

reg:register("header", egotop.container({
    region = "top",
    height = 1,
    transparent = true,
    border = { enabled = false },
    kind = "header",
}))
reg:register("left", egotop.container({
    title = "Info",
    padding = 1,
    layout = { direction = "vertical", gap = 1 },
    content = {
        egotop.text({ content = "Host Overview", layout = { weight = 60 } }),
        egotop.animation({ type = "spinner", style = "braille", fps = 12, text = "Live", layout = { weight = 40 } }),
    },
}))
reg:register("right", egotop.container({
    title = "Telemetry",
    padding = 1,
    content = egotop.telemetry({ "os", "cpu", "topology", "cpu_usage", "ram", "disk_io", "network" }),
}))
reg:layout(egotop.mosaic({
    padding = 1,
    gap = 1,
    direction = "horizontal",
    ratio = 0.45,
    children = { "left", "right" },
}))
reg:start({ "header", "left", "right" })

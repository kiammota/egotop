egotop.config({ name = "Minimal", refresh_rate_ms = 1000, fps = 24 })
egotop.layout({
    padding = 1,
    containers = {
        egotop.container({
            id = "main",
            title = "Main",
            content = { egotop.text({ content = "Minimal Dashboard" }) },
        }),
    },
})

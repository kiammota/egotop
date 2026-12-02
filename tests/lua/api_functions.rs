use crate::harness::LuaTestEnv;
use egotop::config::BorderStyle;

#[test]
fn config_wait_intro_header_footer_and_background_apply_expected_values() {
    let bundle = LuaTestEnv::assert_ok(
        r##"
        egotop.config({
            name = "NeovimStyleTest",
            greeting = "Welcome",
            message = "Telemetry",
            refresh_rate_ms = 500,
            fps = 45,
            time_format = "%H:%M",
            date_format = "%Y-%m-%d",
            view_mode = "dashboard",
            startup_animation = "none",
            use_nerd_fonts = true,
            border = { enabled = true, style = "double", color = "#39FF88" },
        })
        egotop.wait({
            enabled = true,
            message = "Press any key",
            cursor = { enabled = true, character = "_", blink = true, blink_interval_ms = 400 },
        })
        egotop.intro({
            enabled = true,
            script = "animations.fade",
            duration_ms = 1800,
            skippable = true,
        })
        egotop.header({
            enabled = true,
            format = "{name} | {time}",
            color = "#00D9FF",
            align = "center",
            show_fps = true,
        })
        egotop.footer({
            enabled = true,
            text = "Ready",
            color = "#39FF88",
            align = "right",
            fps = 15,
        })
        egotop.background({
            color = "#10121C",
            opacity = 0.85,
            effect = { name = "matrix", fps = 24, speed = 1.5, density = 0.7 },
        })
        "##,
    );

    assert_eq!(bundle.config.general.name, "NeovimStyleTest");
    assert_eq!(bundle.config.general.refresh_rate_ms, 500);
    assert_eq!(bundle.config.general.animation_fps, 45);
    assert_eq!(bundle.config.border.style, Some(BorderStyle::Double));
    assert!(bundle.config.init.wait_for_input);
    assert!(bundle.config.intro.enabled);
    assert_eq!(bundle.config.intro.duration_ms, 1800);
    assert!(bundle.config.header.enabled);
    assert!(bundle.config.header.show_fps);
    assert!(bundle.config.footer.enabled);
    assert_eq!(bundle.config.footer.fps, 15);
    assert!((bundle.config.background.opacity - 0.85).abs() < 1e-4);
    assert_eq!(bundle.effect_specs.len(), 1);
    assert_eq!(bundle.effect_specs[0].name, "matrix");
}

#[test]
fn constructors_return_expected_types_and_shapes() {
    LuaTestEnv::assert_ok(
        r##"
        local txt = egotop.text({
            content = "Hello",
            alignment = "center",
            wrap = true,
            foreground = { color = "#FFFFFF", opacity = 1.0 },
            background = { color = "#101010", opacity = 0.5 },
            layout = { weight = 60, min_size = 2, max_size = 20 },
        })
        assert(txt.node_type == "text")
        assert(txt:type() == "text")

        local anim = egotop.animation({
            type = "spinner",
            style = "braille",
            fps = 12,
            text = "Working",
            color = "#39FF88",
            layout = { weight = 40, min_size = 1 },
        })
        assert(anim.node_type == "animation")
        assert(anim:type() == "animation")

        local tel = egotop.telemetry({ "os", "cpu", "ram", "disk_io" })
        assert(type(tel) == "table" and tel.kind == "canvas")

        local cnv = egotop.canvas("delorean")
        assert(type(cnv) == "table" and cnv.kind == "canvas" and cnv.script == "delorean")

        local logo = egotop.distro_logo()
        assert(type(logo) == "table" and logo.kind == "text")

        local opts = egotop.options({ { label = "Help", cmd = ":help" }, { label = "Quit", cmd = ":quit" } })
        assert(type(opts) == "table" and opts.kind == "text")

        local mos = egotop.mosaic({
            padding = 1,
            gap = 1,
            direction = "horizontal",
            ratio = 0.4,
            children = { "a", "b" },
        })
        assert(type(mos) == "table" and mos.__egotop_mosaic == true)

        local cont = egotop.container({
            id = "box",
            title = "Box",
            padding = 1,
            layout = { direction = "vertical", gap = 1 },
            content = { txt, anim },
        })
        assert(type(cont) == "table" and cont.__egotop_container == true)

        -- egotop.math utilities
        assert(math.abs(egotop.math.clamp(5, 0, 1) - 1) < 1e-6)
        assert(math.abs(egotop.math.lerp(0, 10, 0.25) - 2.5) < 1e-6)
        assert(math.abs(egotop.math.smoothstep(0, 1, 0.5) - 0.5) < 1e-6)
        assert(type(egotop.math.rgb_lerp("#000000", "#FFFFFF", 0.5)) == "table")
        assert(type(egotop.math.rgb_hex("#FFFFFF")) == "string")
        local rgb = egotop.math.hsv_to_rgb(0.0, 1.0, 1.0)
        assert(rgb.r == 255 and rgb.g == 0 and rgb.b == 0)
        assert(type(egotop.math.noise(1.2, 3.4, 5.6)) == "number")
        assert(type(egotop.math.hash(1, 2, 42)) == "number")

        -- egotop.sys / egotop.metrics aliases
        local s1 = egotop.sys()
        local s2 = egotop.metrics()
        assert(type(s1) == "table" and type(s2) == "table")
        assert(type(s1.format_bytes) == "function")
        assert(type(s1.format_uptime) == "function")
        "##,
    );
}

#[test]
fn container_registry_and_container_styles_activate_only_started_containers() {
    let bundle = LuaTestEnv::assert_ok(
        r##"
        local reg = egotop.container_registry()
        reg:register("active_a", egotop.container({ title = "A", content = { egotop.text({ content = "A" }) } }))
        reg:register("active_b", egotop.container({ title = "B", content = { egotop.text({ content = "B" }) } }))
        reg:register("inactive_c", egotop.container({ title = "C", content = { egotop.text({ content = "C" }) } }))

        egotop.container_styles({
            active_a = { opacity = 0.75 },
        })

        reg:layout(egotop.mosaic({
            direction = "horizontal",
            ratio = 0.5,
            children = { "active_a", "active_b" },
        }))
        reg:start({ "active_a", "active_b" })
        "##,
    );

    let active = bundle
        .config
        .ui
        .active_containers
        .as_ref()
        .expect("registry:start must set active_containers");
    let names: Vec<&str> = active.iter().map(String::as_str).collect();
    assert!(names.contains(&"active_a"));
    assert!(names.contains(&"active_b"));
    assert!(
        !names.contains(&"inactive_c"),
        "unstarted container must not be activated"
    );
    assert!(
        (bundle
            .config
            .container_styles
            .get("active_a")
            .and_then(|s| s.opacity)
            .unwrap_or(0.0)
            - 0.75)
            .abs()
            < 1e-4
    );
}

#[test]
fn theme_module_and_custom_theme_table_apply_palette_and_borders() {
    let bundle = LuaTestEnv::assert_ok(
        r##"
        egotop.theme({
            name = "CustomTest",
            background = "#0D1117",
            panel_background = "#161B22",
            primary = "#39FF88",
            secondary = "#58A6FF",
            accent = "#F8D090",
            text = "#E6EDF3",
            muted = "#8B949E",
            border = "#30363D",
            danger = "#FF6E8A",
            borders = {
                top_left = "╭",
                top_right = "╮",
                bottom_left = "╰",
                bottom_right = "╯",
                horizontal = "─",
                vertical = "│",
            },
        })
        "##,
    );

    assert_eq!(bundle.theme_config.name, "CustomTest");
    assert_eq!(bundle.theme_config.primary, "#39FF88");
}

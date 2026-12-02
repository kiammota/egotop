use crate::harness::LuaTestEnv;

#[test]
fn unknown_keys_are_rejected_across_all_validated_api_functions() {
    let cases = [
        (
            r##"egotop.config({ not_a_real_key = 1 })"##,
            "egotop.config()",
        ),
        (r##"egotop.intro({ bogus = true })"##, "egotop.intro()"),
        (
            r##"egotop.wait({ unknown_wait_field = 1 })"##,
            "egotop.wait()",
        ),
        (
            r##"egotop.background({ nope = "#000000" })"##,
            "egotop.background()",
        ),
        (
            r##"egotop.header({ nonexistent = true })"##,
            "egotop.header()",
        ),
        (
            r##"egotop.footer({ bad_footer_key = "x" })"##,
            "egotop.footer()",
        ),
        (
            r##"egotop.theme({ bad_theme_key = "#fff" })"##,
            "egotop.theme()",
        ),
        (
            r##"egotop.layout({ unknown_layout_key = 1, containers = {} })"##,
            "egotop.layout()",
        ),
        (
            r##"egotop.container({ fake_prop = 123 })"##,
            "egotop.container()",
        ),
        (
            r##"egotop.text({ content = "ok", typo_align = "left" })"##,
            "egotop.text()",
        ),
        (
            r##"egotop.animation({ type = "spinner", fake_anim_key = 1 })"##,
            "egotop.animation()",
        ),
        (
            r##"egotop.config({ border = { enabled = true, bogus_border = 1 } })"##,
            "border",
        ),
    ];

    for (code, expected_ctx) in cases {
        LuaTestEnv::assert_err_contains(code, expected_ctx);
    }
}

#[test]
fn wrong_argument_types_and_missing_required_args_fail_cleanly_without_panic() {
    let bad_calls = [
        r##"egotop.config("not a table")"##,
        r##"egotop.background(12345)"##,
        r##"egotop.header(true)"##,
        r##"egotop.footer(nil)"##,
        r##"egotop.text(42)"##,
        r##"egotop.canvas()"##,
        r##"egotop.text({ content = 123 })"##,
        r##"egotop.text({ content = "hi", alignment = "diagonal" })"##,
        r##"egotop.animation({})"##,
        r##"egotop.animation({ type = "nonexistent_animation_kind" })"##,
        r##"egotop.container("bad")"##,
        r##"egotop.canvas({})"##,
        r##"egotop.telemetry("not_a_table")"##,
    ];

    for code in bad_calls {
        assert!(
            LuaTestEnv::load_str(code).is_err(),
            "Expected error for invalid call: {code}"
        );
    }
}

#[test]
fn special_float_values_nan_inf_negative_and_zero_never_corrupt_state() {
    // Validating that NaN / +Inf / -Inf on clamped config fields never produce NaN in Rust state
    let bundle = LuaTestEnv::assert_ok(
        r##"
        local nan = 0/0
        local pinf = math.huge
        local ninf = -math.huge

        egotop.background({
            color = "#101018",
            opacity = nan,
            effect = { name = "matrix", speed = nan, density = pinf },
        })

        local reg = egotop.container_registry()
        reg:register("a", egotop.container({ opacity = ninf, content = { egotop.text({ content = "A" }) } }))
        reg:register("b", egotop.container({ opacity = pinf, content = { egotop.text({ content = "B" }) } }))
        reg:layout(egotop.mosaic({
            direction = "horizontal",
            ratio = nan,
            children = { "a", "b" },
        }))
        reg:start({ "a", "b" })
        "##,
    );

    assert!(
        bundle.config.background.opacity.is_finite()
            && (0.0..=1.0).contains(&bundle.config.background.opacity),
        "background opacity must remain finite in [0,1], got {}",
        bundle.config.background.opacity
    );
    assert!(bundle.effect_specs[0].speed.is_finite());
    assert!(bundle.effect_specs[0].density.is_finite());
    for c in &bundle.config.ui.containers {
        if let Some(op) = c.opacity {
            assert!(op.is_finite() && (0.0..=1.0).contains(&op));
        }
    }

    // Strict node validators must explicitly reject NaN/Inf/negative opacity, weight, speed, density
    for bad_node in [
        r##"egotop.text({ content = "x", foreground = { color = "#FFFFFF", opacity = 0/0 } })"##,
        r##"egotop.text({ content = "x", foreground = { color = "#FFFFFF", opacity = -0.1 } })"##,
        r##"egotop.text({ content = "x", foreground = { color = "#FFFFFF", opacity = 1.5 } })"##,
        r##"egotop.text({ content = "x", layout = { weight = 0 } })"##,
        r##"egotop.text({ content = "x", layout = { weight = -5 } })"##,
        r##"egotop.text({ content = "x", layout = { weight = 0/0 } })"##,
        r##"egotop.text({ content = "x", layout = { weight = math.huge } })"##,
        r##"egotop.animation({ type = "spinner", speed = 0 })"##,
        r##"egotop.animation({ type = "spinner", speed = -1 })"##,
        r##"egotop.animation({ type = "spinner", speed = 0/0 })"##,
        r##"egotop.animation({ type = "spinner", density = 2.5 })"##,
        r##"egotop.intro({ enabled = true, script = "animations.fade", duration = 0/0 })"##,
        r##"egotop.intro({ enabled = true, script = "animations.fade", duration = -5 })"##,
    ] {
        assert!(
            LuaTestEnv::load_str(bad_node).is_err(),
            "Expected strict validation error for: {bad_node}"
        );
    }
}

#[test]
fn all_invalid_config_fixtures_are_rejected_cleanly() {
    let invalid_files = [
        "tests/invalid-configs/syntax_errors.lua",
        "tests/invalid-configs/invalid_arguments.lua",
        "tests/invalid-configs/invalid_types.lua",
        "tests/invalid-configs/missing_arguments.lua",
        "tests/invalid-configs/invalid_properties.lua",
        "tests/invalid-configs/invalid_callbacks.lua",
        "tests/invalid-configs/invalid_lifecycle.lua",
        "tests/invalid-configs/runtime_errors.lua",
    ];

    for file in invalid_files {
        let res = LuaTestEnv::load_file(file);
        assert!(
            res.is_err(),
            "Invalid config fixture '{file}' unexpectedly succeeded!"
        );
    }
}

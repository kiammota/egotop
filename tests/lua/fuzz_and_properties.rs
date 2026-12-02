use crate::harness::LuaTestEnv;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

#[test]
fn fuzz_randomized_configs_and_extreme_values_never_panic() {
    let mut rng = StdRng::seed_from_u64(0xE607_0B17_2026);
    let special_nums = [
        "0",
        "-1",
        "1",
        "0.5",
        "999999",
        "-999999",
        "0/0",
        "math.huge",
        "-math.huge",
        "1e-30",
        "1e30",
    ];
    let bad_types = [
        "nil",
        "true",
        "false",
        "\"\"",
        "\"invalid\"",
        "{}",
        "function() end",
    ];
    let align_opts = [
        "\"left\"",
        "\"center\"",
        "\"right\"",
        "\"justify\"",
        "\"diagonal\"",
        "123",
    ];
    let dir_opts = ["\"horizontal\"", "\"vertical\"", "\"diagonal\"", "true"];

    for iter in 0..120 {
        let op = special_nums[rng.random_range(0..special_nums.len())];
        let ratio = special_nums[rng.random_range(0..special_nums.len())];
        let weight = special_nums[rng.random_range(0..special_nums.len())];
        let align = align_opts[rng.random_range(0..align_opts.len())];
        let dir = dir_opts[rng.random_range(0..dir_opts.len())];
        let extra = if iter % 3 == 0 {
            format!(
                "unknown_fuzz_key_{iter} = {},",
                bad_types[rng.random_range(0..bad_types.len())]
            )
        } else {
            String::new()
        };

        let script = format!(
            r##"
            egotop.background({{ color = "#101018", opacity = {op} }})
            local reg = egotop.container_registry()
            reg:register("p1", egotop.container({{
                title = "Fuzz {iter}",
                opacity = {op},
                {extra}
                layout = {{ direction = {dir}, gap = 1 }},
                content = {{
                    egotop.text({{
                        content = "Node {iter}",
                        alignment = {align},
                        layout = {{ weight = {weight} }},
                    }}),
                }},
            }}))
            reg:register("p2", egotop.container({{
                content = {{ egotop.text({{ content = "Peer" }}) }},
            }}))
            reg:layout(egotop.mosaic({{
                direction = {dir},
                ratio = {ratio},
                children = {{ "p1", "p2" }},
            }}))
            reg:start({{ "p1", "p2" }})
            "##
        );

        // Property: MUST NEVER panic. If Ok, all numeric outputs MUST be finite and within bounds.
        if let Ok(bundle) = LuaTestEnv::load_str(&script) {
            assert!(
                bundle.config.background.opacity.is_finite()
                    && (0.0..=1.0).contains(&bundle.config.background.opacity),
                "Fuzz iter {iter} produced non-finite/out-of-range background opacity"
            );
            for c in &bundle.config.ui.containers {
                if let Some(o) = c.opacity {
                    assert!(o.is_finite() && (0.0..=1.0).contains(&o));
                }
            }
        }
    }
}

#[test]
fn fuzz_canvas_drawing_with_random_coordinates_and_colors_never_panics() {
    let (lua, _buf) = LuaTestEnv::make_canvas_vm(32, 12);
    lua.load(
        r##"
        local coords = { -1000, -1, 0, 1, 15, 31, 32, 9999 }
        local uvs = { -2.0, 0.0, 0.5, 1.0, 2.5 }
        local cols = { nil, "#FFFFFF", "#000000", "invalid_color", "", "transparent" }
        for _, x in ipairs(coords) do
            for _, y in ipairs(coords) do
                canvas:put(x, y, "x", cols[(math.abs(x + y) % #cols) + 1], nil)
            end
        end
        for _, u in ipairs(uvs) do
            for _, v in ipairs(uvs) do
                canvas:dot_uv(u, v, "#39FF88", nil)
                canvas:circle_uv(u, v, 0.25, "#F7A8C4", nil, false)
            end
        end
        "##,
    )
    .exec()
    .expect("Fuzz canvas draws must clip safely without panicking");
}

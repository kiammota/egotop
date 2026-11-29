use egotop::config::Config;
use egotop::lua::{load_lua_config_str, serialize_config_to_lua};

#[test]
fn write_serializer_preserves_explicit_none_option_values() {
    let mut config = Config::default();
    config.footer.icon = None;
    config.header.format = None;

    let source = serialize_config_to_lua(&config).expect("runtime config should serialize");
    let restored = load_lua_config_str(&source, "write-roundtrip-none-test", None)
        .expect("serialized config with explicit None values should reload");

    assert_eq!(restored.config, config);
    assert_eq!(restored.config.footer.icon, None);
    assert_eq!(restored.config.header.format, None);
}

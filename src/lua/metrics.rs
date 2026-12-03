//! Live system metrics store shared with Lua.
//!
//! Rust collects metrics; Lua reads them via `egotop.sys()` / `egotop.metrics()`.
//! No presentation logic lives here.

use crate::system::{SystemSnapshot, format_bytes};
use mlua::{Lua, Table};
use std::sync::{Arc, Mutex, OnceLock};

static METRICS: OnceLock<Arc<Mutex<Option<SystemSnapshot>>>> = OnceLock::new();

fn store() -> &'static Arc<Mutex<Option<SystemSnapshot>>> {
    METRICS.get_or_init(|| Arc::new(Mutex::new(None)))
}

/// Called by the application each frame with the latest snapshot.
pub fn publish(snapshot: &SystemSnapshot) {
    if let Ok(mut guard) = store().lock() {
        *guard = Some(snapshot.clone());
    }
}

/// Build a rich Lua table representing the current system snapshot.
pub fn snapshot_to_lua(lua: &Lua, snap: &SystemSnapshot) -> mlua::Result<Table> {
    let root = lua.create_table()?;

    // OS
    let os = lua.create_table()?;
    os.set("distro", snap.os.distro_name.clone())?;
    os.set("distro_id", snap.os.distro_id.clone())?;
    os.set("kernel", snap.os.kernel.clone())?;
    os.set("arch", snap.os.arch.clone())?;
    os.set("hostname", snap.os.hostname.clone())?;
    os.set("host_model", snap.os.host_model.clone())?;
    os.set("username", snap.os.username.clone())?;
    os.set("shell", snap.os.shell.clone())?;
    os.set("terminal", snap.os.terminal.clone())?;
    os.set("terminal_font", snap.os.terminal_font.clone())?;
    os.set("locale", snap.os.locale.clone())?;
    os.set("gtk_theme", snap.os.gtk_theme.clone())?;
    os.set("icons", snap.os.icons.clone())?;
    os.set("ui_font", snap.os.ui_font.clone())?;
    os.set("cursor_theme", snap.os.cursor_theme.clone())?;
    let pkgs = lua.create_table()?;
    let mut pkg_parts = Vec::new();
    for (i, (mgr, count)) in snap.os.packages.iter().enumerate() {
        let pt = lua.create_table()?;
        pt.set("manager", mgr.clone())?;
        pt.set("count", *count)?;
        pkgs.set(i + 1, pt)?;
        pkg_parts.push(format!("{count} ({mgr})"));
    }
    os.set("packages", pkgs)?;
    if !pkg_parts.is_empty() {
        os.set("packages_human", pkg_parts.join(", "))?;
    }
    let displays = lua.create_table()?;
    for (i, d) in snap.os.displays.iter().enumerate() {
        let dt = lua.create_table()?;
        dt.set("name", d.name.clone())?;
        dt.set("resolution", d.resolution.clone())?;
        dt.set("refresh_hz", d.refresh_hz)?;
        dt.set("size_inches", d.size_inches)?;
        dt.set("internal", d.is_internal)?;
        displays.set(i + 1, dt)?;
    }
    os.set("displays", displays)?;
    root.set("os", os)?;

    // CPU
    let cpu = lua.create_table()?;
    cpu.set("model", snap.hardware.cpu.model.clone())?;
    cpu.set("cores", snap.hardware.cpu.cores)?;
    cpu.set("freq_ghz", snap.hardware.cpu.freq_ghz)?;
    cpu.set("usage", snap.hardware.cpu.usage_percent)?;
    cpu.set("temp", snap.hardware.cpu.temp_celsius)?;
    cpu.set("power_watts", snap.hardware.cpu.power_watts)?;
    let per_core = lua.create_table()?;
    for (i, v) in snap.hardware.cpu.per_core_percent.iter().enumerate() {
        per_core.set(i + 1, *v)?;
    }
    cpu.set("per_core", per_core)?;
    cpu.set(
        "usage_status",
        snap.hardware.cpu.usage_status.status_label(),
    )?;
    cpu.set("temp_status", snap.hardware.cpu.temp_status.status_label())?;
    cpu.set("freq_status", snap.hardware.cpu.freq_status.status_label())?;
    let topo = lua.create_table()?;
    topo.set(
        "architecture",
        snap.hardware.cpu.topology.architecture.as_str(),
    )?;
    topo.set("vendor", snap.hardware.cpu.topology.vendor.as_str())?;
    topo.set("physical_cores", snap.hardware.cpu.topology.physical_cores)?;
    topo.set("logical_cores", snap.hardware.cpu.topology.logical_cores)?;
    topo.set(
        "performance_cores",
        snap.hardware.cpu.topology.performance_cores,
    )?;
    topo.set(
        "efficiency_cores",
        snap.hardware.cpu.topology.efficiency_cores,
    )?;
    cpu.set("topology", topo)?;
    root.set("cpu", cpu)?;

    // Memory
    let mem = lua.create_table()?;
    mem.set("total", snap.hardware.memory.total_bytes)?;
    mem.set("used", snap.hardware.memory.used_bytes)?;
    mem.set("available", snap.hardware.memory.available_bytes)?;
    if let Some(a) = snap.hardware.memory.available_bytes {
        mem.set("available_human", format_bytes(a))?;
    }
    mem.set("cached", snap.hardware.memory.cached_bytes)?;
    if let Some(c) = snap.hardware.memory.cached_bytes {
        mem.set("cached_human", format_bytes(c))?;
    }
    mem.set("free", snap.hardware.memory.free_bytes)?;
    if let Some(f) = snap.hardware.memory.free_bytes {
        mem.set("free_human", format_bytes(f))?;
    }
    mem.set("buffers", snap.hardware.memory.buffers_bytes)?;
    mem.set("usage", snap.hardware.memory.usage_percent())?;
    mem.set("swap_total", snap.hardware.memory.swap_total_bytes)?;
    mem.set("swap_used", snap.hardware.memory.swap_used_bytes)?;
    if let Some(t) = snap.hardware.memory.total_bytes {
        mem.set("total_human", format_bytes(t))?;
    }
    if let Some(u) = snap.hardware.memory.used_bytes {
        mem.set("used_human", format_bytes(u))?;
    }
    mem.set("compressed", snap.hardware.memory.compressed_bytes)?;
    if let Some(c) = snap.hardware.memory.compressed_bytes {
        mem.set("compressed_human", format_bytes(c))?;
    }
    root.set("memory", mem)?;
    root.set("mem", root.get::<Table>("memory")?)?;

    // Disks
    let disks = lua.create_table()?;
    for (i, d) in snap.hardware.disks.iter().enumerate() {
        let t = lua.create_table()?;
        t.set("mount", d.mount_point.clone())?;
        t.set("fs", d.fs_type.clone())?;
        t.set("total", d.total_bytes)?;
        t.set("used", d.used_bytes)?;
        t.set("available", d.available_bytes)?;
        t.set("usage", d.usage_percent())?;
        t.set("total_human", format_bytes(d.total_bytes))?;
        t.set("used_human", format_bytes(d.used_bytes))?;
        disks.set(i + 1, t)?;
        // Also index by mount path
        disks.set(d.mount_point.clone(), disks.get::<Table>(i + 1)?)?;
    }
    root.set("disks", disks)?;

    // GPU
    let gpus = lua.create_table()?;
    for (i, g) in snap.hardware.gpus.iter().enumerate() {
        let t = lua.create_table()?;
        t.set("name", g.name.clone())?;
        t.set("driver", g.driver.clone())?;
        t.set("discrete", g.is_discrete)?;
        t.set("busy", g.busy_percent)?;
        t.set("vram_used", g.vram_used_bytes)?;
        t.set("vram_total", g.vram_total_bytes)?;
        t.set("temp", g.temp_celsius)?;
        t.set("power_watts", g.power_watts)?;
        t.set("clock_mhz", g.clock_mhz)?;
        t.set("vram_clock_mhz", g.vram_clock_mhz)?;
        t.set("pstate", g.pstate.clone())?;
        gpus.set(i + 1, t)?;
    }
    root.set("gpus", gpus)?;

    // Session
    let session = lua.create_table()?;
    session.set("desktop", snap.session.desktop_env.clone())?;
    session.set("wm", snap.session.window_manager.clone())?;
    session.set("type", snap.session.session_type.clone())?;
    session.set("display", snap.session.display.clone())?;
    session.set("cols", snap.session.terminal_cols)?;
    session.set("rows", snap.session.terminal_rows)?;
    session.set("hyprland", snap.session.is_hyprland)?;
    root.set("session", session)?;

    // Activity
    let activity = lua.create_table()?;
    activity.set("uptime", snap.activity.uptime_secs)?;
    activity.set(
        "uptime_human",
        snap.activity.uptime_secs.map(crate::system::format_uptime),
    )?;
    activity.set("load1", snap.activity.load_1m)?;
    activity.set("load5", snap.activity.load_5m)?;
    activity.set("load15", snap.activity.load_15m)?;
    activity.set("processes", snap.activity.process_count)?;
    activity.set("threads", snap.activity.thread_count)?;
    activity.set("runnable_threads", snap.activity.runnable_threads)?;
    activity.set(
        "boot_time",
        snap.activity
            .boot_time
            .map(|bt| bt.format("%Y-%m-%d %H:%M:%S").to_string()),
    )?;
    root.set("activity", activity)?;

    // Network
    let net = lua.create_table()?;
    net.set("rx_bps", snap.network.total_rx_bps)?;
    net.set("tx_bps", snap.network.total_tx_bps)?;
    net.set("rx_bytes", snap.network.total_rx_bytes)?;
    net.set("tx_bytes", snap.network.total_tx_bytes)?;
    let ifaces = lua.create_table()?;
    for (i, iface) in snap.network.interfaces.iter().enumerate() {
        let t = lua.create_table()?;
        t.set("name", iface.name.clone())?;
        t.set("rx_bps", iface.rx_bytes_per_sec)?;
        t.set("tx_bps", iface.tx_bytes_per_sec)?;
        t.set("rx_bytes", iface.rx_bytes)?;
        t.set("tx_bytes", iface.tx_bytes)?;
        t.set("ipv4", iface.ipv4.clone())?;
        ifaces.set(i + 1, t)?;
        ifaces.set(iface.name.clone(), ifaces.get::<Table>(i + 1)?)?;
    }
    net.set("interfaces", ifaces)?;
    root.set("network", net)?;

    // Normalized sensors (thermals, fans, battery) with explicit availability status
    let sensors = lua.create_table()?;
    sensors.set(
        "cpu_temp_status",
        snap.hardware.sensors.cpu_temp.status_label(),
    )?;
    if let Some(reason) = snap.hardware.sensors.cpu_temp.reason() {
        sensors.set("cpu_temp_reason", reason)?;
    }
    let thermals = lua.create_table()?;
    for (i, th) in snap.hardware.sensors.thermals.iter().enumerate() {
        let t = lua.create_table()?;
        t.set("label", th.label.clone())?;
        t.set("temp", th.temp_celsius.as_option().copied())?;
        t.set("status", th.temp_celsius.status_label())?;
        thermals.set(i + 1, t)?;
    }
    sensors.set("thermals", thermals)?;
    let fans = lua.create_table()?;
    for (i, f) in snap.hardware.sensors.fans.iter().enumerate() {
        let t = lua.create_table()?;
        t.set("label", f.label.clone())?;
        t.set("rpm", f.rpm.as_option().copied())?;
        t.set("status", f.rpm.status_label())?;
        fans.set(i + 1, t)?;
    }
    sensors.set("fans", fans)?;
    if let Some(batt) = &snap.hardware.sensors.battery {
        let bt = lua.create_table()?;
        bt.set("percent", batt.percent.as_option().copied())?;
        bt.set("percent_status", batt.percent.status_label())?;
        bt.set("charging", batt.charging.as_option().copied())?;
        bt.set("power_watts", batt.power_watts.as_option().copied())?;
        bt.set("health_percent", batt.health_percent.as_option().copied())?;
        sensors.set("battery", bt)?;
    }
    root.set("sensors", sensors)?;

    // Normalized disk I/O throughput
    let disk_io = lua.create_table()?;
    disk_io.set("status", snap.hardware.disk_io.status_label())?;
    if let Some(dio) = snap.hardware.disk_io.as_option() {
        disk_io.set("read_bytes", dio.read_bytes)?;
        disk_io.set("write_bytes", dio.write_bytes)?;
        disk_io.set("read_bps", dio.read_bps)?;
        disk_io.set("write_bps", dio.write_bps)?;
    }
    root.set("disk_io", disk_io)?;

    // Histories (for graphs)
    let cpu_hist = lua.create_table()?;
    for (i, v) in snap.cpu_history.iter().enumerate() {
        cpu_hist.set(i + 1, *v)?;
    }
    root.set("cpu_history", cpu_hist)?;
    let mem_hist = lua.create_table()?;
    for (i, v) in snap.mem_history.iter().enumerate() {
        mem_hist.set(i + 1, *v)?;
    }
    root.set("mem_history", mem_hist)?;
    let net_rx_hist = lua.create_table()?;
    for (i, value) in snap.net_rx_history.iter().enumerate() {
        net_rx_hist.set(i + 1, *value)?;
    }
    root.set("net_rx_history", net_rx_hist)?;
    let net_tx_hist = lua.create_table()?;
    for (i, value) in snap.net_tx_history.iter().enumerate() {
        net_tx_hist.set(i + 1, *value)?;
    }
    root.set("net_tx_history", net_tx_hist)?;

    // Helpers
    let format_bytes_fn = lua.create_function(|_, n: u64| Ok(format_bytes(n)))?;
    root.set("format_bytes", format_bytes_fn)?;
    let format_uptime_fn = lua.create_function(|_, n: u64| Ok(crate::system::format_uptime(n)))?;
    root.set("format_uptime", format_uptime_fn)?;

    // Clock helpers (no presentation — just values)
    let now = chrono::Local::now();
    root.set("time", now.format("%H:%M:%S").to_string())?;
    root.set("date", now.format("%Y-%m-%d").to_string())?;
    root.set("datetime", now.format("%Y-%m-%d %H:%M:%S").to_string())?;

    Ok(root)
}

/// Returns the latest published snapshot as a Lua table. Before the first collection,
/// the same top-level and nested tables are present, with unavailable scalar metrics omitted.
pub fn current_snapshot_to_lua(lua: &Lua) -> mlua::Result<Table> {
    let snapshot = store()
        .lock()
        .map_err(|error| mlua::Error::runtime(error.to_string()))?
        .clone();
    match snapshot {
        Some(snapshot) => snapshot_to_lua(lua, &snapshot),
        None => empty_snapshot_to_lua(lua),
    }
}

fn empty_snapshot_to_lua(lua: &Lua) -> mlua::Result<Table> {
    let root = lua.create_table()?;
    for key in [
        "os", "cpu", "memory", "disks", "gpus", "session", "activity", "network", "sensors",
        "disk_io",
    ] {
        root.set(key, lua.create_table()?)?;
    }
    root.set("mem", root.get::<Table>("memory")?)?;
    {
        let cpu_tbl = root.get::<Table>("cpu")?;
        cpu_tbl.set("per_core", lua.create_table()?)?;
        cpu_tbl.set("topology", lua.create_table()?)?;
        cpu_tbl.set("usage_status", "temporarily_unavailable")?;
        cpu_tbl.set("temp_status", "temporarily_unavailable")?;
        cpu_tbl.set("freq_status", "temporarily_unavailable")?;
    }
    {
        let net_tbl = root.get::<Table>("network")?;
        net_tbl.set("interfaces", lua.create_table()?)?;
    }
    {
        let sensors_tbl = root.get::<Table>("sensors")?;
        sensors_tbl.set("cpu_temp_status", "temporarily_unavailable")?;
        sensors_tbl.set("thermals", lua.create_table()?)?;
        sensors_tbl.set("fans", lua.create_table()?)?;
    }
    {
        let dio_tbl = root.get::<Table>("disk_io")?;
        dio_tbl.set("status", "temporarily_unavailable")?;
    }
    for key in [
        "cpu_history",
        "mem_history",
        "net_rx_history",
        "net_tx_history",
    ] {
        root.set(key, lua.create_table()?)?;
    }
    root.set(
        "format_bytes",
        lua.create_function(|_, n: u64| Ok(format_bytes(n)))?,
    )?;
    root.set(
        "format_uptime",
        lua.create_function(|_, n: u64| Ok(crate::system::format_uptime(n)))?,
    )?;
    let now = chrono::Local::now();
    root.set("time", now.format("%H:%M:%S").to_string())?;
    root.set("date", now.format("%Y-%m-%d").to_string())?;
    root.set("datetime", now.format("%Y-%m-%d %H:%M:%S").to_string())?;
    Ok(root)
}

/// Registers the metrics functions on an `egotop` table.
pub fn register_sys_api(lua: &Lua, egotop: &Table) -> mlua::Result<()> {
    let read = lua.create_function(|lua, ()| current_snapshot_to_lua(lua))?;
    egotop.set("sys", read.clone())?;
    egotop.set("metrics", read)?;
    crate::lua::processes::register_process_api(lua, egotop)?;
    crate::lua::editor::register_interaction_helpers(lua, egotop)?;
    Ok(())
}

/// Installs the read-only metrics namespace used by isolated canvas and animation VMs.
/// The full configuration VM replaces this table with its complete `egotop` API afterwards.
pub fn register_sys_globals(lua: &Lua) -> mlua::Result<()> {
    let egotop = lua.create_table()?;
    register_sys_api(lua, &egotop)?;
    crate::lua::render_api::register_render_v2_api(lua, &egotop)?;
    egotop.set("math", crate::lua::canvas::create_math_table(lua)?)?;
    lua.globals().set("egotop", egotop)?;
    Ok(())
}

/// Adds an immutable-in-practice metrics snapshot to a callback context.
/// Lua owns presentation; this table contains only collected data and formatter helpers.
pub fn attach_to_context(lua: &Lua, context: &Table) -> mlua::Result<()> {
    let snapshot = current_snapshot_to_lua(lua)?;
    context.set("sys", snapshot.clone())?;
    context.set("metrics", snapshot)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_snapshot_has_a_stable_documented_shape() {
        let lua = Lua::new();
        let mut collector = crate::system::SystemCollector::new();
        let snapshot = collector.collect(100, 30);
        let table = snapshot_to_lua(&lua, &snapshot).expect("snapshot should convert to Lua");
        lua.globals().set("sys", table).unwrap();
        lua.load(
            r#"
            assert(type(sys.os) == "table")
            assert(type(sys.cpu) == "table")
            assert(type(sys.cpu.per_core) == "table")
            assert(type(sys.memory) == "table" and sys.mem == sys.memory)
            assert(type(sys.disks) == "table")
            assert(type(sys.gpus) == "table")
            assert(type(sys.session) == "table")
            assert(type(sys.activity) == "table")
            assert(type(sys.network) == "table")
            assert(type(sys.network.interfaces) == "table")
            assert(type(sys.cpu_history) == "table")
            assert(type(sys.mem_history) == "table")
            assert(type(sys.net_rx_history) == "table")
            assert(type(sys.net_tx_history) == "table")
            assert(type(sys.format_bytes) == "function")
            assert(type(sys.format_uptime) == "function")
            assert(type(sys.time) == "string")
            assert(type(sys.date) == "string")
            assert(type(sys.datetime) == "string")
            assert(sys.format_bytes(1024) ~= "")
            assert(sys.format_uptime(65) ~= "")
            "#,
        )
        .exec()
        .expect("documented metrics shape should be available");
    }

    #[test]
    fn isolated_metrics_namespace_and_context_are_available_before_first_sample() {
        let lua = Lua::new();
        register_sys_globals(&lua).unwrap();
        let context = lua.create_table().unwrap();
        attach_to_context(&lua, &context).unwrap();
        lua.globals().set("ctx", context).unwrap();
        lua.load(
            r#"
            local live = egotop.sys()
            assert(type(live) == "table")
            assert(type(live.os) == "table")
            assert(type(live.cpu) == "table")
            assert(type(live.memory) == "table")
            assert(type(ctx.sys) == "table")
            assert(ctx.sys == ctx.metrics)
            assert(type(ctx.sys.network.interfaces) == "table")
            "#,
        )
        .exec()
        .expect("metrics should have a stable empty shape before collection");
    }
}

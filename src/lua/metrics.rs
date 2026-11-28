//! Live system metrics store shared with Lua.
//!
//! Rust collects metrics; Lua reads them via `egotop.sys()` / `egotop.metrics()`.
//! No presentation logic lives here.

use crate::system::{format_bytes, SystemSnapshot};
use mlua::{Lua, Table, Value};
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
    os.set("shell", snap.os.shell.clone())?;
    os.set("terminal", snap.os.terminal.clone())?;
    root.set("os", os)?;

    // CPU
    let cpu = lua.create_table()?;
    cpu.set("model", snap.hardware.cpu.model.clone())?;
    cpu.set("cores", snap.hardware.cpu.cores)?;
    cpu.set("freq_ghz", snap.hardware.cpu.freq_ghz)?;
    cpu.set("usage", snap.hardware.cpu.usage_percent)?;
    cpu.set("temp", snap.hardware.cpu.temp_celsius)?;
    let per_core = lua.create_table()?;
    for (i, v) in snap.hardware.cpu.per_core_percent.iter().enumerate() {
        per_core.set(i + 1, *v)?;
    }
    cpu.set("per_core", per_core)?;
    root.set("cpu", cpu)?;

    // Memory
    let mem = lua.create_table()?;
    mem.set("total", snap.hardware.memory.total_bytes)?;
    mem.set("used", snap.hardware.memory.used_bytes)?;
    mem.set("available", snap.hardware.memory.available_bytes)?;
    mem.set("usage", snap.hardware.memory.usage_percent())?;
    mem.set("swap_total", snap.hardware.memory.swap_total_bytes)?;
    mem.set("swap_used", snap.hardware.memory.swap_used_bytes)?;
    if let Some(t) = snap.hardware.memory.total_bytes {
        mem.set("total_human", format_bytes(t))?;
    }
    if let Some(u) = snap.hardware.memory.used_bytes {
        mem.set("used_human", format_bytes(u))?;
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
        snap.activity
            .uptime_secs
            .map(crate::system::format_uptime),
    )?;
    activity.set("load1", snap.activity.load_1m)?;
    activity.set("load5", snap.activity.load_5m)?;
    activity.set("load15", snap.activity.load_15m)?;
    activity.set("processes", snap.activity.process_count)?;
    activity.set("threads", snap.activity.thread_count)?;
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

    // Helpers
    let format_bytes_fn = lua.create_function(|_, n: u64| Ok(format_bytes(n)))?;
    root.set("format_bytes", format_bytes_fn)?;
    let format_uptime_fn =
        lua.create_function(|_, n: u64| Ok(crate::system::format_uptime(n)))?;
    root.set("format_uptime", format_uptime_fn)?;

    // Clock helpers (no presentation — just values)
    let now = chrono::Local::now();
    root.set("time", now.format("%H:%M:%S").to_string())?;
    root.set("date", now.format("%Y-%m-%d").to_string())?;
    root.set("datetime", now.format("%Y-%m-%d %H:%M:%S").to_string())?;

    Ok(root)
}

/// Register `egotop.sys` / `egotop.metrics` on the egotop table.
pub fn register_sys_api(lua: &Lua, egotop: &Table) -> mlua::Result<()> {
    let read = lua.create_function(|lua, ()| {
        let guard = store().lock().map_err(|e| mlua::Error::runtime(e.to_string()))?;
        match guard.as_ref() {
            Some(snap) => Ok(Value::Table(snapshot_to_lua(lua, snap)?)),
            None => {
                // Empty placeholder so scripts do not error before first frame
                let empty = lua.create_table()?;
                empty.set("os", lua.create_table()?)?;
                empty.set("cpu", lua.create_table()?)?;
                empty.set("memory", lua.create_table()?)?;
                empty.set("activity", lua.create_table()?)?;
                empty.set("session", lua.create_table()?)?;
                empty.set("network", lua.create_table()?)?;
                empty.set("time", "--:--:--")?;
                empty.set("date", "----/--/--")?;
                Ok(Value::Table(empty))
            }
        }
    })?;
    egotop.set("sys", read.clone())?;
    egotop.set("metrics", read)?;
    Ok(())
}

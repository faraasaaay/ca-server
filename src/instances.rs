//! Multi-instance registry with shared `jdk25/` and `playit/` directories.
//!
//! Each instance keeps its own isolated `calcite/`, `velocity/`, `world/`,
//! `logs/`, Calcite version track, and non-overlapping port assignment, while
//! reusing the shared JDK 25 and Playit.gg daemon binaries.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use crate::app_prefs::app_data_root;
use crate::backend::{BenchLayout, CalciteArchVariant, Properties, VelocityConfig};
use crate::playit_ipc::{json_escape, parse_json};

/// Proxy & Bedrock backend mode for an instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyBackend {
    /// No proxy; Calcite listens directly (Java-only, 0 MB proxy overhead).
    Direct,
    /// Native Go proxy + managed native GeyserLite (no JDK, ~90–120 MB RAM).
    Gate,
    /// Legacy JVM Velocity + Geyser + Floodgate (for Java proxy plugins).
    Velocity,
}

impl ProxyBackend {
    pub fn id(self) -> &'static str {
        match self {
            ProxyBackend::Direct => "direct",
            ProxyBackend::Gate => "gate",
            ProxyBackend::Velocity => "velocity",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "direct" | "false" | "none" => Some(ProxyBackend::Direct),
            "gate" | "geyserlite" => Some(ProxyBackend::Gate),
            "velocity" | "true" => Some(ProxyBackend::Velocity),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ProxyBackend::Direct => "Direct (Java only)",
            ProxyBackend::Gate => "Gate + GeyserLite",
            ProxyBackend::Velocity => "Velocity + Geyser",
        }
    }

    pub fn is_proxied(self) -> bool {
        !matches!(self, ProxyBackend::Direct)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceEntry {
    pub id: String,
    pub name: String,
    pub root: PathBuf,
    pub calcite_version: Option<String>,
    pub proxy_enabled: bool,
    pub proxy_backend: ProxyBackend,
    pub velocity_port: u16,
    pub calcite_port: u16,
    pub geyser_udp_port: u16,
    pub rcon_port: u16,
    pub velocity_heap_mb: u32,
}

impl InstanceEntry {
    pub fn layout(&self) -> BenchLayout {
        BenchLayout::new(self.root.clone())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstanceRegistry {
    pub active_id: String,
    pub instances: Vec<InstanceEntry>,
}

pub fn instances_file() -> PathBuf {
    app_data_root().join("instances.json")
}

pub fn shared_root() -> PathBuf {
    app_data_root().join("shared")
}

pub fn shared_jdk_dir() -> PathBuf {
    shared_root().join("jdk25")
}

pub fn shared_gate_dir() -> PathBuf {
    shared_root().join("gate")
}

pub fn shared_gate_exe() -> PathBuf {
    shared_gate_dir().join("gate.exe")
}

pub fn shared_playit_dir() -> PathBuf {
    shared_root().join("playit")
}

pub fn shared_playitd_exe() -> PathBuf {
    shared_playit_dir().join("playitd.exe")
}

pub fn shared_playit_toml() -> PathBuf {
    shared_playit_dir().join("playit.toml")
}

pub fn default_instances_dir() -> PathBuf {
    app_data_root().join("instances")
}

pub fn slugify_instance_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "server".to_string()
    } else {
        trimmed
    }
}

fn is_port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Allocate a conflict-free `(velocity_port, calcite_port, geyser_udp_port, rcon_port)`
/// tuple that does not overlap any registered instance or listening socket.
pub fn allocate_ports(registry: &InstanceRegistry) -> (u16, u16, u16, u16) {
    let mut used_tcp: Vec<u16> = Vec::new();
    let mut used_udp: Vec<u16> = Vec::new();
    let mut used_rcon: Vec<u16> = Vec::new();
    for inst in &registry.instances {
        used_tcp.push(inst.velocity_port);
        used_tcp.push(inst.calcite_port);
        used_udp.push(inst.geyser_udp_port);
        used_rcon.push(inst.rcon_port);
    }

    let mut vel = 25565u16;
    while used_tcp.contains(&vel) || used_tcp.contains(&(vel + 1)) || !is_port_free(vel) || !is_port_free(vel + 1) {
        vel = vel.saturating_add(2);
        if vel > 35000 {
            vel = 25565;
            break;
        }
    }
    let cal = vel.saturating_add(1);

    let mut geyser = 19132u16;
    while used_udp.contains(&geyser) {
        geyser = geyser.saturating_add(1);
    }

    let mut rcon = 25575u16;
    while used_rcon.contains(&rcon) {
        rcon = rcon.saturating_add(1);
    }

    (vel, cal, geyser, rcon)
}

impl InstanceRegistry {
    /// Load `instances.json`, migrating an existing single bench in-place on first run.
    pub fn load_or_migrate() -> Self {
        if let Ok(raw) = fs::read_to_string(instances_file()) {
            if let Some(reg) = Self::from_json(&raw) {
                if !reg.instances.is_empty() {
                    return reg;
                }
            }
        }
        let legacy = BenchLayout::load_or_default();
        let proxy_enabled = crate::backend::load_proxy_stack_enabled(&legacy);
        let calcite_version = crate::backend::load_calcite_meta(&legacy)
            .and_then(|m| m.target_version.or((!m.version.is_empty()).then_some(m.version)));
        let (velocity_port, calcite_port) = read_existing_ports(&legacy, proxy_enabled);
        let entry = InstanceEntry {
            id: "default".to_string(),
            name: "Main Server".to_string(),
            root: legacy.root().to_path_buf(),
            calcite_version,
            proxy_enabled,
            proxy_backend: if proxy_enabled {
                ProxyBackend::Velocity
            } else {
                ProxyBackend::Direct
            },
            velocity_port,
            calcite_port,
            geyser_udp_port: 19132,
            rcon_port: 25575,
            velocity_heap_mb: 512,
        };
        let reg = Self {
            active_id: entry.id.clone(),
            instances: vec![entry],
        };
        let _ = reg.save();
        reg
    }

    pub fn active(&self) -> Option<&InstanceEntry> {
        self.instances
            .iter()
            .find(|i| i.id == self.active_id)
            .or_else(|| self.instances.first())
    }

    pub fn active_mut(&mut self) -> Option<&mut InstanceEntry> {
        let id = self.active_id.clone();
        if let Some(pos) = self.instances.iter().position(|i| i.id == id) {
            self.instances.get_mut(pos)
        } else {
            self.instances.first_mut()
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = instances_file();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, self.to_json()).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }

    pub fn unique_id(&self, name: &str) -> String {
        let base = slugify_instance_id(name);
        if !self.instances.iter().any(|i| i.id == base) {
            return base;
        }
        let mut n = 2usize;
        loop {
            let candidate = format!("{base}-{n}");
            if !self.instances.iter().any(|i| i.id == candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    /// Create a new isolated instance entry with pre-configured ports, world name,
    /// seed, gamemode, difficulty, and Calcite version track.
    #[allow(clippy::too_many_arguments)]
    pub fn create_instance(
        &mut self,
        name: String,
        base_dir: Option<PathBuf>,
        calcite_version: Option<String>,
        proxy_backend: ProxyBackend,
        seed: &str,
        gamemode: &str,
        difficulty: &str,
        velocity_heap_mb: u32,
    ) -> Result<InstanceEntry, String> {
        let proxy_enabled = proxy_backend.is_proxied();
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Instance name cannot be empty.".to_string());
        }
        let id = self.unique_id(trimmed);
        let root = base_dir
            .unwrap_or_else(default_instances_dir)
            .join(&id);
        let (velocity_port, calcite_port, geyser_udp_port, rcon_port) = allocate_ports(self);

        let entry = InstanceEntry {
            id: id.clone(),
            name: trimmed.to_string(),
            root: root.clone(),
            calcite_version: calcite_version.clone().filter(|s| !s.trim().is_empty()),
            proxy_enabled,
            proxy_backend,
            velocity_port,
            calcite_port,
            geyser_udp_port,
            rcon_port,
            velocity_heap_mb: velocity_heap_mb.clamp(256, 8192),
        };

        let layout = entry.layout();
        fs::create_dir_all(layout.calcite_dir()).map_err(|e| e.to_string())?;
        fs::create_dir_all(layout.logs_dir()).map_err(|e| e.to_string())?;
        fs::create_dir_all(layout.downloads_dir()).map_err(|e| e.to_string())?;
        match proxy_backend {
            ProxyBackend::Gate => {
                fs::create_dir_all(layout.gate_dir()).map_err(|e| e.to_string())?;
            }
            ProxyBackend::Velocity => {
                fs::create_dir_all(layout.velocity_plugins_dir()).map_err(|e| e.to_string())?;
            }
            ProxyBackend::Direct => {}
        }

        // Pre-seed server.properties with tuned defaults and non-overlapping port.
        let mut props = crate::backend::default_server_properties_for_mode(proxy_enabled);
        props.set(
            "server-port",
            if proxy_enabled {
                calcite_port.to_string()
            } else {
                velocity_port.to_string()
            },
        );
        props.set(
            "server-ip",
            if proxy_enabled { "127.0.0.1" } else { "0.0.0.0" },
        );
        props.set("level-name", "world");
        props.set("level-seed", seed.trim());
        props.set("gamemode", gamemode.trim());
        props.set("difficulty", difficulty.trim());
        props.set("motd", trimmed);
        props.set("rcon.port", rcon_port.to_string());
        props
            .save(&layout.server_properties())
            .map_err(|e| e.to_string())?;

        // Pre-seed velocity.toml matching the allocated ports only when Velocity mode.
        if proxy_backend == ProxyBackend::Velocity {
            let toml = format!(
                "config-version = \"2.9\"\nbind = \"0.0.0.0:{velocity_port}\"\nonline-mode = false\nplayer-info-forwarding-mode = \"modern\"\nforwarding-secret-file = \"forwarding.secret\"\n\n[servers]\nlobby = \"127.0.0.1:{calcite_port}\"\ntry = [\"lobby\"]\n\n[forced-hosts]\n"
            );
            fs::write(layout.velocity_toml(), toml).map_err(|e| e.to_string())?;
        }

        // Persist target Calcite version track before setup runs.
        if entry.calcite_version.is_some() {
            let meta = crate::backend::CalciteInstallMeta {
                version: String::new(),
                tag: String::new(),
                commit: String::new(),
                protocol: None,
                plugin_api: None,
                built: String::new(),
                variant: CalciteArchVariant::detect_host(),
                target_version: entry.calcite_version.clone(),
                skipped_tag: None,
                updated_at: String::new(),
            };
            let _ = crate::backend::save_calcite_meta(&layout, &meta);
        }

        // Persist proxy backend mode (also writes gate/config.yml when Gate).
        let _ = crate::backend::apply_proxy_backend_mode(&layout, proxy_backend);

        self.instances.push(entry.clone());
        self.active_id = id;
        self.save()?;
        let _ = BenchLayout::save_bench_root(&root);
        Ok(entry)
    }

    /// Delete an instance from the registry and optionally delete its folder on disk.
    pub fn remove_instance(&mut self, id: &str, delete_files: bool) -> Result<Option<InstanceEntry>, String> {
        if self.instances.len() <= 1 {
            return Err("At least one server instance must remain.".to_string());
        }
        let Some(pos) = self.instances.iter().position(|i| i.id == id) else {
            return Err("Instance not found.".to_string());
        };
        let removed = self.instances.remove(pos);
        if self.active_id == id {
            if let Some(first) = self.instances.first() {
                self.active_id = first.id.clone();
                let _ = BenchLayout::save_bench_root(&first.root);
            }
        }
        self.save()?;
        if delete_files && removed.root.exists() {
            fs::remove_dir_all(&removed.root)
                .map_err(|e| format!("Removed from list, but couldn't delete folder: {e}"))?;
        }
        Ok(Some(removed))
    }

    pub fn update_active_root(&mut self, new_root: &Path) {
        if let Some(active) = self.active_mut() {
            active.root = new_root.to_path_buf();
            let _ = self.save();
        }
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let root = parse_json(text).ok()?;
        let active_id = root.get_str("active_id").unwrap_or_default().to_string();
        let arr = root.get_array("instances")?;
        let mut instances = Vec::new();
        for item in arr {
            let id = item.get_str("id")?.to_string();
            let name = item.get_str("name").unwrap_or(&id).to_string();
            let path = PathBuf::from(item.get_str("root")?);
            let calcite_version = item
                .get_str("calcite_version")
                .map(str::to_string)
                .filter(|s| !s.is_empty());
            let proxy_enabled = item.get_bool("proxy_enabled").unwrap_or(true);
            let proxy_backend = item
                .get_str("proxy_backend")
                .and_then(ProxyBackend::from_id)
                .unwrap_or(if proxy_enabled {
                    ProxyBackend::Velocity
                } else {
                    ProxyBackend::Direct
                });
            let velocity_port = item.get_u64("velocity_port").unwrap_or(25565) as u16;
            let calcite_port = item.get_u64("calcite_port").unwrap_or(25566) as u16;
            let geyser_udp_port = item.get_u64("geyser_udp_port").unwrap_or(19132) as u16;
            let rcon_port = item.get_u64("rcon_port").unwrap_or(25575) as u16;
            let velocity_heap_mb = (item.get_u64("velocity_heap_mb").unwrap_or(512) as u32)
                .clamp(256, 8192);
            instances.push(InstanceEntry {
                id,
                name,
                root: path,
                calcite_version,
                proxy_enabled: proxy_backend.is_proxied(),
                proxy_backend,
                velocity_port,
                calcite_port,
                geyser_udp_port,
                rcon_port,
                velocity_heap_mb,
            });
        }
        Some(Self {
            active_id,
            instances,
        })
    }

    pub fn to_json(&self) -> String {
        let mut out = format!(
            "{{\n  \"active_id\": \"{}\",\n  \"instances\": [\n",
            json_escape(&self.active_id)
        );
        for (ix, inst) in self.instances.iter().enumerate() {
            if ix > 0 {
                out.push_str(",\n");
            }
            let ver = inst
                .calcite_version
                .as_deref()
                .map(|v| format!("\"{}\"", json_escape(v)))
                .unwrap_or_else(|| "null".to_string());
            out.push_str(&format!(
                "    {{\n      \"id\": \"{}\",\n      \"name\": \"{}\",\n      \"root\": \"{}\",\n      \"calcite_version\": {},\n      \"proxy_enabled\": {},\n      \"proxy_backend\": \"{}\",\n      \"velocity_port\": {},\n      \"calcite_port\": {},\n      \"geyser_udp_port\": {},\n      \"rcon_port\": {},\n      \"velocity_heap_mb\": {}\n    }}",
                json_escape(&inst.id),
                json_escape(&inst.name),
                json_escape(&inst.root.to_string_lossy()),
                ver,
                inst.proxy_backend.is_proxied(),
                inst.proxy_backend.id(),
                inst.velocity_port,
                inst.calcite_port,
                inst.geyser_udp_port,
                inst.rcon_port,
                inst.velocity_heap_mb,
            ));
        }
        out.push_str("\n  ]\n}\n");
        out
    }
}

fn read_existing_ports(layout: &BenchLayout, proxy_enabled: bool) -> (u16, u16) {
    let vel = fs::read_to_string(layout.velocity_toml())
        .ok()
        .and_then(|t| {
            VelocityConfig::parse(&t)
                .bind()
                .and_then(|b| b.rsplit(':').next())
                .and_then(|p| p.parse::<u16>().ok())
        })
        .unwrap_or(25565);
    let cal = Properties::load(&layout.server_properties())
        .ok()
        .and_then(|p| p.get("server-port").and_then(|v| v.trim().parse::<u16>().ok()))
        .unwrap_or(if proxy_enabled { 25566 } else { 25565 });
    (vel, cal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugifies_instance_names() {
        assert_eq!(slugify_instance_id("Survival SMP 26.4!"), "survival-smp-26-4");
        assert_eq!(slugify_instance_id("   "), "server");
    }

    #[test]
    fn allocates_non_overlapping_ports() {
        let reg = InstanceRegistry {
            active_id: "a".into(),
            instances: vec![InstanceEntry {
                id: "a".into(),
                name: "A".into(),
                root: PathBuf::from("a"),
                calcite_version: None,
                proxy_enabled: true,
                proxy_backend: ProxyBackend::Velocity,
                velocity_port: 25565,
                calcite_port: 25566,
                geyser_udp_port: 19132,
                rcon_port: 25575,
                velocity_heap_mb: 1024,
            }],
        };
        let (vel, cal, geyser, rcon) = allocate_ports(&reg);
        assert_ne!(vel, 25565);
        assert_eq!(cal, vel + 1);
        assert_eq!(geyser, 19133);
        assert_eq!(rcon, 25576);
    }

    #[test]
    fn registry_json_round_trips() {
        let reg = InstanceRegistry {
            active_id: "smp".into(),
            instances: vec![InstanceEntry {
                id: "smp".into(),
                name: "SMP".into(),
                root: PathBuf::from(r"D:\Servers\smp"),
                calcite_version: Some("26.4".into()),
                proxy_enabled: true,
                proxy_backend: ProxyBackend::Velocity,
                velocity_port: 25565,
                calcite_port: 25566,
                geyser_udp_port: 19132,
                rcon_port: 25575,
                velocity_heap_mb: 1024,
            }],
        };
        assert_eq!(InstanceRegistry::from_json(&reg.to_json()).unwrap(), reg);
    }
}

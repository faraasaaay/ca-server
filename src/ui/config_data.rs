//! Declarative configuration schema for `server.properties`,
//! `calcite.properties`, and `velocity.toml`. App preferences, storage,
//! and updates live on the dedicated Settings page.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConfigSectionFilter {
    All,
    Server,
    Gameplay,
    World,
    Performance,
    Security,
    Proxy,
    Advanced,
}

impl ConfigSectionFilter {
    pub(super) fn label(self) -> &'static str {
        match self {
            ConfigSectionFilter::All => "All",
            ConfigSectionFilter::Server => "Server",
            ConfigSectionFilter::Gameplay => "Gameplay",
            ConfigSectionFilter::World => "World",
            ConfigSectionFilter::Performance => "Performance",
            ConfigSectionFilter::Security => "Security",
            ConfigSectionFilter::Proxy => "Proxy",
            ConfigSectionFilter::Advanced => "Advanced",
        }
    }

    pub(super) fn section_name(self) -> Option<&'static str> {
        match self {
            ConfigSectionFilter::All => None,
            ConfigSectionFilter::Server => Some("Server"),
            ConfigSectionFilter::Gameplay => Some("Gameplay"),
            ConfigSectionFilter::World => Some("World generation"),
            ConfigSectionFilter::Performance => Some("Performance"),
            ConfigSectionFilter::Security => Some("Security & network"),
            ConfigSectionFilter::Proxy => Some("Velocity & forwarding"),
            ConfigSectionFilter::Advanced => Some("Advanced (Packs, Query & RCON)"),
        }
    }
}

pub(super) const CONFIG_FILTERS: &[ConfigSectionFilter] = &[
    ConfigSectionFilter::All,
    ConfigSectionFilter::Server,
    ConfigSectionFilter::Gameplay,
    ConfigSectionFilter::World,
    ConfigSectionFilter::Performance,
    ConfigSectionFilter::Security,
    ConfigSectionFilter::Proxy,
    ConfigSectionFilter::Advanced,
];

#[derive(Clone, Copy)]
pub(super) enum FieldKind {
    Text,
    Bool,
    Choice,
}

#[derive(Clone, Copy)]
pub(super) struct ConfigField {
    /// `server.properties` key, `calcite-*` for `calcite.properties`, or `velocity-*` for `velocity.toml`.
    pub(super) key: &'static str,
    pub(super) label: &'static str,
    pub(super) help: &'static str,
    pub(super) section: &'static str,
    pub(super) kind: FieldKind,
    pub(super) options: &'static [&'static str],
    pub(super) default: &'static str,
}

pub(super) const CONFIG_FIELDS: &[ConfigField] = &[
    // -- Server --
    ConfigField { key: "motd", label: "MOTD", help: "Message shown in the server list", section: "Server", kind: FieldKind::Text, options: &[], default: "A Minecraft Server" },
    ConfigField { key: "server-port", label: "Server port", help: "Calcite listens on this port; Velocity's lobby follows it", section: "Server", kind: FieldKind::Text, options: &[], default: "25566" },
    ConfigField { key: "server-ip", label: "Bind address", help: "127.0.0.1 keeps Calcite reachable only by the proxy", section: "Server", kind: FieldKind::Text, options: &[], default: "127.0.0.1" },
    ConfigField { key: "max-players", label: "Max players", help: "Upper limit on concurrent players", section: "Server", kind: FieldKind::Text, options: &[], default: "20" },
    ConfigField { key: "player-idle-timeout", label: "Idle timeout", help: "Minutes before an idle player is kicked (0 disables)", section: "Server", kind: FieldKind::Text, options: &[], default: "0" },
    ConfigField { key: "enable-status", label: "Enable status", help: "Answer server-list pings", section: "Server", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "hide-online-players", label: "Hide online players", help: "Do not list players in the server list", section: "Server", kind: FieldKind::Bool, options: &[], default: "false" },

    // -- Gameplay --
    ConfigField { key: "difficulty", label: "Difficulty", help: "World difficulty", section: "Gameplay", kind: FieldKind::Choice, options: &["peaceful", "easy", "normal", "hard"], default: "normal" },
    ConfigField { key: "gamemode", label: "Gamemode", help: "Default game mode", section: "Gameplay", kind: FieldKind::Choice, options: &["survival", "creative", "adventure", "spectator"], default: "survival" },
    ConfigField { key: "hardcore", label: "Hardcore", help: "Players are banned on death", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "pvp", label: "PvP", help: "Allow player-versus-player combat", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "force-gamemode", label: "Force gamemode", help: "Apply the default gamemode on every join", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "allow-flight", label: "Allow flight", help: "Do not kick players who appear to fly", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "spawn-monsters", label: "Spawn monsters", help: "Allow hostile mobs to spawn", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "spawn-animals", label: "Spawn animals", help: "Allow passive animals to spawn", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "spawn-npcs", label: "Spawn villagers", help: "Allow villagers and NPCs to spawn", section: "Gameplay", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "spawn-protection", label: "Spawn protection", help: "Radius around spawn where only operators can build (0 disables)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "16" },
    ConfigField { key: "op-permission-level", label: "Op permission level", help: "Default permission level for operators (1–4)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "4" },
    ConfigField { key: "function-permission-level", label: "Function permission level", help: "Permission level needed for /function (1–4)", section: "Gameplay", kind: FieldKind::Text, options: &[], default: "2" },

    // -- World generation --
    ConfigField { key: "level-name", label: "Level name", help: "World folder name", section: "World generation", kind: FieldKind::Text, options: &[], default: "world" },
    ConfigField { key: "level-seed", label: "Level seed", help: "Leave empty for a random seed", section: "World generation", kind: FieldKind::Text, options: &[], default: "" },
    ConfigField { key: "level-type", label: "Level type", help: "World preset", section: "World generation", kind: FieldKind::Choice, options: &["minecraft\\:normal", "minecraft\\:flat", "minecraft\\:large_biomes", "minecraft\\:amplified"], default: "minecraft\\:normal" },
    ConfigField { key: "max-world-size", label: "Max world size", help: "World border radius in blocks", section: "World generation", kind: FieldKind::Text, options: &[], default: "29999984" },
    ConfigField { key: "generate-structures", label: "Generate structures", help: "Villages, temples, strongholds…", section: "World generation", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "allow-nether", label: "Allow nether", help: "Enable the Nether dimension", section: "World generation", kind: FieldKind::Bool, options: &[], default: "true" },

    // -- Performance (helps address "Can't keep up!" lag warnings) --
    ConfigField { key: "view-distance", label: "View distance", help: "Chunk radius sent to clients (8 recommended; lower reduces bandwidth & RAM)", section: "Performance", kind: FieldKind::Text, options: &[], default: "8" },
    ConfigField { key: "simulation-distance", label: "Simulation distance", help: "Active ticking chunk radius (6 recommended to cut tick lag spikes)", section: "Performance", kind: FieldKind::Text, options: &[], default: "6" },
    ConfigField { key: "calcite-chunk-workers", label: "Calcite chunk workers", help: "Background threads for chunk generation (empty = auto; cores - 1 recommended)", section: "Performance", kind: FieldKind::Text, options: &[], default: "" },
    ConfigField { key: "pause-when-empty-seconds", label: "Pause when empty", help: "Seconds with zero players before ticking pauses", section: "Performance", kind: FieldKind::Text, options: &[], default: "60" },
    ConfigField { key: "sync-chunk-writes", label: "Sync chunk writes", help: "Flush chunk saves synchronously (safer, can cause tick spikes)", section: "Performance", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "entity-broadcast-range-percentage", label: "Entity range %", help: "How far entities render to clients (80 recommended; range 10–1000)", section: "Performance", kind: FieldKind::Text, options: &[], default: "80" },
    ConfigField { key: "max-tick-time", label: "Max tick time", help: "Watchdog threshold in ms (-1 disables)", section: "Performance", kind: FieldKind::Text, options: &[], default: "60000" },
    ConfigField { key: "region-file-compression", label: "Region compression", help: "lz4 is much faster on CPU than deflate", section: "Performance", kind: FieldKind::Choice, options: &["deflate", "lz4", "none"], default: "lz4" },

    // -- Security & network --
    ConfigField { key: "online-mode", label: "Online mode", help: "Require Mojang accounts (must stay off behind Velocity)", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "white-list", label: "Whitelist", help: "Only allow listed players to join", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enforce-whitelist", label: "Enforce whitelist", help: "Kick players removed from the whitelist", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enforce-secure-profile", label: "Enforce secure profile", help: "Require Mojang-signed public key for chat", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "log-ips", label: "Log player IPs", help: "Include client IP addresses in server logs", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "prevent-proxy-connections", label: "Prevent proxy connections", help: "Reject players whose IP differs from their login IP", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enable-command-block", label: "Command blocks", help: "Enable command blocks", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "broadcast-console-to-ops", label: "Broadcast console to ops", help: "Show console commands to operators", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "accepts-transfers", label: "Accepts transfers", help: "Accept players transferred from another server", section: "Security & network", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "network-compression-threshold", label: "Compression threshold", help: "Packet size above which packets are compressed (-1 disables double compression behind a proxy)", section: "Security & network", kind: FieldKind::Text, options: &[], default: "256" },
    ConfigField { key: "rate-limit", label: "Rate limit", help: "Max packets per second per player (0 disables)", section: "Security & network", kind: FieldKind::Text, options: &[], default: "0" },

    // -- Velocity & forwarding --
    ConfigField { key: "velocity-bind", label: "Proxy bind address", help: "host:port Velocity listens on", section: "Velocity & forwarding", kind: FieldKind::Text, options: &[], default: "0.0.0.0:25565" },
    ConfigField { key: "velocity-online-mode", label: "Proxy online mode", help: "Require Mojang authentication at the proxy", section: "Velocity & forwarding", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "velocity-player-info-forwarding-mode", label: "Forwarding mode", help: "Player-info forwarding protocol to Calcite", section: "Velocity & forwarding", kind: FieldKind::Choice, options: &["modern", "legacy", "bungeeguard", "none"], default: "modern" },
    ConfigField { key: "velocity-forwarding-secret-file", label: "Secret file", help: "File holding the shared forwarding secret", section: "Velocity & forwarding", kind: FieldKind::Text, options: &[], default: "forwarding.secret" },
    ConfigField { key: "velocity-lobby", label: "Lobby server", help: "host:port Velocity forwards players to", section: "Velocity & forwarding", kind: FieldKind::Text, options: &[], default: "127.0.0.1:25566" },
    ConfigField { key: "velocity-try", label: "Try servers", help: "Comma-separated server names to try in order", section: "Velocity & forwarding", kind: FieldKind::Text, options: &[], default: "lobby" },
    ConfigField { key: "calcite-velocity-forwarding", label: "Velocity forwarding", help: "Verify forwarded player data from Velocity using the shared secret", section: "Velocity & forwarding", kind: FieldKind::Bool, options: &[], default: "true" },
    ConfigField { key: "calcite-velocity-secret", label: "Forwarding secret", help: "Must match Velocity's forwarding.secret", section: "Velocity & forwarding", kind: FieldKind::Text, options: &[], default: "" },

    // -- Advanced --
    ConfigField { key: "require-resource-pack", label: "Require resource pack", help: "Kick players who decline the resource pack", section: "Advanced (Packs, Query & RCON)", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "resource-pack", label: "Resource pack URL", help: "Direct URL to the resource pack zip", section: "Advanced (Packs, Query & RCON)", kind: FieldKind::Text, options: &[], default: "" },
    ConfigField { key: "resource-pack-sha1", label: "Resource pack SHA-1", help: "Hex SHA-1 of the pack file", section: "Advanced (Packs, Query & RCON)", kind: FieldKind::Text, options: &[], default: "" },
    ConfigField { key: "enable-query", label: "Enable query", help: "Answer the GameSpy query protocol", section: "Advanced (Packs, Query & RCON)", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "enable-rcon", label: "Enable RCON", help: "Expose RCON on the instance RCON port", section: "Advanced (Packs, Query & RCON)", kind: FieldKind::Bool, options: &[], default: "false" },
    ConfigField { key: "broadcast-rcon-to-ops", label: "Broadcast RCON to ops", help: "Show RCON commands to operators", section: "Advanced (Packs, Query & RCON)", kind: FieldKind::Bool, options: &[], default: "true" },
];

pub(super) const CONFIG_SECTIONS: &[&str] = &[
    "Server",
    "Gameplay",
    "World generation",
    "Performance",
    "Security & network",
    "Velocity & forwarding",
    "Advanced (Packs, Query & RCON)",
];

pub(super) enum ConfigControl {
    Text(Entity<InputState>),
    Bool(bool),
    Choice(usize),
}

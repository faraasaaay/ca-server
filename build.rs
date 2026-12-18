use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=assets/app.ico");
    println!("cargo::rerun-if-env-changed=APP_BUILD_VERSION");
    println!("cargo::rerun-if-env-changed=APP_BUILD_SHA");
    println!("cargo::rerun-if-env-changed=APP_BUILD_TIME");

    let version = env::var("APP_BUILD_VERSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| env::var("CARGO_PKG_VERSION").ok())
        .unwrap_or_else(|| "0.1.0".to_string());
    let commit = env::var("APP_BUILD_SHA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(git_short_sha)
        .unwrap_or_else(|| "dev".to_string());
    let build_time = env::var("APP_BUILD_TIME").unwrap_or_default();

    println!("cargo::rustc-env=CALCITE_APP_VERSION={}", version.trim());
    println!("cargo::rustc-env=CALCITE_APP_COMMIT={}", commit.trim());
    println!("cargo::rustc-env=CALCITE_APP_BUILD_TIME={}", build_time.trim());

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }

    let Ok(ico) = fs::read("assets/app.ico") else {
        return;
    };
    let Some(res) = build_win32_icon_res(&ico) else {
        return;
    };

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let res_path = out_dir.join("calcite-icon.res");
    fs::write(&res_path, res).expect("write calcite-icon.res");
    println!("cargo::rustc-link-arg-bins={}", res_path.display());
}

fn git_short_sha() -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Build a standard Win32 `.res` resource file containing `RT_ICON` (type 3)
/// entries and `RT_GROUP_ICON` (type 14, ID 1) from a `.ico` payload.
///
/// GPUI's Windows backend (`gpui_platform_windows`) loads resource ID `1` via
/// `LoadImageW(module, PCWSTR(1 as _), IMAGE_ICON, ...)` for both the window
/// and taskbar icons.
fn build_win32_icon_res(ico: &[u8]) -> Option<Vec<u8>> {
    if ico.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 || ico.len() < 6 + count * 16 {
        return None;
    }

    let mut res = Vec::with_capacity(ico.len() + 256);
    // Win32 .res 32-byte null header entry.
    write_res_entry(&mut res, 0, 0, &[]);

    // GRPICONDIR header (6 bytes) + N * 14-byte GRPICONDIRENTRY.
    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&ico[0..6]);

    for idx in 0..count {
        let entry_off = 6 + idx * 16;
        let bytes_in_res = u32::from_le_bytes([
            ico[entry_off + 8],
            ico[entry_off + 9],
            ico[entry_off + 10],
            ico[entry_off + 11],
        ]) as usize;
        let image_offset = u32::from_le_bytes([
            ico[entry_off + 12],
            ico[entry_off + 13],
            ico[entry_off + 14],
            ico[entry_off + 15],
        ]) as usize;
        let end = image_offset.checked_add(bytes_in_res)?;
        let icon_data = ico.get(image_offset..end)?;
        let icon_id = u16::try_from(idx + 1).ok()?;

        // RT_ICON = 3
        write_res_entry(&mut res, 3, icon_id, icon_data);

        // First 12 bytes of ICONDIRENTRY match GRPICONDIRENTRY, followed by u16 resource ID.
        group.extend_from_slice(&ico[entry_off..entry_off + 12]);
        group.extend_from_slice(&icon_id.to_le_bytes());
    }

    // RT_GROUP_ICON = 14, resource ID = 1
    write_res_entry(&mut res, 14, 1, &group);
    Some(res)
}

fn write_res_entry(out: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8]) {
    let data_size = data.len() as u32;
    let header_size: u32 = 32;
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    let flags: u16 = if data.is_empty() { 0 } else { 0x1030 };
    let lang: u16 = if data.is_empty() { 0 } else { 0x0409 };
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&lang.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

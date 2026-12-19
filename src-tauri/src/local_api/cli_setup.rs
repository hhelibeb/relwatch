use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::json;
use specta::Type;

use crate::error::{AppError, AppResult};

pub const SKILL_MD_CONTENT: &str = include_str!("../../crates/relwatch-cli/SKILL.md");

static COPY_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq, Eq)]
pub struct LocalApiCliInfo {
    pub platform: String,
    pub is_appimage: bool,
    pub bundled_cli_path: Option<String>,
    pub installed_cli_path: Option<String>,
    pub preferred_cli_path: String,
    pub preferred_cli_exists: bool,
    pub can_install_unix_cli: bool,
    pub installed_cli_outdated: bool,
    pub can_manage_windows_path: bool,
    pub windows_cli_in_user_path: bool,
    pub mcp_config_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq, Eq)]
pub struct InstallCliResult {
    pub installed_path: String,
    pub mode: String,
    pub in_path: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq, Eq)]
pub struct WindowsPathResult {
    pub cli_dir: String,
    pub in_user_path: bool,
    pub changed: bool,
}

pub fn build_mcp_config_json(cli_command: &str) -> String {
    serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "relwatch": {
                "command": cli_command,
                "args": ["mcp"]
            }
        }
    }))
    .unwrap_or_default()
}

pub fn cli_binary_name_for_platform(platform: &str) -> &'static str {
    if platform == "windows" {
        "relwatch-cli.exe"
    } else {
        "relwatch-cli"
    }
}

pub fn current_platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

pub fn is_appimage_env() -> bool {
    std::env::var_os("APPIMAGE")
        .map(|v| !v.is_empty())
        .unwrap_or(false)
}

fn is_transient_appimage_path(path: &Path, is_appimage: bool) -> bool {
    if is_appimage {
        return true;
    }
    path.to_string_lossy().starts_with("/tmp/.mount_")
}

pub fn unix_default_install_path(home_dir: Option<&Path>) -> Option<PathBuf> {
    home_dir.map(|h| h.join(".local").join("bin").join("relwatch-cli"))
}

pub fn detect_bundled_cli(exe_path: Option<&Path>, platform: &str) -> Option<PathBuf> {
    let dir = exe_path?.parent()?;
    let candidate = dir.join(cli_binary_name_for_platform(platform));
    // 使用 fs::metadata 而非 exists 以便对悬空符号链接返回 false
    fs::metadata(&candidate)
        .ok()
        .filter(|m| m.is_file())
        .map(|_| candidate)
}

fn read_chunk_full(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn readers_differ(a: &mut impl Read, b: &mut impl Read) -> io::Result<bool> {
    let mut buf_a = [0u8; 64 * 1024];
    let mut buf_b = [0u8; 64 * 1024];
    loop {
        let na = read_chunk_full(a, &mut buf_a)?;
        let nb = read_chunk_full(b, &mut buf_b)?;
        if na != nb || buf_a[..na] != buf_b[..nb] {
            return Ok(true);
        }
        if na == 0 {
            return Ok(false);
        }
    }
}

fn files_differ(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        if ca == cb {
            return false;
        }
    }
    let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    if ma.len() != mb.len() {
        return true;
    }
    let (Ok(mut fa), Ok(mut fb)) = (fs::File::open(a), fs::File::open(b)) else {
        return false;
    };
    readers_differ(&mut fa, &mut fb).unwrap_or(false)
}

pub fn resolve_cli_info_from(
    platform: &str,
    is_appimage: bool,
    exe_path: Option<&Path>,
    home_dir: Option<&Path>,
    path_env: Option<&std::ffi::OsStr>,
) -> LocalApiCliInfo {
    let windows_in_user_path = if platform == "windows" {
        detect_bundled_cli(exe_path, platform)
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .map(|dir| dir_in_path(&dir, path_env))
            .unwrap_or(false)
    } else {
        false
    };
    resolve_cli_info_with_win_path(
        platform,
        is_appimage,
        exe_path,
        home_dir,
        path_env,
        windows_in_user_path,
    )
}

pub fn resolve_cli_info_with_win_path(
    platform: &str,
    is_appimage: bool,
    exe_path: Option<&Path>,
    home_dir: Option<&Path>,
    path_env: Option<&std::ffi::OsStr>,
    windows_in_user_path: bool,
) -> LocalApiCliInfo {
    let bundled = detect_bundled_cli(exe_path, platform);
    let unix_target = if platform == "windows" {
        None
    } else {
        unix_default_install_path(home_dir)
    };
    let installed = unix_target.as_ref().and_then(|target| {
        fs::metadata(target)
            .ok()
            .filter(|m| m.is_file())
            .map(|_| target.clone())
    });

    let bundled_is_transient = bundled
        .as_deref()
        .map(|p| is_transient_appimage_path(p, is_appimage))
        .unwrap_or(false);
    let bundled_in_path = bundled
        .as_deref()
        .and_then(Path::parent)
        .map(|dir| dir_in_path(dir, path_env))
        .unwrap_or(false);

    let (preferred_cli_path, preferred_cli_exists) = if platform == "windows" {
        match &bundled {
            Some(p) => (p.to_string_lossy().to_string(), true),
            None => ("relwatch-cli".to_string(), false),
        }
    } else if let Some(ref p) = installed {
        (p.to_string_lossy().to_string(), true)
    } else if let Some(ref p) = bundled {
        if bundled_is_transient {
            // AppImage 挂载点 /tmp/.mount_* 随进程退出即失效，绝不将其写入用户 MCP 配置
            match &unix_target {
                Some(target) => (target.to_string_lossy().to_string(), false),
                None => ("relwatch-cli".to_string(), false),
            }
        } else {
            (p.to_string_lossy().to_string(), true)
        }
    } else {
        ("relwatch-cli".to_string(), false)
    };

    let installed_cli_outdated = match (&bundled, &installed) {
        (Some(b), Some(inst)) if platform != "windows" => files_differ(b, inst),
        _ => false,
    };

    // deb/rpm 已将 relwatch-cli 装在 PATH 内（如 /usr/bin）时，不再诱导创建多余的 ~/.local/bin 副本/软链；
    // 若用户已有旧副本且已过期，则继续允许点击更新。
    let can_install_unix_cli = platform != "windows"
        && bundled.is_some()
        && (bundled_is_transient || !bundled_in_path || installed_cli_outdated);
    let can_manage_windows_path = platform == "windows" && bundled.is_some();
    let windows_cli_in_user_path = can_manage_windows_path && windows_in_user_path;
    let mcp_config_json = build_mcp_config_json(&preferred_cli_path);

    LocalApiCliInfo {
        platform: platform.to_string(),
        is_appimage,
        bundled_cli_path: bundled.map(|p| p.to_string_lossy().to_string()),
        installed_cli_path: installed.map(|p| p.to_string_lossy().to_string()),
        preferred_cli_path,
        preferred_cli_exists,
        can_install_unix_cli,
        installed_cli_outdated,
        can_manage_windows_path,
        windows_cli_in_user_path,
        mcp_config_json,
    }
}

/// 轻量级解析当前应使用的伴生 `relwatch-cli` 路径（仅做 `fs::metadata` 存在性检查，
/// 不执行 `files_differ` 整文件字节比对），适合持久化外部配置场景（会过滤 AppImage 临时挂载路径）。
pub fn resolve_preferred_cli_path() -> Option<PathBuf> {
    let platform = current_platform();
    let is_appimage = is_appimage_env();
    let exe_path = std::env::current_exe().ok();
    let home_dir = dirs::home_dir();
    resolve_preferred_cli_path_from(platform, is_appimage, exe_path.as_deref(), home_dir.as_deref())
}

pub(crate) fn resolve_preferred_cli_path_from(
    platform: &str,
    is_appimage: bool,
    exe_path: Option<&Path>,
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
    let bundled = detect_bundled_cli(exe_path, platform);
    if platform == "windows" {
        return bundled;
    }
    let installed = unix_default_install_path(home_dir).and_then(|target| {
        fs::metadata(&target)
            .ok()
            .filter(|m| m.is_file())
            .map(|_| target)
    });
    if installed.is_some() {
        return installed;
    }
    bundled.filter(|p| !is_transient_appimage_path(p, is_appimage))
}

/// 为当前进程拉起的子进程（如内置 `pi`）解析 `relwatch-cli` 路径。
/// 子进程生命周期不超过当前主进程，因此在 Linux AppImage 未安装到 `~/.local/bin` 时允许使用
/// 临时挂载目录中的同版本打包二进制；同目录存在打包二进制时亦优先于已安装副本，避免版本漂移。
pub fn resolve_runtime_cli_path() -> Option<PathBuf> {
    let platform = current_platform();
    let exe_path = std::env::current_exe().ok();
    let home_dir = dirs::home_dir();
    resolve_runtime_cli_path_from(platform, exe_path.as_deref(), home_dir.as_deref())
}

pub(crate) fn resolve_runtime_cli_path_from(
    platform: &str,
    exe_path: Option<&Path>,
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(bundled) = detect_bundled_cli(exe_path, platform) {
        return Some(bundled);
    }
    if platform == "windows" {
        return None;
    }
    unix_default_install_path(home_dir).and_then(|target| {
        fs::metadata(&target)
            .ok()
            .filter(|m| m.is_file())
            .map(|_| target)
    })
}

pub fn get_cli_info() -> LocalApiCliInfo {
    let platform = current_platform();
    let is_appimage = is_appimage_env();
    let exe = std::env::current_exe().ok();
    let home = dirs::home_dir();
    let path_env = std::env::var_os("PATH");
    // Windows 下直接查 HKCU\Environment\Path，避免受当前进程启动时的 PATH 快照误导
    let windows_in_user_path = if platform == "windows" {
        detect_bundled_cli(exe.as_deref(), platform)
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .and_then(|dir| relwatch_ipc::user_path_contains_dir(&dir.to_string_lossy()).ok())
            .unwrap_or(false)
    } else {
        false
    };
    resolve_cli_info_with_win_path(
        platform,
        is_appimage,
        exe.as_deref(),
        home.as_deref(),
        path_env.as_deref(),
        windows_in_user_path,
    )
}

pub fn dir_in_path(dir: &Path, path_env: Option<&std::ffi::OsStr>) -> bool {
    let Some(raw) = path_env else {
        return false;
    };
    let target_canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    std::env::split_paths(raw).any(|entry| {
        if entry == dir {
            return true;
        }
        fs::canonicalize(&entry)
            .map(|c| c == target_canon)
            .unwrap_or(false)
    })
}

fn validate_install_target(target: &Path) -> std::io::Result<()> {
    let Ok(meta) = target.symlink_metadata() else {
        return Ok(());
    };
    if meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Refusing to overwrite directory at {}", target.display()),
        ));
    }
    if meta.file_type().is_symlink() {
        if let Ok(link_dest) = fs::read_link(target) {
            let file_name = link_dest.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !file_name.starts_with("relwatch-cli") {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "Refusing to overwrite unrelated symlink '{}' -> '{}'",
                        target.display(),
                        link_dest.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn atomic_copy_executable(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = COPY_SEQ.fetch_add(1, Ordering::Relaxed);
    let base_name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("relwatch-cli");
    let tmp_name = format!(".{base_name}.tmp.{}.{seq}", std::process::id());
    let tmp_path = dst.with_file_name(tmp_name);

    let copy_result = (|| -> io::Result<()> {
        let mut reader = fs::File::open(src)?;
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        io::copy(&mut reader, &mut writer)?;
        writer.sync_all()?;
        drop(writer);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    })();

    if let Err(err) = copy_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, dst) {
        if dst.exists() || dst.symlink_metadata().is_ok() {
            let bak_path =
                dst.with_file_name(format!(".{base_name}.bak.{}.{seq}", std::process::id()));
            if let Err(bak_err) = fs::rename(dst, &bak_path) {
                let _ = fs::remove_file(&tmp_path);
                return Err(bak_err);
            }
            if let Err(retry_err) = fs::rename(&tmp_path, dst) {
                let _ = fs::rename(&bak_path, dst);
                let _ = fs::remove_file(&tmp_path);
                return Err(retry_err);
            }
            let _ = fs::remove_file(&bak_path);
        } else {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    }
    Ok(())
}

#[cfg(unix)]
fn atomic_symlink_executable(src: &Path, dst: &Path) -> io::Result<()> {
    let seq = COPY_SEQ.fetch_add(1, Ordering::Relaxed);
    let base_name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("relwatch-cli");
    let tmp_link = dst.with_file_name(format!(".{base_name}.link.{}.{seq}", std::process::id()));
    let _ = fs::remove_file(&tmp_link);
    std::os::unix::fs::symlink(src, &tmp_link)?;
    if let Err(e) = fs::rename(&tmp_link, dst) {
        let _ = fs::remove_file(&tmp_link);
        return Err(e);
    }
    Ok(())
}

/// 将内置 `relwatch-cli` 安装（AppImage 走原子复制）或链接到目标路径（如 `~/.local/bin/relwatch-cli`）。
pub fn install_cli_to(
    bundled: &Path,
    target: &Path,
    force_copy: bool,
    path_env: Option<&std::ffi::OsStr>,
) -> AppResult<InstallCliResult> {
    if !fs::metadata(bundled).map(|m| m.is_file()).unwrap_or(false) {
        return Err(AppError::validation("err.local_api_cli_not_found"));
    }
    validate_install_target(target).map_err(|e| {
        AppError::validation_args("err.local_api_cli_install_failed", [e.to_string()])
    })?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            AppError::validation_args("err.local_api_cli_install_failed", [e.to_string()])
        })?;
    }

    let mode = if force_copy {
        atomic_copy_executable(bundled, target).map_err(|e| {
            AppError::validation_args("err.local_api_cli_install_failed", [e.to_string()])
        })?;
        "copied"
    } else {
        #[cfg(unix)]
        {
            match atomic_symlink_executable(bundled, target) {
                Ok(()) => "symlinked",
                Err(_) => {
                    atomic_copy_executable(bundled, target).map_err(|e| {
                        AppError::validation_args(
                            "err.local_api_cli_install_failed",
                            [e.to_string()],
                        )
                    })?;
                    "copied"
                }
            }
        }
        #[cfg(not(unix))]
        {
            atomic_copy_executable(bundled, target).map_err(|e| {
                AppError::validation_args("err.local_api_cli_install_failed", [e.to_string()])
            })?;
            "copied"
        }
    };

    let in_path = target
        .parent()
        .map(|dir| dir_in_path(dir, path_env))
        .unwrap_or(false);

    Ok(InstallCliResult {
        installed_path: target.to_string_lossy().to_string(),
        mode: mode.to_string(),
        in_path,
    })
}

pub fn install_unix_cli() -> AppResult<InstallCliResult> {
    if cfg!(windows) {
        return Err(AppError::validation("err.local_api_cli_unix_only"));
    }
    let platform = current_platform();
    let is_appimage = is_appimage_env();
    let exe = std::env::current_exe().ok();
    let bundled = detect_bundled_cli(exe.as_deref(), platform)
        .ok_or_else(|| AppError::validation("err.local_api_cli_not_found"))?;
    let target = unix_default_install_path(dirs::home_dir().as_deref())
        .ok_or_else(|| AppError::validation("err.local_api_cli_install_failed"))?;
    let force_copy = is_transient_appimage_path(&bundled, is_appimage);
    let path_env = std::env::var_os("PATH");
    install_cli_to(&bundled, &target, force_copy, path_env.as_deref())
}

pub fn set_windows_cli_in_user_path(enabled: bool) -> AppResult<WindowsPathResult> {
    if !cfg!(windows) {
        return Err(AppError::validation("err.local_api_cli_windows_only"));
    }
    let exe = std::env::current_exe().ok();
    let bundled = detect_bundled_cli(exe.as_deref(), "windows")
        .ok_or_else(|| AppError::validation("err.local_api_cli_not_found"))?;
    let dir = bundled
        .parent()
        .ok_or_else(|| AppError::validation("err.local_api_cli_not_found"))?;
    let dir_str = dir.to_string_lossy().to_string();
    apply_windows_cli_user_path(&dir_str, enabled)
}

fn dirs_differ_ci(prev: &str, current: &str) -> bool {
    match (
        relwatch_ipc::normalize_windows_dir(prev),
        relwatch_ipc::normalize_windows_dir(current),
    ) {
        (Ok(a), Ok(b)) => !a.eq_ignore_ascii_case(&b),
        _ => false,
    }
}

fn apply_windows_cli_user_path(dir: &str, enabled: bool) -> AppResult<WindowsPathResult> {
    let prev_dir = relwatch_ipc::read_installer_cli_path_dir();
    let prev_differs = prev_dir
        .as_deref()
        .map(|prev| dirs_differ_ci(prev, dir))
        .unwrap_or(false);

    if enabled {
        if prev_differs {
            if let Some(prev) = prev_dir.as_deref() {
                let _ = relwatch_ipc::remove_dir_from_user_path(prev);
            }
        }
        let res = relwatch_ipc::add_dir_to_user_path(dir).map_err(|e| {
            AppError::validation_args("err.local_api_cli_path_update_failed", [e.to_string()])
        })?;
        relwatch_ipc::sync_installer_cli_path_state(true, Some(&res.dir));
        Ok(WindowsPathResult {
            cli_dir: res.dir,
            in_user_path: true,
            changed: res.changed,
        })
    } else {
        let mut changed = false;
        if prev_differs {
            if let Some(prev) = prev_dir.as_deref() {
                if let Ok(r) = relwatch_ipc::remove_dir_from_user_path(prev) {
                    changed |= r.changed;
                }
            }
        }
        let res = relwatch_ipc::remove_dir_from_user_path(dir).map_err(|e| {
            AppError::validation_args("err.local_api_cli_path_update_failed", [e.to_string()])
        })?;
        changed |= res.changed;
        relwatch_ipc::sync_installer_cli_path_state(false, None);
        Ok(WindowsPathResult {
            cli_dir: res.dir,
            in_user_path: false,
            changed,
        })
    }
}

pub fn write_skill_markdown(dest: &Path) -> AppResult<String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            AppError::validation_args("err.local_api_skill_export_failed", [e.to_string()])
        })?;
    }
    fs::write(dest, SKILL_MD_CONTENT).map_err(|e| {
        AppError::validation_args("err.local_api_skill_export_failed", [e.to_string()])
    })?;
    Ok(dest.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn make_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "relwatch-cli-setup-{}-{}-{}",
            tag,
            std::process::id(),
            COPY_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn mcp_config_json_escapes_paths_and_sets_mcp_arg() {
        let json_str = build_mcp_config_json(r"C:\Users\Alice\RelWatch\relwatch-cli.exe");
        let parsed: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(
            parsed["mcpServers"]["relwatch"]["command"],
            r"C:\Users\Alice\RelWatch\relwatch-cli.exe"
        );
        assert_eq!(parsed["mcpServers"]["relwatch"]["args"], json!(["mcp"]));
    }

    #[test]
    fn resolve_cli_info_handles_windows_and_linux_appimage_safely() {
        let tmp = make_temp_dir("resolve");
        let win_dir = tmp.join("win");
        fs::create_dir_all(&win_dir).unwrap();
        let win_exe = win_dir.join("relwatch.exe");
        let win_cli = win_dir.join("relwatch-cli.exe");
        fs::write(&win_exe, b"exe").unwrap();
        fs::write(&win_cli, b"cli").unwrap();

        let win_info = resolve_cli_info_from("windows", false, Some(&win_exe), Some(&tmp), None);
        assert_eq!(win_info.platform, "windows");
        assert!(win_info.preferred_cli_exists);
        assert!(!win_info.can_install_unix_cli);
        assert!(!win_info.installed_cli_outdated);
        assert!(win_info.can_manage_windows_path);
        assert!(!win_info.windows_cli_in_user_path);
        assert_eq!(
            win_info.preferred_cli_path,
            win_cli.to_string_lossy().to_string()
        );

        let win_in_path_info = resolve_cli_info_with_win_path(
            "windows",
            false,
            Some(&win_exe),
            Some(&tmp),
            None,
            true,
        );
        assert!(win_in_path_info.can_manage_windows_path);
        assert!(win_in_path_info.windows_cli_in_user_path);

        // Windows 无同目录 relwatch-cli.exe 时不可管理用户 PATH
        let win_no_cli_dir = tmp.join("win-no-cli");
        fs::create_dir_all(&win_no_cli_dir).unwrap();
        let win_only_exe = win_no_cli_dir.join("relwatch.exe");
        fs::write(&win_only_exe, b"exe").unwrap();
        let win_no_cli_info = resolve_cli_info_with_win_path(
            "windows",
            false,
            Some(&win_only_exe),
            Some(&tmp),
            None,
            true,
        );
        assert!(!win_no_cli_info.can_manage_windows_path);
        assert!(!win_no_cli_info.windows_cli_in_user_path);
        assert!(dirs_differ_ci(r"C:\Old\RelWatch\", r"C:\New\RelWatch"));
        assert!(!dirs_differ_ci(r"C:\RelWatch\", r"c:\relwatch"));

        // Linux AppImage：未安装到 ~/.local/bin 前不应暴露临时挂载路径
        let appdir = tmp.join("appdir");
        let home = tmp.join("home");
        fs::create_dir_all(&appdir).unwrap();
        fs::create_dir_all(&home).unwrap();
        let linux_exe = appdir.join("relwatch");
        let linux_cli = appdir.join("relwatch-cli");
        fs::write(&linux_exe, b"exe").unwrap();
        fs::write(&linux_cli, b"cli-v1").unwrap();

        let before = resolve_cli_info_from("linux", true, Some(&linux_exe), Some(&home), None);
        assert!(before.is_appimage);
        assert!(before.can_install_unix_cli);
        assert!(!before.preferred_cli_exists);
        assert!(!before.installed_cli_outdated);
        assert!(before.preferred_cli_path.ends_with("relwatch-cli"));
        assert!(!before.preferred_cli_path.contains("appdir"));

        // 安装后，preferred_cli_path 指向持久化路径且 preferred_cli_exists = true
        let target = unix_default_install_path(Some(&home)).unwrap();
        let path_env = OsString::from(target.parent().unwrap().as_os_str());
        let res = install_cli_to(&linux_cli, &target, true, Some(&path_env)).unwrap();
        assert_eq!(res.mode, "copied");
        assert!(res.in_path);
        assert!(target.exists());

        let after = resolve_cli_info_from("linux", true, Some(&linux_exe), Some(&home), None);
        assert!(after.preferred_cli_exists);
        assert!(!after.installed_cli_outdated);
        assert_eq!(
            after.installed_cli_path.as_deref(),
            Some(target.to_string_lossy().as_ref())
        );

        // AppImage 升级导致内置二进制变化时，installed_cli_outdated 应为 true
        fs::write(&linux_cli, b"cli-v2-upgraded").unwrap();
        let upgraded = resolve_cli_info_from("linux", true, Some(&linux_exe), Some(&home), None);
        assert!(upgraded.installed_cli_outdated);

        // 非 AppImage（如 deb 安装到已在 PATH 中的目录）不显示多余的安装按钮
        let deb_home = tmp.join("deb-home");
        fs::create_dir_all(&deb_home).unwrap();
        let deb_path_env = OsString::from(appdir.as_os_str());
        let deb_info = resolve_cli_info_from(
            "linux",
            false,
            Some(&linux_exe),
            Some(&deb_home),
            Some(&deb_path_env),
        );
        assert!(deb_info.preferred_cli_exists);
        assert!(!deb_info.can_install_unix_cli);

        // 拒绝覆盖目录
        let dir_target = tmp.join("existing-dir");
        fs::create_dir_all(&dir_target).unwrap();
        assert!(install_cli_to(&linux_cli, &dir_target, true, None).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn readers_differ_handles_mismatched_short_reads() {
        struct ShortReader<'a> {
            data: &'a [u8],
            pos: usize,
            max_chunk: usize,
        }
        impl Read for ShortReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let rem = self.data.len().saturating_sub(self.pos);
                let n = rem.min(buf.len()).min(self.max_chunk);
                buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
                self.pos += n;
                Ok(n)
            }
        }

        let payload: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let mut r_a = ShortReader {
            data: &payload,
            pos: 0,
            max_chunk: 4096,
        };
        let mut r_b = ShortReader {
            data: &payload,
            pos: 0,
            max_chunk: 13_337,
        };
        assert!(!readers_differ(&mut r_a, &mut r_b).unwrap());

        let mut modified = payload.clone();
        modified[80_000] ^= 0xFF;
        let mut r_a2 = ShortReader {
            data: &payload,
            pos: 0,
            max_chunk: 4096,
        };
        let mut r_b2 = ShortReader {
            data: &modified,
            pos: 0,
            max_chunk: 13_337,
        };
        assert!(readers_differ(&mut r_a2, &mut r_b2).unwrap());
    }

    #[test]
    fn write_skill_markdown_persists_embedded_skill_document() {
        let tmp = make_temp_dir("skill");
        let dest = tmp.join("nested").join("SKILL.md");
        let saved = write_skill_markdown(&dest).unwrap();
        assert_eq!(saved, dest.to_string_lossy().to_string());
        let content = fs::read_to_string(&dest).unwrap();
        assert!(content.contains("name: relwatch"));
        assert!(content.contains("relwatch-cli"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_runtime_and_preferred_cli_path_handle_appimage_appropriately() {
        let tmp = make_temp_dir("runtime-cli");
        let appdir = tmp.join("appdir");
        let dev_dir = tmp.join("dev-target");
        let home = tmp.join("home");
        fs::create_dir_all(&appdir).unwrap();
        fs::create_dir_all(&dev_dir).unwrap();
        fs::create_dir_all(&home).unwrap();

        let app_exe = appdir.join("relwatch");
        let app_cli = appdir.join("relwatch-cli");
        fs::write(&app_exe, b"exe").unwrap();
        fs::write(&app_cli, b"cli-bundled").unwrap();

        // Linux AppImage 未安装到 ~/.local/bin：
        // 持久化首选路径必须过滤临时挂载点返回 None；运行期子进程路径应直接回退到同目录打包 CLI
        assert_eq!(
            resolve_preferred_cli_path_from("linux", true, Some(&app_exe), Some(&home)),
            None
        );
        assert_eq!(
            resolve_runtime_cli_path_from("linux", Some(&app_exe), Some(&home)),
            Some(app_cli.clone())
        );

        // 安装到 ~/.local/bin 后：持久化首选路径指向已安装路径；运行期仍优先同目录打包 CLI 以保证同版本
        let installed = unix_default_install_path(Some(&home)).unwrap();
        fs::create_dir_all(installed.parent().unwrap()).unwrap();
        fs::write(&installed, b"cli-installed").unwrap();
        assert_eq!(
            resolve_preferred_cli_path_from("linux", true, Some(&app_exe), Some(&home)),
            Some(installed.clone())
        );
        assert_eq!(
            resolve_runtime_cli_path_from("linux", Some(&app_exe), Some(&home)),
            Some(app_cli)
        );

        // 开发环境（exe 同目录无打包 CLI）：运行期回退到 ~/.local/bin/relwatch-cli
        let dev_exe = dev_dir.join("relwatch");
        fs::write(&dev_exe, b"exe").unwrap();
        assert_eq!(
            resolve_runtime_cli_path_from("linux", Some(&dev_exe), Some(&home)),
            Some(installed)
        );

        // Windows 无同目录 CLI 时不回退 Unix 路径
        assert_eq!(
            resolve_runtime_cli_path_from("windows", Some(&dev_exe), Some(&home)),
            None
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}

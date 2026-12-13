use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

pub const DEFAULT_DISCOVERY_FILENAME: &str = "ipc.json";
pub const DEFAULT_INTERNAL_DISCOVERY_FILENAME: &str = "ipc-internal.json";
pub const ENV_IPC_DISCOVERY: &str = "RELWATCH_IPC_DISCOVERY";
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    NamedPipe,
    UnixSocket,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveryInfo {
    pub protocol_version: u32,
    pub app_version: String,
    pub pid: u32,
    pub started_at: String,
    pub transport: TransportKind,
    pub endpoint: String,
    pub token: String,
}

pub fn default_discovery_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| dir.join("RelWatch").join(DEFAULT_DISCOVERY_FILENAME))
}

pub fn default_internal_discovery_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| dir.join("RelWatch").join(DEFAULT_INTERNAL_DISCOVERY_FILENAME))
}

/// 原子写入发现文件：同目录写临时文件（Unix 下设 0600 权限）后 rename 覆盖目标路径，
/// 避免 CLI 读到半截 JSON。
pub fn write_discovery_atomic(path: &Path, info: &DiscoveryInfo) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        ".{}.tmp.{}.{seq}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(DEFAULT_DISCOVERY_FILENAME),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    let bytes = serde_json::to_vec_pretty(info)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    write_private_file(&tmp_path, &bytes)?;

    // Windows 上 fs::rename 在目标文件已存在时可能返回 AlreadyExists，
    // 先尝试直接 rename，若失败则移除旧文件后再 rename。
    if let Err(err) = fs::rename(&tmp_path, path) {
        if path.exists() {
            let _ = fs::remove_file(path);
            if let Err(retry_err) = fs::rename(&tmp_path, path) {
                let _ = fs::remove_file(&tmp_path);
                return Err(retry_err);
            }
        } else {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    }

    Ok(())
}

#[cfg(unix)]
fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(not(unix))]
fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

pub fn read_discovery(path: &Path) -> io::Result<DiscoveryInfo> {
    let raw = fs::read_to_string(path)?;
    serde_json::from_str(&raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// 仅当发现文件归属当前 `pid`（且可选校验 `endpoint` 一致）时删除，
/// 避免旧进程或旧监听实例退出时误删新实例刚写入的 `ipc.json`。
pub fn remove_discovery_if_matches(
    path: &Path,
    expected_pid: u32,
    expected_endpoint: Option<&str>,
) -> io::Result<bool> {
    let Ok(info) = read_discovery(path) else {
        return Ok(false);
    };
    if info.pid != expected_pid {
        return Ok(false);
    }
    if let Some(ep) = expected_endpoint {
        if info.endpoint != ep {
            return Ok(false);
        }
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// 按 `pid` 校验并清理发现文件的便捷封装。
pub fn remove_discovery_if_pid(path: &Path, expected_pid: u32) -> io::Result<bool> {
    remove_discovery_if_matches(path, expected_pid, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_info(pid: u32) -> DiscoveryInfo {
        DiscoveryInfo {
            protocol_version: 1,
            app_version: "1.24.0".to_string(),
            pid,
            started_at: "2026-12-12T00:00:00Z".to_string(),
            transport: TransportKind::NamedPipe,
            endpoint: r"\\.\pipe\relwatch-test".to_string(),
            token: "deadbeef".to_string(),
        }
    }

    #[test]
    fn atomic_write_read_and_pid_guarded_remove() {
        let dir = std::env::temp_dir().join(format!("relwatch-ipc-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("ipc.json");

        let info = sample_info(42);
        write_discovery_atomic(&path, &info).unwrap();
        let loaded = read_discovery(&path).unwrap();
        assert_eq!(loaded, info);

        // PID 不匹配时不删除
        assert!(!remove_discovery_if_pid(&path, 99).unwrap());
        assert!(path.exists());

        // 覆盖写入新内容
        let info2 = sample_info(100);
        write_discovery_atomic(&path, &info2).unwrap();
        assert_eq!(read_discovery(&path).unwrap(), info2);

        // PID 匹配时删除
        assert!(remove_discovery_if_pid(&path, 100).unwrap());
        assert!(!path.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}

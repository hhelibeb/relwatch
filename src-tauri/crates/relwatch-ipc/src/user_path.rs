use std::fmt;

/// Windows 用户 `PATH` 管理错误（桌面端与 `relwatch-cli` 共用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserPathError {
    UnsupportedPlatform,
    InvalidDirectory(String),
    UnsupportedRegistryValueType(u32),
    InvalidUtf16,
    Registry {
        op: &'static str,
        code: u32,
    },
}

impl fmt::Display for UserPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedPlatform => {
                write!(f, "Windows user PATH management is only supported on Windows")
            }
            Self::InvalidDirectory(msg) => write!(f, "Invalid directory for user PATH: {msg}"),
            Self::UnsupportedRegistryValueType(ty) => {
                write!(f, "Unsupported HKCU\\Environment\\Path registry value type ({ty})")
            }
            Self::InvalidUtf16 => {
                write!(f, "Existing HKCU\\Environment\\Path contains invalid UTF-16 data")
            }
            Self::Registry { op, code } => {
                write!(f, "Windows registry operation {op} failed with Win32 error {code}")
            }
        }
    }
}

impl std::error::Error for UserPathError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPathOpResult {
    pub dir: String,
    pub changed: bool,
}

fn strip_outer_quotes(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn is_drive_root(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

/// 归一化目录路径：去除首尾空白、外层引号及非盘符根的尾部反斜杠。
pub fn normalize_windows_dir(raw: &str) -> Result<String, UserPathError> {
    let trimmed = strip_outer_quotes(raw.trim()).trim();
    if trimmed.is_empty() {
        return Err(UserPathError::InvalidDirectory("directory is empty".to_string()));
    }
    if trimmed.contains([';', '\0', '\r', '\n']) {
        return Err(UserPathError::InvalidDirectory(
            "directory contains forbidden separator or control characters".to_string(),
        ));
    }

    let mut normalized = trimmed.to_string();
    while normalized.ends_with('\\') && !is_drive_root(&normalized) && normalized.len() > 1 {
        normalized.pop();
    }
    if normalized.is_empty() {
        return Err(UserPathError::InvalidDirectory("directory is empty".to_string()));
    }
    Ok(normalized)
}

fn segment_match_key(segment: &str) -> Option<String> {
    let trimmed = strip_outer_quotes(segment.trim()).trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut normalized = trimmed.to_string();
    while normalized.ends_with('\\') && !is_drive_root(&normalized) && normalized.len() > 1 {
        normalized.pop();
    }
    Some(normalized.to_lowercase())
}

/// 判断给定原始 `PATH` 字符串（未展开 `%VAR%`）中是否包含目标目录（大小写不敏感、忽略尾反斜杠）。
pub fn contains_dir(raw_path: &str, dir: &str) -> bool {
    let Ok(target) = normalize_windows_dir(dir) else {
        return false;
    };
    let target_key = target.to_lowercase();
    raw_path
        .split(';')
        .filter_map(segment_match_key)
        .any(|k| k == target_key)
}

/// 向 `PATH` 字符串末尾安全追加目录（保留原有条目与 `%VAR%` 不展开；已存在则保持原值不动）。
pub fn add_dir_to_path_value(raw_path: &str, dir: &str) -> Result<(String, bool), UserPathError> {
    let target = normalize_windows_dir(dir)?;
    let target_key = target.to_lowercase();

    let mut kept: Vec<&str> = Vec::new();
    for seg in raw_path.split(';') {
        if let Some(key) = segment_match_key(seg) {
            if key == target_key {
                return Ok((raw_path.to_string(), false));
            }
            kept.push(seg);
        }
    }

    kept.push(&target);
    Ok((kept.join(";"), true))
}

/// 从 `PATH` 字符串中移除所有与目标目录等价的条目（保留其余条目原样与顺序）。
pub fn remove_dir_from_path_value(
    raw_path: &str,
    dir: &str,
) -> Result<(String, bool), UserPathError> {
    let target = normalize_windows_dir(dir)?;
    let target_key = target.to_lowercase();

    let mut kept: Vec<&str> = Vec::new();
    let mut removed = false;
    for seg in raw_path.split(';') {
        match segment_match_key(seg) {
            Some(key) if key == target_key => {
                removed = true;
            }
            Some(_) => kept.push(seg),
            None => {}
        }
    }

    if !removed {
        return Ok((raw_path.to_string(), false));
    }
    Ok((kept.join(";"), true))
}

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, LPARAM, WPARAM,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE,
        REG_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_ANY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };

    use super::{
        add_dir_to_path_value, contains_dir, normalize_windows_dir, remove_dir_from_path_value,
        UserPathError, UserPathOpResult,
    };

    const ENV_SUBKEY: &str = "Environment";
    const PATH_VALUE: &str = "Path";
    /// 与 `src-tauri/nsis/installer.nsi` 中 `${MANUPRODUCTKEY}` 保持一致，使设置页与安装器/卸载器状态同步。
    const INSTALLER_REG_SUBKEY: &str = "Software\\hhelibeb\\RelWatch";
    const CLI_IN_PATH_VALUE: &str = "CliInPath";
    const CLI_PATH_DIR_VALUE: &str = "CliPathDir";

    struct RegKeyGuard(HKEY);

    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    RegCloseKey(self.0);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn read_reg_string_no_expand(
        subkey: &str,
        value_name: &str,
    ) -> Result<Option<String>, UserPathError> {
        let subkey_w = to_wide_null(subkey);
        let value_w = to_wide_null(value_name);

        let mut val_type: REG_VALUE_TYPE = 0;
        let mut byte_len: u32 = 0;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                value_w.as_ptr(),
                RRF_RT_ANY | RRF_NOEXPAND,
                &mut val_type,
                ptr::null_mut(),
                &mut byte_len,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status != ERROR_SUCCESS {
            return Err(UserPathError::Registry {
                op: "RegGetValueW(size)",
                code: status,
            });
        }
        if val_type != REG_SZ && val_type != REG_EXPAND_SZ {
            return Err(UserPathError::UnsupportedRegistryValueType(val_type));
        }
        if byte_len == 0 {
            return Ok(Some(String::new()));
        }

        // 并发写入导致读取瞬间变长时重试一次，按实际字节数动态分配缓冲区，彻底消除 NSIS 1024 上限。
        for _ in 0..3 {
            let word_len = (byte_len as usize).div_ceil(2) + 1;
            let mut buf: Vec<u16> = vec![0; word_len];
            let mut read_bytes = (buf.len() * 2) as u32;
            let mut read_type: REG_VALUE_TYPE = 0;
            let read_status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    subkey_w.as_ptr(),
                    value_w.as_ptr(),
                    RRF_RT_ANY | RRF_NOEXPAND,
                    &mut read_type,
                    buf.as_mut_ptr().cast(),
                    &mut read_bytes,
                )
            };
            if read_status == ERROR_MORE_DATA {
                byte_len = read_bytes;
                continue;
            }
            if read_status == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if read_status != ERROR_SUCCESS {
                return Err(UserPathError::Registry {
                    op: "RegGetValueW(data)",
                    code: read_status,
                });
            }
            if read_type != REG_SZ && read_type != REG_EXPAND_SZ {
                return Err(UserPathError::UnsupportedRegistryValueType(read_type));
            }
            let actual_words = (read_bytes as usize) / 2;
            let mut slice = &buf[..actual_words.min(buf.len())];
            while let Some(&0) = slice.last() {
                slice = &slice[..slice.len() - 1];
            }
            let text = String::from_utf16(slice).map_err(|_| UserPathError::InvalidUtf16)?;
            return Ok(Some(text));
        }

        Err(UserPathError::Registry {
            op: "RegGetValueW(retry)",
            code: ERROR_MORE_DATA,
        })
    }

    fn write_reg_string(
        subkey: &str,
        value_name: &str,
        value: &str,
        value_type: REG_VALUE_TYPE,
    ) -> Result<(), UserPathError> {
        let subkey_w = to_wide_null(subkey);
        let value_w = to_wide_null(value_name);
        let data_w = to_wide_null(value);

        let mut hkey: HKEY = ptr::null_mut();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                ptr::null_mut(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_SET_VALUE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(UserPathError::Registry {
                op: "RegCreateKeyExW",
                code: status,
            });
        }
        let _guard = RegKeyGuard(hkey);

        let byte_len = (data_w.len() * 2) as u32;
        let set_status = unsafe {
            RegSetValueExW(
                hkey,
                value_w.as_ptr(),
                0,
                value_type,
                data_w.as_ptr().cast(),
                byte_len,
            )
        };
        if set_status != ERROR_SUCCESS {
            return Err(UserPathError::Registry {
                op: "RegSetValueExW",
                code: set_status,
            });
        }
        Ok(())
    }

    fn delete_reg_value(subkey: &str, value_name: &str) {
        let subkey_w = to_wide_null(subkey);
        let value_w = to_wide_null(value_name);
        let mut hkey: HKEY = ptr::null_mut();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if status != ERROR_SUCCESS {
            return;
        }
        let _guard = RegKeyGuard(hkey);
        unsafe {
            RegDeleteValueW(hkey, value_w.as_ptr());
        }
    }

    fn broadcast_environment_change() {
        let env_w = to_wide_null("Environment");
        let mut result: usize = 0;
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0 as WPARAM,
                env_w.as_ptr() as LPARAM,
                SMTO_ABORTIFHUNG,
                5000,
                &mut result,
            );
        }
    }

    pub fn user_path_contains_dir(dir: &str) -> Result<bool, UserPathError> {
        let normalized = normalize_windows_dir(dir)?;
        let Some(raw) = read_reg_string_no_expand(ENV_SUBKEY, PATH_VALUE)? else {
            return Ok(false);
        };
        Ok(contains_dir(&raw, &normalized))
    }

    pub fn add_dir_to_user_path(dir: &str) -> Result<UserPathOpResult, UserPathError> {
        let normalized = normalize_windows_dir(dir)?;
        let existing = read_reg_string_no_expand(ENV_SUBKEY, PATH_VALUE)?.unwrap_or_default();
        let (updated, changed) = add_dir_to_path_value(&existing, &normalized)?;
        if changed {
            write_reg_string(ENV_SUBKEY, PATH_VALUE, &updated, REG_EXPAND_SZ)?;
            broadcast_environment_change();
        }
        Ok(UserPathOpResult {
            dir: normalized,
            changed,
        })
    }

    pub fn remove_dir_from_user_path(dir: &str) -> Result<UserPathOpResult, UserPathError> {
        let normalized = normalize_windows_dir(dir)?;
        let Some(existing) = read_reg_string_no_expand(ENV_SUBKEY, PATH_VALUE)? else {
            return Ok(UserPathOpResult {
                dir: normalized,
                changed: false,
            });
        };
        let (updated, changed) = remove_dir_from_path_value(&existing, &normalized)?;
        if changed {
            write_reg_string(ENV_SUBKEY, PATH_VALUE, &updated, REG_EXPAND_SZ)?;
            broadcast_environment_change();
        }
        Ok(UserPathOpResult {
            dir: normalized,
            changed,
        })
    }

    /// 读取 NSIS 安装器记录的上次加入 PATH 的安装目录，供设置页与安装器保持一致。
    pub fn read_installer_cli_path_dir() -> Option<String> {
        read_reg_string_no_expand(INSTALLER_REG_SUBKEY, CLI_PATH_DIR_VALUE)
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
    }

    /// 同步更新 NSIS 安装器使用的 `CliInPath` / `CliPathDir` 状态键，
    /// 使设置页开关后的状态在下次重装、升级或卸载时生效。
    pub fn sync_installer_cli_path_state(enabled: bool, dir: Option<&str>) {
        if enabled {
            if let Some(d) = dir {
                let _ = write_reg_string(INSTALLER_REG_SUBKEY, CLI_IN_PATH_VALUE, "1", REG_SZ);
                let _ = write_reg_string(INSTALLER_REG_SUBKEY, CLI_PATH_DIR_VALUE, d, REG_SZ);
            }
        } else {
            delete_reg_value(INSTALLER_REG_SUBKEY, CLI_IN_PATH_VALUE);
            delete_reg_value(INSTALLER_REG_SUBKEY, CLI_PATH_DIR_VALUE);
        }
    }
}

#[cfg(windows)]
pub use win::{
    add_dir_to_user_path, read_installer_cli_path_dir, remove_dir_from_user_path,
    sync_installer_cli_path_state, user_path_contains_dir,
};

#[cfg(not(windows))]
pub fn user_path_contains_dir(_dir: &str) -> Result<bool, UserPathError> {
    Err(UserPathError::UnsupportedPlatform)
}

#[cfg(not(windows))]
pub fn add_dir_to_user_path(_dir: &str) -> Result<UserPathOpResult, UserPathError> {
    Err(UserPathError::UnsupportedPlatform)
}

#[cfg(not(windows))]
pub fn remove_dir_from_user_path(_dir: &str) -> Result<UserPathOpResult, UserPathError> {
    Err(UserPathError::UnsupportedPlatform)
}

#[cfg(not(windows))]
pub fn read_installer_cli_path_dir() -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn sync_installer_cli_path_state(_enabled: bool, _dir: Option<&str>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_windows_dir_trims_slashes_and_preserves_drive_root() {
        assert_eq!(
            normalize_windows_dir(r"  C:\Users\Alice\AppData\Local\RelWatch\  ").unwrap(),
            r"C:\Users\Alice\AppData\Local\RelWatch"
        );
        assert_eq!(
            normalize_windows_dir(r#""C:\Program Files\RelWatch\\""#).unwrap(),
            r"C:\Program Files\RelWatch"
        );
        assert_eq!(normalize_windows_dir(r"C:\").unwrap(), r"C:\");
        assert!(normalize_windows_dir("   ").is_err());
        assert!(normalize_windows_dir(r"C:\foo;C:\bar").is_err());
        assert!(normalize_windows_dir("C:\\foo\nbar").is_err());
    }

    #[test]
    fn add_dir_preserves_env_vars_and_handles_very_long_paths() {
        // 构造远超 NSIS 1024 字符上限的 PATH（> 4000 字符）
        let long_entries: Vec<String> = (0..50)
            .map(|i| {
                format!(
                    r"C:\Users\Dev\AppData\Local\Microsoft\WinGet\Packages\Example.Package_{i:02}_LongName_8wekyb3d8bbwe\bin"
                )
            })
            .collect();
        let existing = format!(r"%LOCALAPPDATA%\agy\bin;%PNPM_HOME%\bin;{}", long_entries.join(";"));
        assert!(existing.len() > 4000);

        let target = r"C:\Users\Dev\AppData\Local\RelWatch\";
        let (updated, changed) = add_dir_to_path_value(&existing, target).unwrap();
        assert!(changed);
        assert!(updated.starts_with(r"%LOCALAPPDATA%\agy\bin;%PNPM_HOME%\bin;"));
        assert!(updated.ends_with(r";C:\Users\Dev\AppData\Local\RelWatch"));
        assert!(contains_dir(&updated, r"c:\users\dev\appdata\local\relwatch"));

        // 幂等：重复添加（不同大小写与尾反斜杠）不改写原字符串
        let (second, changed_again) =
            add_dir_to_path_value(&updated, r"c:\users\dev\appdata\local\relwatch\").unwrap();
        assert!(!changed_again);
        assert_eq!(second, updated);
    }

    #[test]
    fn remove_dir_matches_case_insensitively_and_strips_duplicates() {
        let raw = r"%LOCALAPPDATA%\agy\bin;C:\Users\Dev\RelWatch\;C:\Tools;c:\users\dev\relwatch;";
        let (updated, changed) =
            remove_dir_from_path_value(raw, r"C:\Users\Dev\RelWatch").unwrap();
        assert!(changed);
        assert_eq!(updated, r"%LOCALAPPDATA%\agy\bin;C:\Tools");
        assert!(!contains_dir(&updated, r"C:\Users\Dev\RelWatch"));

        // 不存在时返回 changed = false 且原样保留
        let (unchanged, changed2) =
            remove_dir_from_path_value(&updated, r"C:\Users\Dev\RelWatch").unwrap();
        assert!(!changed2);
        assert_eq!(unchanged, updated);
    }

    #[test]
    fn add_dir_on_empty_or_whitespace_path_initializes_cleanly() {
        let (updated, changed) = add_dir_to_path_value("", r"C:\RelWatch\").unwrap();
        assert!(changed);
        assert_eq!(updated, r"C:\RelWatch");

        let (updated2, changed2) = add_dir_to_path_value(";; ;", r"C:\RelWatch").unwrap();
        assert!(changed2);
        assert_eq!(updated2, r"C:\RelWatch");
    }

    #[test]
    fn remove_last_remaining_entry_produces_empty_string() {
        let (updated, changed) =
            remove_dir_from_path_value(r"C:\RelWatch\", r"c:\relwatch").unwrap();
        assert!(changed);
        assert_eq!(updated, "");
    }
}

pub mod discovery;
pub mod dto;
pub mod protocol;
pub mod user_path;

pub use discovery::{
    default_discovery_path, default_internal_discovery_path, read_discovery,
    remove_discovery_if_matches, remove_discovery_if_pid, write_discovery_atomic, DiscoveryInfo,
    TransportKind, DEFAULT_DISCOVERY_FILENAME, DEFAULT_INTERNAL_DISCOVERY_FILENAME,
    ENV_IPC_DISCOVERY,
};
pub use protocol::{
    error_codes, CapabilityScope, CapabilitySpec, ClientInfo, LocalApiMode, RpcError, RpcMeta,
    RpcRequest, RpcResponse, TimeoutClass, MAX_FRAME_BYTES, PROTOCOL_VERSION,
};
pub use user_path::{
    add_dir_to_path_value, add_dir_to_user_path, contains_dir, normalize_windows_dir,
    read_installer_cli_path_dir, remove_dir_from_path_value, remove_dir_from_user_path,
    sync_installer_cli_path_state, user_path_contains_dir, UserPathError, UserPathOpResult,
};

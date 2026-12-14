pub mod discovery;
pub mod dto;
pub mod protocol;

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

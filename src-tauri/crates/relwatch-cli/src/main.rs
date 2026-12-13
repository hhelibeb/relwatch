mod cli;
mod client;
mod mcp;

use std::path::PathBuf;
use std::process::ExitCode;

use relwatch_ipc::{default_discovery_path, error_codes, RpcResponse, ENV_IPC_DISCOVERY};

use crate::cli::{parse_args, usage_text, CliAction};
use crate::client::{call_rpc, exit_code_for_response};
use crate::mcp::run_mcp_stdio;

fn print_response(resp: &RpcResponse, pretty: bool) {
    let out = if pretty {
        serde_json::to_string_pretty(resp)
    } else {
        serde_json::to_string(resp)
    };
    match out {
        Ok(text) => println!("{text}"),
        Err(e) => {
            let fallback = serde_json::json!({
                "ok": false,
                "error": {
                    "code": error_codes::INTERNAL_ERROR,
                    "message": e.to_string(),
                    "retryable": false
                }
            });
            println!("{fallback}");
        }
    }
}

fn resolve_discovery_path(
    explicit: Option<PathBuf>,
    env_override: Option<String>,
) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(path);
    }
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    default_discovery_path()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let env_discovery = std::env::var(ENV_IPC_DISCOVERY).ok();
    match parse_args(&args) {
        Ok(CliAction::Help) => {
            print!("{}", usage_text());
            ExitCode::SUCCESS
        }
        Ok(CliAction::Version) => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(CliAction::Rpc(inv)) => {
            let Some(discovery_path) = resolve_discovery_path(inv.discovery, env_discovery) else {
                let err = RpcResponse::err(
                    None,
                    error_codes::INTERNAL_ERROR,
                    "Unable to determine RelWatch app data directory; pass --discovery <path>",
                    false,
                );
                print_response(&err, inv.pretty);
                return ExitCode::from(1);
            };
            let resp = call_rpc(&discovery_path, &inv.method, inv.params, &inv.client_name);
            let code = exit_code_for_response(&resp);
            print_response(&resp, inv.pretty);
            ExitCode::from(code as u8)
        }
        Ok(CliAction::Mcp(opts)) => {
            let Some(discovery_path) = resolve_discovery_path(opts.discovery, env_discovery) else {
                eprintln!("relwatch-cli mcp: unable to determine RelWatch app data directory; pass --discovery <path>");
                return ExitCode::from(1);
            };
            if let Err(e) = run_mcp_stdio(&discovery_path, &opts.client_name) {
                eprintln!("relwatch-cli mcp: I/O error: {e}");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Err(msg) => {
            let err = RpcResponse::err(None, error_codes::INVALID_PARAMS, msg, false);
            print_response(&err, false);
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_discovery_path_prefers_explicit_flag_over_env() {
        let explicit = PathBuf::from("/explicit/ipc.json");
        let resolved = resolve_discovery_path(
            Some(explicit.clone()),
            Some("/env/ipc-internal.json".to_string()),
        );
        assert_eq!(resolved, Some(explicit));
    }

    #[test]
    fn resolve_discovery_path_uses_non_empty_env_override() {
        let resolved = resolve_discovery_path(None, Some("  /env/ipc-internal.json  ".to_string()));
        assert_eq!(resolved, Some(PathBuf::from("/env/ipc-internal.json")));
    }

    #[test]
    fn resolve_discovery_path_ignores_blank_env_override() {
        let resolved = resolve_discovery_path(None, Some("   ".to_string()));
        assert_eq!(resolved, default_discovery_path());
    }
}

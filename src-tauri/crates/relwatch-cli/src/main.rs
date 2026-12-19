mod cli;
mod client;
mod mcp;

use std::path::PathBuf;
use std::process::ExitCode;

use relwatch_ipc::{
    add_dir_to_user_path, default_discovery_path, error_codes, remove_dir_from_user_path,
    user_path_contains_dir, RpcResponse, ENV_IPC_DISCOVERY,
};

use crate::cli::{parse_args, usage_text, CliAction, UserPathAction};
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
        Ok(CliAction::UserPath(action)) => run_user_path_action(action),
        Err(msg) => {
            let err = RpcResponse::err(None, error_codes::INVALID_PARAMS, msg, false);
            print_response(&err, false);
            ExitCode::from(1)
        }
    }
}

fn run_user_path_action(action: UserPathAction) -> ExitCode {
    match action {
        UserPathAction::Add(dir) => match add_dir_to_user_path(&dir) {
            Ok(res) => {
                if res.changed {
                    println!("Added to user PATH: {}", res.dir);
                } else {
                    println!("Already in user PATH: {}", res.dir);
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Failed to add directory to user PATH: {e}");
                ExitCode::from(1)
            }
        },
        UserPathAction::Remove(dir) => match remove_dir_from_user_path(&dir) {
            Ok(res) => {
                if res.changed {
                    println!("Removed from user PATH: {}", res.dir);
                } else {
                    println!("Not present in user PATH: {}", res.dir);
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Failed to remove directory from user PATH: {e}");
                ExitCode::from(1)
            }
        },
        UserPathAction::Contains(dir) => match user_path_contains_dir(&dir) {
            Ok(true) => {
                println!("Present in user PATH");
                ExitCode::SUCCESS
            }
            Ok(false) => {
                println!("Not present in user PATH");
                ExitCode::from(1)
            }
            Err(e) => {
                eprintln!("Failed to query user PATH: {e}");
                ExitCode::from(2)
            }
        },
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

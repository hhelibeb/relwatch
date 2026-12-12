mod cli;
mod client;

use std::process::ExitCode;

use relwatch_ipc::{default_discovery_path, error_codes, RpcResponse};

use crate::cli::{parse_args, usage_text, CliAction};
use crate::client::{call_rpc, exit_code_for_response};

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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
            let Some(discovery_path) = inv.discovery.or_else(default_discovery_path) else {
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
        Err(msg) => {
            let err = RpcResponse::err(None, error_codes::INVALID_PARAMS, msg, false);
            print_response(&err, false);
            ExitCode::from(1)
        }
    }
}

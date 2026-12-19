use std::path::PathBuf;

use serde_json::{json, Value};

#[derive(Debug, PartialEq, Eq)]
pub enum CliAction {
    Help,
    Version,
    Rpc(RpcInvocation),
    Mcp(McpOptions),
    UserPath(UserPathAction),
}

#[derive(Debug, PartialEq, Eq)]
pub enum UserPathAction {
    Add(String),
    Remove(String),
    Contains(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct McpOptions {
    pub discovery: Option<PathBuf>,
    pub client_name: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RpcInvocation {
    pub discovery: Option<PathBuf>,
    pub pretty: bool,
    pub client_name: String,
    pub method: String,
    pub params: Value,
}

pub fn usage_text() -> &'static str {
    concat!(
        "relwatch-cli ",
        env!("CARGO_PKG_VERSION"),
        " - Lightweight JSON CLI & Stdio MCP server for RelWatch local control API\n\n",
        "GLOBAL OPTIONS:\n",
        "  --pretty                  Pretty-print JSON output\n",
        "  --discovery <path>        Override path to ipc.json\n",
        "  --client <name>           Client name for audit logs (default: relwatch-cli / relwatch-mcp)\n",
        "  -h, --help                Show this help\n",
        "  -V, --version             Show CLI version\n\n",
        "COMMANDS:\n",
        "  ping\n",
        "  capabilities\n",
        "  mcp\n",
        "  digest [--since <iso8601>] [--hours <n>] [--unread|--read] [--type <type>] [--limit <n>] [--per-source <n>]\n",
        "  sources list [--type <type>] [--enabled <true|false>]\n",
        "  sources add <type> <owner> [repo] [--config <json>]\n",
        "  sources update <id> [--enabled <true|false>] [--muted <true|false>]\n",
        "  releases list [--unread|--read] [--source <id>] [--type <type>] [--flag <0..6>] [--since <iso8601>] [--limit <n>] [--offset <n>]\n",
        "  releases search [--include-body] [--unread|--read] [--source <id>] [--type <type>] [--limit <n>] [--offset <n>] [--] <query>\n",
        "  releases get <id> [--max-chars <n>] [--include-translated]\n",
        "  releases digest [--since <iso8601>] [--hours <n>] [--unread|--read] [--type <type>] [--limit <n>] [--per-source <n>]\n",
        "  releases translate <id> [--max-chars <n>]\n",
        "  releases mark <id...|id1,id2|--ids id1,id2> --status <pending|clicked|ignored>\n",
        "  releases flag <id...|id1,id2|--ids id1,id2> --flag <0..6>\n",
        "  poll status\n",
        "  poll run [--source <id>]\n",
        "  logs search [--level <INFO|WARN|ERROR|DEBUG|ALL>] [--query <text>] [--limit <n>] [--offset <n>]\n",
        "  automation list [--enabled <true|false>]\n",
        "  automation runs [--rule <id>] [--status <status>] [--limit <n>] [--offset <n>]\n",
        "  automation create (--json <json> | --name <name> --instruction <text> [--enabled <bool>] [--skill <path>] [--source-type <type>] [--source-id <id>] [--keyword <kw>] [--exclude-keyword <kw>] [--exclude-prerelease])\n",
        "  automation update <id> [--enabled <true|false>] [--name <name>] [--instruction <text>] [--json <patch_json>]\n",
        "  automation delete <id>\n"
    )
}

pub fn parse_args(args: &[String]) -> Result<CliAction, String> {
    let mut discovery: Option<PathBuf> = None;
    let mut pretty = false;
    let mut client_name: Option<String> = None;
    let mut rest: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        if args[i] == "--" {
            if !rest.is_empty() {
                rest.push("--".to_string());
            }
            rest.extend(args[i + 1..].iter().cloned());
            break;
        }
        match args[i].as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--pretty" => {
                pretty = true;
                i += 1;
            }
            "--discovery" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Missing value for --discovery".to_string())?;
                discovery = Some(PathBuf::from(val));
                i += 2;
            }
            "--client" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "Missing value for --client".to_string())?;
                client_name = Some(val.clone());
                i += 2;
            }
            other => {
                rest.push(other.to_string());
                i += 1;
            }
        }
    }

    if rest.is_empty() {
        return Ok(CliAction::Help);
    }

    if rest[0] == "mcp" {
        if rest.len() > 1 {
            return Err(format!("Unexpected argument '{}' for mcp", rest[1]));
        }
        return Ok(CliAction::Mcp(McpOptions {
            discovery,
            client_name: client_name.unwrap_or_else(|| "relwatch-mcp".to_string()),
        }));
    }

    if rest[0] == "__user-path" {
        return Ok(CliAction::UserPath(parse_user_path(&rest[1..])?));
    }

    let (method, params) = match rest[0].as_str() {
        "ping" => {
            if rest.len() > 1 {
                return Err(format!("Unexpected argument '{}'", rest[1]));
            }
            ("system.ping".to_string(), json!({}))
        }
        "capabilities" => {
            if rest.len() > 1 {
                return Err(format!("Unexpected argument '{}'", rest[1]));
            }
            ("system.capabilities".to_string(), json!({}))
        }
        "digest" => parse_digest(&rest[1..])?,
        "sources" => parse_sources(&rest[1..])?,
        "releases" => parse_releases(&rest[1..])?,
        "poll" => parse_poll(&rest[1..])?,
        "logs" => parse_logs(&rest[1..])?,
        "automation" => parse_automation(&rest[1..])?,
        other => return Err(format!("Unknown command '{other}'. Use --help for usage.")),
    };

    Ok(CliAction::Rpc(RpcInvocation {
        discovery,
        pretty,
        client_name: client_name.unwrap_or_else(|| "relwatch-cli".to_string()),
        method,
        params,
    }))
}

fn next_val<'a>(args: &'a [String], i: usize, flag: &str) -> Result<&'a str, String> {
    args.get(i + 1)
        .map(String::as_str)
        .ok_or_else(|| format!("Missing value for {flag}"))
}

fn parse_bool(raw: &str, flag: &str) -> Result<bool, String> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(format!("Invalid boolean '{raw}' for {flag}")),
    }
}

fn parse_i64(raw: &str, label: &str) -> Result<i64, String> {
    raw.parse::<i64>()
        .map_err(|_| format!("Invalid integer '{raw}' for {label}"))
}

fn parse_u32(raw: &str, label: &str) -> Result<u32, String> {
    raw.parse::<u32>()
        .map_err(|_| format!("Invalid unsigned integer '{raw}' for {label}"))
}

fn parse_id_list(tokens: &[String]) -> Result<Vec<i64>, String> {
    let mut ids = Vec::new();
    for tok in tokens {
        for part in tok.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            ids.push(parse_i64(trimmed, "id")?);
        }
    }
    if ids.is_empty() {
        return Err("At least one release id is required".to_string());
    }
    Ok(ids)
}

fn parse_sources(args: &[String]) -> Result<(String, Value), String> {
    let sub = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| "Missing sources subcommand (list|add|update)".to_string())?;
    let tail = &args[1..];
    match sub {
        "list" => {
            let mut source_type: Option<String> = None;
            let mut enabled: Option<bool> = None;
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--type" => {
                        source_type = Some(next_val(tail, i, "--type")?.to_string());
                        i += 2;
                    }
                    "--enabled" => {
                        enabled = Some(parse_bool(next_val(tail, i, "--enabled")?, "--enabled")?);
                        i += 2;
                    }
                    other => return Err(format!("Unknown option '{other}' for sources list")),
                }
            }
            Ok((
                "sources.list".into(),
                json!({ "source_type": source_type, "enabled": enabled }),
            ))
        }
        "add" => {
            let mut positionals: Vec<String> = Vec::new();
            let mut config: Option<String> = None;
            let mut after_double_dash = false;
            let mut i = 0;
            while i < tail.len() {
                if !after_double_dash && tail[i] == "--" {
                    after_double_dash = true;
                    i += 1;
                    continue;
                }
                if after_double_dash {
                    positionals.push(tail[i].clone());
                    i += 1;
                    continue;
                }
                match tail[i].as_str() {
                    "--config" => {
                        config = Some(next_val(tail, i, "--config")?.to_string());
                        i += 2;
                    }
                    other if other.starts_with("--") => {
                        return Err(format!("Unknown option '{other}' for sources add"));
                    }
                    pos => {
                        positionals.push(pos.to_string());
                        i += 1;
                    }
                }
            }
            if positionals.len() < 2 || positionals.len() > 3 {
                return Err("Usage: sources add <type> <owner> [repo] [--config <json>]".into());
            }
            let source_type = positionals[0].clone();
            let owner = positionals[1].clone();
            let repo = positionals.get(2).cloned().unwrap_or_default();
            if matches!(
                source_type.to_ascii_lowercase().as_str(),
                "github" | "huggingface"
            ) && repo.trim().is_empty()
            {
                return Err(format!(
                    "sources add {source_type} requires <owner> and <repo>"
                ));
            }
            Ok((
                "sources.add".into(),
                json!({
                    "source_type": source_type,
                    "owner": owner,
                    "repo": repo,
                    "config": config,
                }),
            ))
        }
        "update" => {
            let id_raw = tail
                .first()
                .ok_or_else(|| "Usage: sources update <id> [--enabled bool] [--muted bool]".to_string())?;
            let id = parse_i64(id_raw, "source id")?;
            let mut enabled: Option<bool> = None;
            let mut muted: Option<bool> = None;
            let mut i = 1;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--enabled" => {
                        enabled = Some(parse_bool(next_val(tail, i, "--enabled")?, "--enabled")?);
                        i += 2;
                    }
                    "--muted" => {
                        muted = Some(parse_bool(next_val(tail, i, "--muted")?, "--muted")?);
                        i += 2;
                    }
                    other => return Err(format!("Unknown option '{other}' for sources update")),
                }
            }
            if enabled.is_none() && muted.is_none() {
                return Err("sources update requires at least --enabled or --muted".into());
            }
            Ok((
                "sources.update".into(),
                json!({ "id": id, "enabled": enabled, "muted": muted }),
            ))
        }
        other => Err(format!("Unknown sources subcommand '{other}'")),
    }
}

fn parse_releases(args: &[String]) -> Result<(String, Value), String> {
    let sub = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| {
            "Missing releases subcommand (list|search|get|digest|translate|mark|flag)".to_string()
        })?;
    let tail = &args[1..];
    match sub {
        "list" => {
            let mut unread: Option<bool> = None;
            let mut source_id: Option<i64> = None;
            let mut source_type: Option<String> = None;
            let mut flag: Option<i64> = None;
            let mut since: Option<String> = None;
            let mut limit: Option<u32> = None;
            let mut offset: Option<u32> = None;

            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--unread" => {
                        if unread == Some(false) {
                            return Err("Cannot combine --unread and --read".to_string());
                        }
                        unread = Some(true);
                        i += 1;
                    }
                    "--read" => {
                        if unread == Some(true) {
                            return Err("Cannot combine --unread and --read".to_string());
                        }
                        unread = Some(false);
                        i += 1;
                    }
                    "--source" => {
                        source_id = Some(parse_i64(next_val(tail, i, "--source")?, "--source")?);
                        i += 2;
                    }
                    "--type" => {
                        source_type = Some(next_val(tail, i, "--type")?.to_string());
                        i += 2;
                    }
                    "--flag" => {
                        flag = Some(parse_i64(next_val(tail, i, "--flag")?, "--flag")?);
                        i += 2;
                    }
                    "--since" => {
                        since = Some(next_val(tail, i, "--since")?.to_string());
                        i += 2;
                    }
                    "--limit" => {
                        limit = Some(parse_u32(next_val(tail, i, "--limit")?, "--limit")?);
                        i += 2;
                    }
                    "--offset" => {
                        offset = Some(parse_u32(next_val(tail, i, "--offset")?, "--offset")?);
                        i += 2;
                    }
                    other => return Err(format!("Unknown option '{other}' for releases list")),
                }
            }
            Ok((
                "releases.list".into(),
                json!({
                    "unread": unread,
                    "source_id": source_id,
                    "source_type": source_type,
                    "flag": flag,
                    "since": since,
                    "limit": limit,
                    "offset": offset,
                }),
            ))
        }
        "search" => {
            let mut query: Option<String> = None;
            let mut include_body = false;
            let mut unread: Option<bool> = None;
            let mut source_id: Option<i64> = None;
            let mut source_type: Option<String> = None;
            let mut limit: Option<u32> = None;
            let mut offset: Option<u32> = None;

            let mut after_double_dash = false;
            let mut i = 0;
            while i < tail.len() {
                if !after_double_dash && tail[i] == "--" {
                    after_double_dash = true;
                    i += 1;
                    continue;
                }
                if after_double_dash {
                    if query.is_some() {
                        return Err(format!("Unexpected extra query argument '{}'", tail[i]));
                    }
                    query = Some(tail[i].clone());
                    i += 1;
                    continue;
                }
                match tail[i].as_str() {
                    "--include-body" => {
                        include_body = true;
                        i += 1;
                    }
                    "--unread" => {
                        if unread == Some(false) {
                            return Err("Cannot specify both --unread and --read".to_string());
                        }
                        unread = Some(true);
                        i += 1;
                    }
                    "--read" => {
                        if unread == Some(true) {
                            return Err("Cannot specify both --unread and --read".to_string());
                        }
                        unread = Some(false);
                        i += 1;
                    }
                    "--source" => {
                        source_id = Some(parse_i64(next_val(tail, i, "--source")?, "--source")?);
                        i += 2;
                    }
                    "--type" => {
                        source_type = Some(next_val(tail, i, "--type")?.to_string());
                        i += 2;
                    }
                    "--limit" => {
                        limit = Some(parse_u32(next_val(tail, i, "--limit")?, "--limit")?);
                        i += 2;
                    }
                    "--offset" => {
                        offset = Some(parse_u32(next_val(tail, i, "--offset")?, "--offset")?);
                        i += 2;
                    }
                    other if other.starts_with("--") => {
                        return Err(format!("Unknown option '{other}' for releases search"));
                    }
                    pos => {
                        if query.is_some() {
                            return Err(format!("Unexpected extra query argument '{pos}'"));
                        }
                        query = Some(pos.to_string());
                        i += 1;
                    }
                }
            }
            let query = query.ok_or_else(|| "Usage: releases search <query> [options]".to_string())?;
            Ok((
                "releases.search".into(),
                json!({
                    "query": query,
                    "include_body": include_body,
                    "unread": unread,
                    "source_id": source_id,
                    "source_type": source_type,
                    "limit": limit,
                    "offset": offset,
                }),
            ))
        }
        "get" => {
            let id_raw = tail
                .first()
                .ok_or_else(|| "Usage: releases get <id> [--max-chars <n>] [--include-translated]".to_string())?;
            let id = parse_i64(id_raw, "release id")?;
            let mut max_chars: Option<usize> = None;
            let mut include_translated = false;
            let mut i = 1;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--max-chars" => {
                        let n = parse_u32(next_val(tail, i, "--max-chars")?, "--max-chars")?;
                        max_chars = Some(n as usize);
                        i += 2;
                    }
                    "--include-translated" => {
                        include_translated = true;
                        i += 1;
                    }
                    other => return Err(format!("Unknown option '{other}' for releases get")),
                }
            }
            Ok((
                "releases.get".into(),
                json!({
                    "id": id,
                    "max_chars": max_chars,
                    "include_translated": include_translated,
                }),
            ))
        }
        "digest" => parse_digest(tail),
        "translate" => {
            let id_raw = tail
                .first()
                .ok_or_else(|| "Usage: releases translate <id> [--max-chars <n>]".to_string())?;
            let id = parse_i64(id_raw, "release id")?;
            let mut max_chars: Option<usize> = None;
            let mut i = 1;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--max-chars" => {
                        let n = parse_u32(next_val(tail, i, "--max-chars")?, "--max-chars")?;
                        max_chars = Some(n as usize);
                        i += 2;
                    }
                    other => {
                        return Err(format!("Unknown option '{other}' for releases translate"))
                    }
                }
            }
            Ok((
                "releases.translate".into(),
                json!({ "id": id, "max_chars": max_chars }),
            ))
        }
        "mark" => {
            let mut id_tokens: Vec<String> = Vec::new();
            let mut status: Option<String> = None;
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--status" => {
                        status = Some(next_val(tail, i, "--status")?.to_string());
                        i += 2;
                    }
                    "--ids" => {
                        id_tokens.push(next_val(tail, i, "--ids")?.to_string());
                        i += 2;
                    }
                    other if other.starts_with("--") => {
                        return Err(format!("Unknown option '{other}' for releases mark"));
                    }
                    pos => {
                        id_tokens.push(pos.to_string());
                        i += 1;
                    }
                }
            }
            let status = status.ok_or_else(|| "releases mark requires --status <pending|clicked|ignored>".to_string())?;
            let ids = parse_id_list(&id_tokens)?;
            Ok(("releases.mark".into(), json!({ "ids": ids, "status": status })))
        }
        "flag" => {
            let mut id_tokens: Vec<String> = Vec::new();
            let mut flag: Option<i64> = None;
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--flag" => {
                        flag = Some(parse_i64(next_val(tail, i, "--flag")?, "--flag")?);
                        i += 2;
                    }
                    "--ids" => {
                        id_tokens.push(next_val(tail, i, "--ids")?.to_string());
                        i += 2;
                    }
                    other if other.starts_with("--") => {
                        return Err(format!("Unknown option '{other}' for releases flag"));
                    }
                    pos => {
                        id_tokens.push(pos.to_string());
                        i += 1;
                    }
                }
            }
            let flag = flag.ok_or_else(|| "releases flag requires --flag <0..6>".to_string())?;
            let ids = parse_id_list(&id_tokens)?;
            Ok(("releases.flag".into(), json!({ "ids": ids, "flag": flag })))
        }
        other => Err(format!("Unknown releases subcommand '{other}'")),
    }
}

fn parse_poll(args: &[String]) -> Result<(String, Value), String> {
    let sub = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| "Missing poll subcommand (status|run)".to_string())?;
    let tail = &args[1..];
    match sub {
        "status" => {
            if !tail.is_empty() {
                return Err(format!("Unexpected argument '{}'", tail[0]));
            }
            Ok(("poll.status".into(), json!({})))
        }
        "run" => {
            let mut source_id: Option<i64> = None;
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--source" => {
                        source_id = Some(parse_i64(next_val(tail, i, "--source")?, "--source")?);
                        i += 2;
                    }
                    other => return Err(format!("Unknown option '{other}' for poll run")),
                }
            }
            Ok(("poll.run".into(), json!({ "source_id": source_id })))
        }
        other => Err(format!("Unknown poll subcommand '{other}'")),
    }
}

fn parse_logs(args: &[String]) -> Result<(String, Value), String> {
    let sub = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| "Missing logs subcommand (search)".to_string())?;
    if sub != "search" {
        return Err(format!("Unknown logs subcommand '{sub}'"));
    }
    let tail = &args[1..];
    let mut level: Option<String> = None;
    let mut query: Option<String> = None;
    let mut limit: Option<u32> = None;
    let mut offset: Option<u32> = None;
    let mut i = 0;
    while i < tail.len() {
        match tail[i].as_str() {
            "--level" => {
                level = Some(next_val(tail, i, "--level")?.to_string());
                i += 2;
            }
            "--query" => {
                query = Some(next_val(tail, i, "--query")?.to_string());
                i += 2;
            }
            "--limit" => {
                limit = Some(parse_u32(next_val(tail, i, "--limit")?, "--limit")?);
                i += 2;
            }
            "--offset" => {
                offset = Some(parse_u32(next_val(tail, i, "--offset")?, "--offset")?);
                i += 2;
            }
            other => return Err(format!("Unknown option '{other}' for logs search")),
        }
    }
    Ok((
        "logs.search".into(),
        json!({ "level": level, "query": query, "limit": limit, "offset": offset }),
    ))
}

fn parse_digest(tail: &[String]) -> Result<(String, Value), String> {
    let mut since: Option<String> = None;
    let mut hours: Option<u32> = None;
    let mut unread: Option<bool> = None;
    let mut source_type: Option<String> = None;
    let mut max_items: Option<u32> = None;
    let mut limit_per_source: Option<u32> = None;

    let mut i = 0;
    while i < tail.len() {
        match tail[i].as_str() {
            "--since" => {
                since = Some(next_val(tail, i, "--since")?.to_string());
                i += 2;
            }
            "--hours" => {
                hours = Some(parse_u32(next_val(tail, i, "--hours")?, "--hours")?);
                i += 2;
            }
            "--unread" => {
                if unread == Some(false) {
                    return Err("Cannot combine --unread and --read".to_string());
                }
                unread = Some(true);
                i += 1;
            }
            "--read" => {
                if unread == Some(true) {
                    return Err("Cannot combine --unread and --read".to_string());
                }
                unread = Some(false);
                i += 1;
            }
            "--type" => {
                source_type = Some(next_val(tail, i, "--type")?.to_string());
                i += 2;
            }
            "--limit" => {
                max_items = Some(parse_u32(next_val(tail, i, "--limit")?, "--limit")?);
                i += 2;
            }
            "--per-source" => {
                limit_per_source = Some(parse_u32(
                    next_val(tail, i, "--per-source")?,
                    "--per-source",
                )?);
                i += 2;
            }
            other => return Err(format!("Unknown option '{other}' for digest")),
        }
    }

    Ok((
        "releases.digest".into(),
        json!({
            "since": since,
            "hours": hours,
            "unread": unread,
            "source_type": source_type,
            "max_items": max_items,
            "limit_per_source": limit_per_source,
        }),
    ))
}

fn parse_automation(args: &[String]) -> Result<(String, Value), String> {
    let sub = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| {
            "Missing automation subcommand (list|runs|create|update|delete)".to_string()
        })?;
    let tail = &args[1..];
    match sub {
        "list" => {
            let mut enabled: Option<bool> = None;
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--enabled" => {
                        enabled = Some(parse_bool(next_val(tail, i, "--enabled")?, "--enabled")?);
                        i += 2;
                    }
                    other => return Err(format!("Unknown option '{other}' for automation list")),
                }
            }
            Ok(("automation.list".into(), json!({ "enabled": enabled })))
        }
        "runs" => {
            let mut rule_id: Option<i64> = None;
            let mut status: Option<String> = None;
            let mut limit: Option<u32> = None;
            let mut offset: Option<u32> = None;
            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--rule" => {
                        rule_id = Some(parse_i64(next_val(tail, i, "--rule")?, "--rule")?);
                        i += 2;
                    }
                    "--status" => {
                        status = Some(next_val(tail, i, "--status")?.to_string());
                        i += 2;
                    }
                    "--limit" => {
                        limit = Some(parse_u32(next_val(tail, i, "--limit")?, "--limit")?);
                        i += 2;
                    }
                    "--offset" => {
                        offset = Some(parse_u32(next_val(tail, i, "--offset")?, "--offset")?);
                        i += 2;
                    }
                    other => return Err(format!("Unknown option '{other}' for automation runs")),
                }
            }
            Ok((
                "automation.runs".into(),
                json!({
                    "rule_id": rule_id,
                    "status": status,
                    "limit": limit,
                    "offset": offset,
                }),
            ))
        }
        "create" => {
            let mut raw_json: Option<String> = None;
            let mut name: Option<String> = None;
            let mut instruction: Option<String> = None;
            let mut enabled: Option<bool> = None;
            let mut skill_path: Option<String> = None;
            let mut source_types: Vec<String> = Vec::new();
            let mut source_ids: Vec<i64> = Vec::new();
            let mut title_keywords: Vec<String> = Vec::new();
            let mut exclude_keywords: Vec<String> = Vec::new();
            let mut exclude_prerelease = false;

            let mut i = 0;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--json" => {
                        raw_json = Some(next_val(tail, i, "--json")?.to_string());
                        i += 2;
                    }
                    "--name" => {
                        name = Some(next_val(tail, i, "--name")?.to_string());
                        i += 2;
                    }
                    "--instruction" => {
                        instruction = Some(next_val(tail, i, "--instruction")?.to_string());
                        i += 2;
                    }
                    "--enabled" => {
                        enabled = Some(parse_bool(next_val(tail, i, "--enabled")?, "--enabled")?);
                        i += 2;
                    }
                    "--skill" => {
                        skill_path = Some(next_val(tail, i, "--skill")?.to_string());
                        i += 2;
                    }
                    "--source-type" => {
                        source_types.push(next_val(tail, i, "--source-type")?.to_string());
                        i += 2;
                    }
                    "--source-id" => {
                        source_ids.push(parse_i64(
                            next_val(tail, i, "--source-id")?,
                            "--source-id",
                        )?);
                        i += 2;
                    }
                    "--keyword" => {
                        title_keywords.push(next_val(tail, i, "--keyword")?.to_string());
                        i += 2;
                    }
                    "--exclude-keyword" => {
                        exclude_keywords.push(next_val(tail, i, "--exclude-keyword")?.to_string());
                        i += 2;
                    }
                    "--exclude-prerelease" => {
                        exclude_prerelease = true;
                        i += 1;
                    }
                    other => return Err(format!("Unknown option '{other}' for automation create")),
                }
            }

            if let Some(json_str) = raw_json {
                let has_flag_override = name.is_some()
                    || instruction.is_some()
                    || skill_path.is_some()
                    || enabled.is_some()
                    || !source_types.is_empty()
                    || !source_ids.is_empty()
                    || !title_keywords.is_empty()
                    || !exclude_keywords.is_empty()
                    || exclude_prerelease;
                if has_flag_override {
                    return Err(
                        "Cannot combine --json with individual field flags for automation create"
                            .to_string(),
                    );
                }
                let parsed: Value = serde_json::from_str(&json_str)
                    .map_err(|e| format!("Invalid JSON for --json: {e}"))?;
                if !parsed.is_object() {
                    return Err("--json must be a JSON object".to_string());
                }
                return Ok(("automation.create".into(), parsed));
            }

            let name =
                name.ok_or_else(|| "automation create requires --name or --json".to_string())?;
            let instruction = instruction
                .ok_or_else(|| "automation create requires --instruction or --json".to_string())?;
            let mut action_config = serde_json::Map::new();
            action_config.insert("instruction".to_string(), json!(instruction));
            if let Some(sp) = skill_path {
                action_config.insert("skill_path".to_string(), json!(sp));
            }
            Ok((
                "automation.create".into(),
                json!({
                    "name": name,
                    "enabled": enabled.unwrap_or(true),
                    "conditions": {
                        "source_types": source_types,
                        "source_ids": source_ids,
                        "title_keywords": title_keywords,
                        "exclude_keywords": exclude_keywords,
                        "exclude_prerelease": exclude_prerelease,
                    },
                    "action_config": Value::Object(action_config),
                }),
            ))
        }
        "update" => {
            let id_raw = tail.first().ok_or_else(|| {
                "Usage: automation update <id> [--enabled bool] [--name text] [--instruction text] [--json patch]"
                    .to_string()
            })?;
            let id = parse_i64(id_raw, "rule id")?;
            let mut raw_json: Option<String> = None;
            let mut enabled: Option<bool> = None;
            let mut name: Option<String> = None;
            let mut instruction: Option<String> = None;

            let mut i = 1;
            while i < tail.len() {
                match tail[i].as_str() {
                    "--json" => {
                        raw_json = Some(next_val(tail, i, "--json")?.to_string());
                        i += 2;
                    }
                    "--enabled" => {
                        enabled = Some(parse_bool(next_val(tail, i, "--enabled")?, "--enabled")?);
                        i += 2;
                    }
                    "--name" => {
                        name = Some(next_val(tail, i, "--name")?.to_string());
                        i += 2;
                    }
                    "--instruction" => {
                        instruction = Some(next_val(tail, i, "--instruction")?.to_string());
                        i += 2;
                    }
                    other => return Err(format!("Unknown option '{other}' for automation update")),
                }
            }

            let mut payload = if let Some(json_str) = raw_json {
                if enabled.is_some() || name.is_some() || instruction.is_some() {
                    return Err(
                        "Cannot combine --json with --enabled/--name/--instruction for automation update"
                            .to_string(),
                    );
                }
                let parsed: Value = serde_json::from_str(&json_str)
                    .map_err(|e| format!("Invalid JSON for --json: {e}"))?;
                let Some(obj) = parsed.as_object() else {
                    return Err("--json must be a JSON object".to_string());
                };
                obj.clone()
            } else {
                serde_json::Map::new()
            };
            payload.insert("id".to_string(), json!(id));
            if let Some(en) = enabled {
                payload.insert("enabled".to_string(), json!(en));
            }
            if let Some(n) = name {
                payload.insert("name".to_string(), json!(n));
            }
            if let Some(instr) = instruction {
                payload.insert(
                    "action_config".to_string(),
                    json!({ "instruction": instr }),
                );
            }
            if payload.len() <= 1 {
                return Err(
                    "automation update requires at least one of --enabled, --name, --instruction, or --json"
                        .to_string(),
                );
            }
            Ok(("automation.update".into(), Value::Object(payload)))
        }
        "delete" => {
            let id_raw = tail
                .first()
                .ok_or_else(|| "Usage: automation delete <id>".to_string())?;
            if tail.len() > 1 {
                return Err(format!("Unexpected argument '{}'", tail[1]));
            }
            let id = parse_i64(id_raw, "rule id")?;
            Ok(("automation.delete".into(), json!({ "id": id })))
        }
        other => Err(format!("Unknown automation subcommand '{other}'")),
    }
}

fn parse_user_path(args: &[String]) -> Result<UserPathAction, String> {
    let sub = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| "Usage: __user-path <add|remove|contains> <dir>".to_string())?;
    let tail = &args[1..];
    let dir_args: &[String] = match tail.first().map(String::as_str) {
        Some("--") => &tail[1..],
        _ => tail,
    };
    if dir_args.len() != 1 {
        return Err(format!("Usage: __user-path {sub} <dir>"));
    }
    let dir = dir_args[0].clone();
    match sub {
        "add" => Ok(UserPathAction::Add(dir)),
        "remove" => Ok(UserPathAction::Remove(dir)),
        "contains" => Ok(UserPathAction::Contains(dir)),
        other => Err(format!("Unknown __user-path subcommand '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn parses_core_commands_and_global_flags() {
        assert_eq!(parse_args(&s(&["--help"])).unwrap(), CliAction::Help);
        assert_eq!(parse_args(&s(&["--version"])).unwrap(), CliAction::Version);

        let CliAction::Rpc(inv) = parse_args(&s(&[
            "--pretty",
            "--client",
            "pi",
            "releases",
            "list",
            "--unread",
            "--source",
            "12",
            "--limit",
            "10",
        ]))
        .unwrap() else {
            panic!("expected Rpc");
        };
        assert!(inv.pretty);
        assert_eq!(inv.client_name, "pi");
        assert_eq!(inv.method, "releases.list");
        assert_eq!(inv.params["unread"], true);
        assert_eq!(inv.params["source_id"], 12);
        assert_eq!(inv.params["limit"], 10);
    }

    #[test]
    fn parses_batch_mark_and_flag_ids() {
        let CliAction::Rpc(inv) =
            parse_args(&s(&["releases", "mark", "1,2", "3", "--status", "clicked"])).unwrap()
        else {
            panic!("expected Rpc");
        };
        assert_eq!(inv.method, "releases.mark");
        assert_eq!(inv.params["ids"], json!([1, 2, 3]));
        assert_eq!(inv.params["status"], "clicked");

        let CliAction::Rpc(inv2) =
            parse_args(&s(&["releases", "flag", "--ids", "4,5", "--flag", "2"])).unwrap()
        else {
            panic!("expected Rpc");
        };
        assert_eq!(inv2.method, "releases.flag");
        assert_eq!(inv2.params["ids"], json!([4, 5]));
        assert_eq!(inv2.params["flag"], 2);
    }

    #[test]
    fn rejects_invalid_arguments() {
        assert!(parse_args(&s(&["sources", "update", "1"])).is_err());
        assert!(parse_args(&s(&["sources", "add", "github", "only-owner"])).is_err());
        assert!(parse_args(&s(&["releases", "list", "--unread", "--read"])).is_err());
        assert!(parse_args(&s(&["releases", "mark", "1"])).is_err());
        assert!(parse_args(&s(&["unknown"])).is_err());
    }

    #[test]
    fn supports_double_dash_and_logs_offset() {
        let CliAction::Rpc(inv) = parse_args(&s(&[
            "releases",
            "search",
            "--limit",
            "5",
            "--",
            "--breaking",
        ]))
        .unwrap() else {
            panic!("expected Rpc");
        };
        assert_eq!(inv.method, "releases.search");
        assert_eq!(inv.params["query"], "--breaking");
        assert_eq!(inv.params["limit"], 5);

        let CliAction::Rpc(logs_inv) =
            parse_args(&s(&["logs", "search", "--level", "error", "--offset", "20"])).unwrap()
        else {
            panic!("expected Rpc");
        };
        assert_eq!(logs_inv.method, "logs.search");
        assert_eq!(logs_inv.params["offset"], 20);
    }

    #[test]
    fn parses_phase2_mcp_digest_translate_and_automation_commands() {
        let CliAction::Mcp(mcp) = parse_args(&s(&["mcp"])).unwrap() else {
            panic!("expected Mcp");
        };
        assert_eq!(mcp.client_name, "relwatch-mcp");
        assert!(mcp.discovery.is_none());

        let CliAction::Mcp(mcp2) = parse_args(&s(&["--client", "cursor", "mcp"])).unwrap() else {
            panic!("expected Mcp");
        };
        assert_eq!(mcp2.client_name, "cursor");

        let CliAction::Rpc(digest) =
            parse_args(&s(&["digest", "--hours", "48", "--unread", "--per-source", "3"])).unwrap()
        else {
            panic!("expected Rpc");
        };
        assert_eq!(digest.method, "releases.digest");
        assert_eq!(digest.params["hours"], 48);
        assert_eq!(digest.params["unread"], true);
        assert_eq!(digest.params["limit_per_source"], 3);

        let CliAction::Rpc(tr) =
            parse_args(&s(&["releases", "translate", "99", "--max-chars", "4000"])).unwrap()
        else {
            panic!("expected Rpc");
        };
        assert_eq!(tr.method, "releases.translate");
        assert_eq!(tr.params["id"], 99);
        assert_eq!(tr.params["max_chars"], 4000);

        let CliAction::Rpc(auto_create) = parse_args(&s(&[
            "automation",
            "create",
            "--name",
            "Security Watch",
            "--instruction",
            "Inspect CVE",
            "--source-type",
            "github",
            "--exclude-prerelease",
        ]))
        .unwrap() else {
            panic!("expected Rpc");
        };
        assert_eq!(auto_create.method, "automation.create");
        assert_eq!(auto_create.params["name"], "Security Watch");
        assert_eq!(auto_create.params["conditions"]["exclude_prerelease"], true);
        assert!(
            auto_create.params["action_config"].get("skill_path").is_none(),
            "未传 --skill-path 时不应发送 null 字段，确保与 automation.create JSON Schema 一致"
        );

        let CliAction::Rpc(auto_upd) =
            parse_args(&s(&["automation", "update", "5", "--enabled", "false"])).unwrap()
        else {
            panic!("expected Rpc");
        };
        assert_eq!(auto_upd.method, "automation.update");
        assert_eq!(auto_upd.params["id"], 5);
        assert_eq!(auto_upd.params["enabled"], false);

        let CliAction::Rpc(auto_del) = parse_args(&s(&["automation", "delete", "5"])).unwrap()
        else {
            panic!("expected Rpc");
        };
        assert_eq!(auto_del.method, "automation.delete");
        assert_eq!(auto_del.params["id"], 5);

        let CliAction::Rpc(search_read) =
            parse_args(&s(&["releases", "search", "--read", "security"])).unwrap()
        else {
            panic!("expected Rpc");
        };
        assert_eq!(search_read.method, "releases.search");
        assert_eq!(search_read.params["unread"], false);
        assert_eq!(search_read.params["query"], "security");

        // releases search 不允许同时传 --unread 和 --read
        assert!(parse_args(&s(&["releases", "search", "--unread", "--read", "security"])).is_err());

        // --json 与 --enabled true 联用也必须被检测并拒绝
        let conflict = parse_args(&s(&[
            "automation",
            "create",
            "--json",
            r#"{"name":"x"}"#,
            "--enabled",
            "true",
        ]));
        assert!(conflict.is_err());

        // 内部隐藏命令 __user-path 解析
        assert_eq!(
            parse_args(&s(&["__user-path", "add", r"C:\Users\Dev\RelWatch"])).unwrap(),
            CliAction::UserPath(UserPathAction::Add(r"C:\Users\Dev\RelWatch".to_string()))
        );
        assert_eq!(
            parse_args(&s(&["__user-path", "remove", r"C:\Users\Dev\RelWatch"])).unwrap(),
            CliAction::UserPath(UserPathAction::Remove(r"C:\Users\Dev\RelWatch".to_string()))
        );
        assert_eq!(
            parse_args(&s(&["__user-path", "contains", r"C:\Users\Dev\RelWatch"])).unwrap(),
            CliAction::UserPath(UserPathAction::Contains(r"C:\Users\Dev\RelWatch".to_string()))
        );
        assert!(parse_args(&s(&["__user-path"])).is_err());
        assert!(parse_args(&s(&["__user-path", "add"])).is_err());
        assert!(parse_args(&s(&["__user-path", "add", "a", "b"])).is_err());
        assert!(parse_args(&s(&["__user-path", "unknown", "a"])).is_err());
    }
}

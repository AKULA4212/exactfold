//! Optional single-tool stdio transport. No request logs or session data.
//! Accept modern per-request metadata and the older initialize handshake.
use super::{project::Project, reader};
use anyhow::Result;
use clap::Parser;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

const VERSION: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const PROTOCOL: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const MAX_LINE: usize = 64 * 1024;

#[derive(Parser)]
#[command(
    bin_name = "exactfold mcp",
    about = "Serve exactfold_read over stdio, read-only and without snapshots.",
    after_help = "Linux with openat2 and procfs required. Only expose a trusted source tree without secrets. File content is visible to the client. No symlinks, hidden paths or mount crossings inside the tree. See MCP.md."
)]
struct Mcp {
    /// Absolute path to a trusted project subdirectory.
    #[arg(long, value_name = "PATH")]
    root: PathBuf,
}

fn problem(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn info() -> Value {
    json!({"name":"exactfold","version":env!("CARGO_PKG_VERSION")})
}

fn versions() -> Vec<&'static str> {
    std::iter::once(VERSION).chain(LEGACY).collect()
}

fn implementation(client: &Value) -> bool {
    client["name"].is_string() && client["version"].is_string()
}

#[derive(Default)]
enum Legacy {
    #[default]
    Start,
    Negotiated,
    Ready,
}

struct Server {
    project: Project,
    state: Legacy,
}

impl Server {
    fn handle(&mut self, req: &Value) -> Option<Value> {
        let invalid = || Some(problem(&Value::Null, -32600, "Invalid request"));
        if req["jsonrpc"] != "2.0" || req.get("result").is_some() || req.get("error").is_some() {
            return invalid();
        }
        let Some(method) = req["method"].as_str() else {
            return invalid();
        };
        let Some(id) = req.get("id") else {
            // The server sends no requests. A notification never receives
            // a response, even if the method or parameters are invalid.
            if method == "notifications/initialized" && matches!(self.state, Legacy::Negotiated) {
                self.state = Legacy::Ready;
            }
            return None;
        };
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return invalid();
        }
        let params = &req["params"];
        let bad = || Some(problem(id, -32602, "Invalid params"));
        if req.get("params").is_some() && !params.is_object()
            || params.get("_meta").is_some_and(|m| !m.is_object())
        {
            return bad();
        }
        let meta = &params["_meta"];
        let modern = meta.get(PROTOCOL).is_some();
        if modern {
            let Some(version) = meta[PROTOCOL].as_str() else {
                return bad();
            };
            if version != VERSION {
                let mut err = problem(id, -32022, "Unsupported protocol version");
                err["error"]["data"] = json!({"supported":versions(),"requested":version});
                return Some(err);
            }
            if !meta[CAPABILITIES].is_object()
                || meta.get(CLIENT).is_some_and(|v| !implementation(v))
            {
                return bad();
            }
        } else if method != "initialize" && method != "ping" && !matches!(self.state, Legacy::Ready)
        {
            return bad();
        }
        let mut result = match method {
            "initialize" if !modern => {
                let Some(version) = params["protocolVersion"].as_str() else {
                    return bad();
                };
                if !matches!(self.state, Legacy::Start)
                    || !implementation(&params["clientInfo"])
                    || !params["capabilities"].is_object()
                {
                    return bad();
                }
                self.state = Legacy::Negotiated;
                let usable = if LEGACY.contains(&version) {
                    version
                } else {
                    LEGACY[0]
                };
                json!({"protocolVersion":usable,"capabilities":{"tools":{}},"serverInfo":info()})
            }
            "server/discover" if modern => {
                json!({"supportedVersions":versions(),"capabilities":{"tools":{}},
                "_meta":{"io.modelcontextprotocol/serverInfo":info()}})
            }
            "ping" => json!({}),
            "tools/list" => {
                if params.get("cursor").is_some() {
                    return bad();
                }
                json!({"tools":[reader::tool()]})
            }
            "tools/call" => {
                if params["name"] != reader::NAME || !params["arguments"].is_object() {
                    return bad();
                }
                let (is_error, text) = match reader::read(&self.project, &params["arguments"]) {
                    Ok(text) => (false, text),
                    Err(err) => (true, err.to_string()),
                };
                json!({"content":[{"type":"text","text":text}],"isError":is_error})
            }
            _ => return Some(problem(id, -32601, "Method not found")),
        };
        if modern {
            result["resultType"] = json!("complete");
        }
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }

    fn listen(&mut self, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = input
                .by_ref()
                .take((MAX_LINE + 1) as u64)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            let response = if n > MAX_LINE {
                if line.last() != Some(&b'\n') {
                    input.skip_until(b'\n')?;
                }
                Some(problem(&Value::Null, -32600, "Request exceeds 64 KiB"))
            } else {
                match serde_json::from_slice::<Value>(&line) {
                    Ok(req) => self.handle(&req),
                    Err(_) => Some(problem(&Value::Null, -32700, "Parse error")),
                }
            };
            if let Some(msg) = response {
                serde_json::to_writer(&mut output, &msg)?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
        Ok(())
    }
}

pub(super) fn run() -> Result<String> {
    let options = Mcp::parse_from(std::env::args_os().skip(1));
    let project = Project::open(&options.root)?;
    Server {
        project,
        state: Legacy::default(),
    }
    .listen(io::stdin().lock(), io::stdout().lock())?;
    Ok(String::new())
}

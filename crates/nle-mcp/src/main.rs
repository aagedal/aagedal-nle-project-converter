use nle_mcp::McpServerConfig;
use std::path::PathBuf;

fn main() {
    let mut config = McpServerConfig::from_env();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let s = arg.to_string_lossy();
        match s.as_ref() {
            "--ffprobe" => {
                let Some(val) = args.next() else {
                    eprintln!("nle-mcp error: --ffprobe requires a path argument");
                    std::process::exit(2);
                };
                config.ffprobe_bin = PathBuf::from(val);
            }
            "--allowed-root" => {
                let Some(val) = args.next() else {
                    eprintln!("nle-mcp error: --allowed-root requires a directory argument");
                    std::process::exit(2);
                };
                config.allowed_roots.push(PathBuf::from(val));
            }
            "--help" | "-h" => {
                eprintln!(
                    "Usage: nle-mcp [--ffprobe <PATH>] [--allowed-root <DIR>]...\n\
                     Env: NLE_MCP_FFPROBE, NLE_MCP_ALLOWED_ROOT (PATH-separated)"
                );
                return;
            }
            other => {
                eprintln!("nle-mcp error: unknown argument '{other}' (use --help)");
                std::process::exit(2);
            }
        }
    }

    if config.allowed_roots.is_empty() {
        eprintln!(
            "nle-mcp note: running without --allowed-root (unrestricted filesystem access). \
             Pass --allowed-root <DIR> or set NLE_MCP_ALLOWED_ROOT to restrict file access."
        );
    }

    if let Err(err) = nle_mcp::run_stdio_with_config(&config) {
        eprintln!("nle-mcp fatal error: {err}");
        std::process::exit(1);
    }
}

fn main() {
    if let Err(err) = nle_mcp::run_stdio() {
        eprintln!("nle-mcp fatal error: {err}");
        std::process::exit(1);
    }
}

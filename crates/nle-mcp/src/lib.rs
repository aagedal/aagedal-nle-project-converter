use nle_core::{
    ConversionOptions, ConversionReport, NleFormat, PathRelinkRule, Project, ProjectInspection,
    TimelineInspection, detect_common_media_prefix_from_inspection,
    flatten_nested_and_multicam_clips,
};
use nle_draft::{
    CompileOptions, DraftSpec, FallbackProber, InitDraftOptions, InitSortOrder, MediaManifest,
    PatchOptions, PatchSpec, ProberMode, ScanOptions, apply_patch_to_project, compile_draft,
    draft_spec_json_schema, init_draft_from_manifest, media_manifest_json_schema,
    patch_spec_json_schema, scan_media_folder,
};
use nle_effects::analyze_project_effects;
use nle_pipeline::{
    ConversionPipelineParams, EffectPolicy, default_target_for_source, paths_refer_to_same_file,
    resolve_selected_sequences, writable_format_from_ext,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

const SERVER_NAME: &str = "aagedal-nle-mcp";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";
const MAX_MCP_MESSAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_MCP_HEADER_LINE_BYTES: usize = 16 * 1024;
const MAX_MCP_HEADERS: usize = 32;
const MAX_SCAN_THREADS: usize = 32;

/// Server-side configuration for `nle-mcp`.
///
/// Security-sensitive settings (such as the `ffprobe` executable path and optional
/// filesystem root restrictions) are configured exclusively by the host process, never
/// by untrusted MCP tool arguments.
#[derive(Debug, Clone)]
pub struct McpServerConfig {
    pub ffprobe_bin: PathBuf,
    /// When non-empty, all filesystem paths read or written by MCP tools must resolve
    /// inside one of these root directories.
    pub allowed_roots: Vec<PathBuf>,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            ffprobe_bin: PathBuf::from("ffprobe"),
            allowed_roots: Vec::new(),
        }
    }
}

impl McpServerConfig {
    /// Build configuration from environment variables (`NLE_MCP_FFPROBE`, `NLE_MCP_ALLOWED_ROOT`).
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(bin) = std::env::var_os("NLE_MCP_FFPROBE")
            && !bin.is_empty()
        {
            cfg.ffprobe_bin = PathBuf::from(bin);
        }
        if let Some(roots) = std::env::var_os("NLE_MCP_ALLOWED_ROOT") {
            for root in std::env::split_paths(&roots) {
                if !root.as_os_str().is_empty() {
                    cfg.allowed_roots.push(root);
                }
            }
        }
        cfg
    }

    fn validate_path(&self, raw: &Path, is_write: bool) -> Result<PathBuf, String> {
        if self.allowed_roots.is_empty() {
            return Ok(raw.to_path_buf());
        }
        let canon_roots: Vec<PathBuf> = self
            .allowed_roots
            .iter()
            .filter_map(|r| std::fs::canonicalize(r).ok())
            .collect();
        if canon_roots.is_empty() {
            return Err("No valid --allowed-root directories exist on disk".into());
        }

        let resolved = resolve_path_for_containment(raw, is_write)?;
        if canon_roots.iter().any(|root| resolved.starts_with(root)) {
            Ok(resolved)
        } else {
            Err(format!(
                "Path '{}' is outside the configured allowed root directories",
                raw.display()
            ))
        }
    }
}

fn resolve_path_for_containment(raw: &Path, is_write: bool) -> Result<PathBuf, String> {
    // Check `symlink_metadata` first so dangling symlinks are never misclassified as
    // non-existent plain files/directories when `is_write == true`.
    match std::fs::symlink_metadata(raw) {
        Ok(meta) => {
            if meta.file_type().is_symlink() && !raw.exists() {
                return Err(format!(
                    "Dangling symlink is not allowed: '{}'",
                    raw.display()
                ));
            }
            return std::fs::canonicalize(raw)
                .map_err(|e| format!("Failed to resolve path '{}': {e}", raw.display()));
        }
        Err(_) if !is_write => {
            return Err(format!("Path does not exist: '{}'", raw.display()));
        }
        Err(_) => {}
    }

    let abs = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("Failed to resolve current directory: {e}"))?
            .join(raw)
    };

    let mut existing = abs.as_path();
    let mut tail_components = Vec::new();
    loop {
        match std::fs::symlink_metadata(existing) {
            Ok(meta) => {
                if meta.file_type().is_symlink() && !existing.exists() {
                    return Err(format!(
                        "Dangling symlink in path is not allowed: '{}'",
                        raw.display()
                    ));
                }
                break;
            }
            Err(_) => {
                let Some(name) = existing.file_name() else {
                    return Err(format!(
                        "Cannot resolve parent directory for '{}'",
                        raw.display()
                    ));
                };
                tail_components.push(name.to_os_string());
                let Some(parent) = existing.parent() else {
                    return Err(format!(
                        "Cannot resolve parent directory for '{}'",
                        raw.display()
                    ));
                };
                existing = parent;
            }
        }
    }

    let mut resolved = std::fs::canonicalize(existing)
        .map_err(|e| format!("Failed to resolve '{}': {e}", existing.display()))?;
    for comp in tail_components.into_iter().rev() {
        if comp == ".." {
            return Err(format!(
                "Parent directory traversal ('..') is not allowed in '{}'",
                raw.display()
            ));
        }
        resolved.push(comp);
        if let Ok(meta) = std::fs::symlink_metadata(&resolved)
            && meta.file_type().is_symlink()
        {
            if !resolved.exists() {
                return Err(format!(
                    "Dangling symlink in path is not allowed: '{}'",
                    raw.display()
                ));
            }
            resolved = std::fs::canonicalize(&resolved)
                .map_err(|e| format!("Failed to resolve '{}': {e}", raw.display()))?;
        }
    }
    Ok(resolved)
}

fn validate_nested_path(
    config: &McpServerConfig,
    root: &Path,
    raw: &str,
    field: &str,
) -> Result<(), String> {
    if config.allowed_roots.is_empty() || raw.trim().is_empty() {
        return Ok(());
    }
    let p = Path::new(raw);
    let candidate = if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    };
    // `is_write = true` enforces root containment both for existing files (via canonicalize)
    // and non-existent paths (blocking `..`, dangling symlinks, and outside roots) without
    // turning missing-media compiler diagnostics into transport errors.
    config
        .validate_path(&candidate, true)
        .map(|_| ())
        .map_err(|e| format!("Embedded path in '{field}' rejected: {e}"))
}

fn validate_sequence_spec_paths(
    seq: &nle_draft::SequenceSpec,
    root: &Path,
    config: &McpServerConfig,
    prefix: &str,
) -> Result<(), String> {
    if config.allowed_roots.is_empty() {
        return Ok(());
    }
    for (i, item) in seq.spine.iter().enumerate() {
        if let nle_draft::SpineItem::Clip(sc) = item
            && let Some(m) = sc.media.as_deref()
        {
            validate_nested_path(config, root, m, &format!("{prefix}.spine[{i}].media"))?;
        }
    }
    for (ti, tr) in seq.video_tracks.iter().enumerate() {
        for (ci, c) in tr.clips.iter().enumerate() {
            if let Some(m) = c.media.as_deref() {
                validate_nested_path(
                    config,
                    root,
                    m,
                    &format!("{prefix}.video_tracks[{ti}].clips[{ci}].media"),
                )?;
            }
        }
    }
    for (ti, tr) in seq.audio_tracks.iter().enumerate() {
        for (ci, c) in tr.clips.iter().enumerate() {
            if let Some(m) = c.media.as_deref() {
                validate_nested_path(
                    config,
                    root,
                    m,
                    &format!("{prefix}.audio_tracks[{ti}].clips[{ci}].media"),
                )?;
            }
        }
    }
    Ok(())
}

fn validate_multicam_spec_paths(
    mc: &nle_draft::MulticamSpec,
    root: &Path,
    config: &McpServerConfig,
    prefix: &str,
) -> Result<(), String> {
    if config.allowed_roots.is_empty() {
        return Ok(());
    }
    if let Some(tr) = mc.transcript.as_deref() {
        validate_nested_path(config, root, tr, &format!("{prefix}.transcript"))?;
    }
    for (ai, ang) in mc.angles.iter().enumerate() {
        if let Some(m) = ang.media.as_deref() {
            validate_nested_path(config, root, m, &format!("{prefix}.angles[{ai}].media"))?;
        }
        for (ci, clip) in ang.clips.iter().enumerate() {
            validate_nested_path(
                config,
                root,
                &clip.media,
                &format!("{prefix}.angles[{ai}].clips[{ci}].media"),
            )?;
        }
    }
    Ok(())
}

fn validate_draft_spec_paths(
    spec: &DraftSpec,
    root: &Path,
    config: &McpServerConfig,
) -> Result<(), String> {
    if config.allowed_roots.is_empty() {
        return Ok(());
    }
    for (i, ann) in spec.media_annotations.iter().enumerate() {
        validate_nested_path(
            config,
            root,
            &ann.media,
            &format!("media_annotations[{i}].media"),
        )?;
        if let Some(tr) = ann.transcript.as_deref() {
            validate_nested_path(
                config,
                root,
                tr,
                &format!("media_annotations[{i}].transcript"),
            )?;
        }
        if let Some(px) = ann.proxy.as_deref() {
            validate_nested_path(
                config,
                root,
                px,
                &format!("media_annotations[{i}].proxy"),
            )?;
        }
    }
    for (i, mc) in spec.multicams.iter().enumerate() {
        validate_multicam_spec_paths(mc, root, config, &format!("multicams[{i}]"))?;
    }
    for (i, cp) in spec.compounds.iter().enumerate() {
        validate_sequence_spec_paths(cp, root, config, &format!("compounds[{i}]"))?;
    }
    for (i, seq) in spec.sequences.iter().enumerate() {
        validate_sequence_spec_paths(seq, root, config, &format!("sequences[{i}]"))?;
    }
    Ok(())
}

fn validate_manifest_paths(
    manifest: &MediaManifest,
    root: &Path,
    config: &McpServerConfig,
) -> Result<(), String> {
    if config.allowed_roots.is_empty() {
        return Ok(());
    }
    for (i, a) in manifest.assets.iter().enumerate() {
        validate_nested_path(config, root, &a.path, &format!("manifest.assets[{i}].path"))?;
        if let Some(abs) = a.absolute_path.as_deref() {
            validate_nested_path(
                config,
                root,
                abs,
                &format!("manifest.assets[{i}].absolute_path"),
            )?;
        }
        if let Some(tr) = a.transcript.as_deref() {
            validate_nested_path(
                config,
                root,
                tr,
                &format!("manifest.assets[{i}].transcript"),
            )?;
        }
    }
    for (i, tr) in manifest.unpaired_transcripts.iter().enumerate() {
        validate_nested_path(
            config,
            root,
            tr,
            &format!("manifest.unpaired_transcripts[{i}]"),
        )?;
    }
    Ok(())
}

fn validate_patch_spec_paths(
    patch: &PatchSpec,
    root: &Path,
    config: &McpServerConfig,
) -> Result<(), String> {
    if config.allowed_roots.is_empty() {
        return Ok(());
    }
    for (i, mc) in patch.add_multicams.iter().enumerate() {
        validate_multicam_spec_paths(mc, root, config, &format!("add_multicams[{i}]"))?;
    }
    for (i, cp) in patch.add_compounds.iter().enumerate() {
        validate_sequence_spec_paths(cp, root, config, &format!("add_compounds[{i}]"))?;
    }
    for (i, seq) in patch.append_sequences.iter().enumerate() {
        validate_sequence_spec_paths(seq, root, config, &format!("append_sequences[{i}]"))?;
    }
    for (pi, sp) in patch.sequence_patches.iter().enumerate() {
        for (ti, tr) in sp.add_video_tracks.iter().enumerate() {
            for (ci, c) in tr.clips.iter().enumerate() {
                if let Some(m) = c.media.as_deref() {
                    validate_nested_path(
                        config,
                        root,
                        m,
                        &format!("sequence_patches[{pi}].add_video_tracks[{ti}].clips[{ci}].media"),
                    )?;
                }
            }
        }
        for (ti, tr) in sp.add_audio_tracks.iter().enumerate() {
            for (ci, c) in tr.clips.iter().enumerate() {
                if let Some(m) = c.media.as_deref() {
                    validate_nested_path(
                        config,
                        root,
                        m,
                        &format!("sequence_patches[{pi}].add_audio_tracks[{ti}].clips[{ci}].media"),
                    )?;
                }
            }
        }
        for (si, sub) in sp.add_subtitles.iter().enumerate() {
            if let Some(tr) = sub.from_transcript.as_deref() {
                validate_nested_path(
                    config,
                    root,
                    tr,
                    &format!("sequence_patches[{pi}].add_subtitles[{si}].from_transcript"),
                )?;
            }
        }
    }
    Ok(())
}

/// Run the MCP server on process stdin/stdout until EOF using default config.
pub fn run_stdio() -> io::Result<()> {
    run_stdio_with_config(&McpServerConfig::from_env())
}

/// Run the MCP server on process stdin/stdout until EOF with explicit configuration.
pub fn run_stdio_with_config(config: &McpServerConfig) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    run_with_io_and_config(&mut reader, &mut writer, config)
}

/// Run the MCP server loop over arbitrary buffered reader/writer streams (ideal for tests).
pub fn run_with_io<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> io::Result<()> {
    run_with_io_and_config(reader, writer, &McpServerConfig::default())
}

/// Run the MCP server loop with explicit server configuration.
pub fn run_with_io_and_config<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    config: &McpServerConfig,
) -> io::Result<()> {
    while let Some((msg_bytes, was_framed)) = read_mcp_message(reader)? {
        let trimmed = msg_bytes.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32700,
                        "message": format!("Parse error: {e}")
                    }
                });
                write_mcp_message(writer, &err_resp, was_framed)?;
                continue;
            }
        };

        if let Some(resp) = handle_jsonrpc_message_with_config(&parsed, config) {
            write_mcp_message(writer, &resp, was_framed)?;
        }
    }

    Ok(())
}

/// Read a single UTF-8 line up to `max_bytes`, preventing unbounded memory growth on missing newlines.
fn read_line_bounded<R: BufRead>(
    reader: &mut R,
    buf: &mut String,
    max_bytes: usize,
) -> io::Result<usize> {
    buf.clear();
    let mut raw = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if raw.len().saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("MCP input line exceeded maximum size of {max_bytes} bytes"),
                ));
            }
            raw.extend_from_slice(&available[..take]);
            reader.consume(take);
            break;
        } else {
            let take = available.len();
            if raw.len().saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("MCP input line exceeded maximum size of {max_bytes} bytes"),
                ));
            }
            raw.extend_from_slice(available);
            reader.consume(take);
        }
    }
    let text = String::from_utf8(raw)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("Invalid UTF-8: {e}")))?;
    let len = text.len();
    *buf = text;
    Ok(len)
}

/// Reads either a newline-delimited JSON-RPC message (MCP stdio standard) or a
/// `Content-Length: N` framed message (LSP-compatible fallback).
fn read_mcp_message<R: BufRead>(reader: &mut R) -> io::Result<Option<(String, bool)>> {
    let mut first_line = String::new();
    loop {
        let n = read_line_bounded(reader, &mut first_line, MAX_MCP_MESSAGE_BYTES)?;
        if n == 0 {
            return Ok(None);
        }
        if !first_line.trim().is_empty() {
            break;
        }
    }

    let trimmed = first_line.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return Ok(Some((first_line, false)));
    }

    // Only enter Content-Length framing header loop if the first line looks like an ASCII header
    // (e.g. `Content-Length: 123` or `Content-Type: ...`); otherwise return immediately so
    // malformed non-JSON lines produce a JSON-RPC Parse error instead of blocking.
    let mut content_length: Option<usize> = parse_content_length_header(trimmed);
    if content_length.is_none() && !looks_like_mcp_header(trimmed) {
        return Ok(Some((first_line, false)));
    }
    let mut hdr_line = String::new();
    let mut header_count = 1usize;
    loop {
        let n = read_line_bounded(reader, &mut hdr_line, MAX_MCP_HEADER_LINE_BYTES)?;
        if n == 0 {
            return Ok(None);
        }
        let t = hdr_line.trim();
        if t.is_empty() {
            break;
        }
        // If an NDJSON JSON-RPC message arrives while reading headers without a blank
        // separator, abort header mode and return it directly instead of swallowing it.
        if t.starts_with('{') || t.starts_with('[') {
            return Ok(Some((hdr_line, false)));
        }
        header_count += 1;
        if header_count > MAX_MCP_HEADERS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("MCP header count exceeded maximum of {MAX_MCP_HEADERS}"),
            ));
        }
        if let Some(cl) = parse_content_length_header(t) {
            if let Some(prev) = content_length {
                if prev != cl {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Conflicting Content-Length headers ({prev} vs {cl})"),
                    ));
                }
            } else {
                content_length = Some(cl);
            }
        }
    }

    let Some(len) = content_length else {
        return Ok(Some((first_line, false)));
    };
    if len > MAX_MCP_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "MCP Content-Length ({len} bytes) exceeds maximum allowed size of {MAX_MCP_MESSAGE_BYTES} bytes"
            ),
        ));
    }
    let mut buf = Vec::with_capacity(len.min(64 * 1024));
    reader.by_ref().take(len as u64).read_to_end(&mut buf)?;
    if buf.len() != len {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!(
                "Truncated MCP message body: expected {len} bytes, got {}",
                buf.len()
            ),
        ));
    }
    let text = String::from_utf8(buf)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("Invalid UTF-8: {e}")))?;
    Ok(Some((text, true)))
}

fn parse_content_length_header(line: &str) -> Option<usize> {
    let (k, v) = line.split_once(':')?;
    if k.trim().eq_ignore_ascii_case("content-length") {
        v.trim().parse::<usize>().ok()
    } else {
        None
    }
}

fn looks_like_mcp_header(line: &str) -> bool {
    let Some((k, _)) = line.split_once(':') else {
        return false;
    };
    let key = k.trim();
    key.eq_ignore_ascii_case("content-length") || key.eq_ignore_ascii_case("content-type")
}

fn write_mcp_message<W: Write>(
    writer: &mut W,
    value: &Value,
    content_length_framing: bool,
) -> io::Result<()> {
    let body = serde_json::to_string(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    if content_length_framing {
        write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    } else {
        writeln!(writer, "{body}")?;
    }
    writer.flush()
}

/// Handle a single JSON-RPC 2.0 request/notification. Returns `None` for notifications.
pub fn handle_jsonrpc_message(msg: &Value) -> Option<Value> {
    handle_jsonrpc_message_with_config(msg, &McpServerConfig::default())
}

/// Handle a single JSON-RPC 2.0 request/notification with explicit server configuration.
pub fn handle_jsonrpc_message_with_config(msg: &Value, config: &McpServerConfig) -> Option<Value> {
    if !msg.is_object() {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "Invalid Request: expected JSON object",
        ));
    }
    let id = msg.get("id").cloned();
    if msg.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        let valid_id = id
            .filter(|v| v.is_string() || v.is_number())
            .unwrap_or(Value::Null);
        return Some(jsonrpc_error(
            valid_id,
            -32600,
            "Invalid Request: 'jsonrpc' must be '2.0'",
        ));
    }
    if let Some(ref id_v) = id
        && !id_v.is_string()
        && !id_v.is_number()
    {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "Invalid Request: 'id' must be a string or number",
        ));
    }
    let method = msg.get("method").and_then(|m| m.as_str());

    let Some(method_name) = method else {
        return Some(jsonrpc_error(
            id.unwrap_or(Value::Null),
            -32600,
            "Invalid Request: missing 'method'",
        ));
    };

    // Notifications (valid `method`, no `id`) never get a response per JSON-RPC 2.0
    let id_val = id?;

    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    match method_name {
        "initialize" => {
            let client_ver = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            let negotiated = match client_ver {
                "2024-11-05" | "2025-03-26" | "2025-06-18" => client_ver,
                _ => DEFAULT_PROTOCOL_VERSION,
            };
            Some(jsonrpc_ok(
                id_val,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": {
                            "listChanged": false
                        }
                    },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": SERVER_VERSION
                    },
                    "instructions": "Tools for scanning raw footage folders (with transcript pairing and timecode multicam sync detection), generating/validating/assembling DraftSpec rough cuts into native NLE projects (.drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject/.nleprojz), inspecting clip-by-clip timelines, and converting between NLE formats."
                }),
            ))
        }
        "ping" => Some(jsonrpc_ok(id_val, json!({}))),
        "tools/list" => Some(jsonrpc_ok(id_val, json!({ "tools": list_tools() }))),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
                return Some(jsonrpc_error(
                    id_val,
                    -32602,
                    "Invalid params: missing tool 'name'",
                ));
            };
            let args = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(v) if v.is_object() => v.clone(),
                Some(_) => {
                    return Some(jsonrpc_error(
                        id_val,
                        -32602,
                        "Invalid params: 'arguments' must be a JSON object",
                    ));
                }
            };

            let dispatch_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if config.allowed_roots.is_empty() {
                    dispatch_tool_call(name, &args, config)
                } else {
                    let canon_roots: Vec<PathBuf> = config
                        .allowed_roots
                        .iter()
                        .filter_map(|r| std::fs::canonicalize(r).ok())
                        .collect();
                    nle_core::with_local_media_probe_roots(canon_roots, || {
                        dispatch_tool_call(name, &args, config)
                    })
                }
            }))
            .unwrap_or_else(|payload| {
                let msg = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_string());
                Err(ToolDispatchError::Execution(format!(
                    "Internal panic in tool '{name}': {msg}"
                )))
            });

            match dispatch_result {
                Ok(result_value) => {
                    let text = serde_json::to_string_pretty(&result_value)
                        .unwrap_or_else(|_| result_value.to_string());
                    Some(jsonrpc_ok(
                        id_val,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }),
                    ))
                }
                Err(ToolDispatchError::UnknownTool(unknown)) => Some(jsonrpc_error(
                    id_val,
                    -32602,
                    &format!("Unknown tool '{unknown}'"),
                )),
                Err(ToolDispatchError::Execution(err_msg)) => Some(jsonrpc_ok(
                    id_val,
                    json!({
                        "content": [{ "type": "text", "text": err_msg }],
                        "isError": true
                    }),
                )),
            }
        }
        "resources/list" => Some(jsonrpc_ok(id_val, json!({ "resources": [] }))),
        "prompts/list" => Some(jsonrpc_ok(id_val, json!({ "prompts": [] }))),
        other => Some(jsonrpc_error(
            id_val,
            -32601,
            &format!("Method not found: '{other}'"),
        )),
    }
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

enum ToolDispatchError {
    UnknownTool(String),
    Execution(String),
}

/// Return MCP `tools/list` metadata for all supported tools.
pub fn list_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "scan_media_folder",
            "description": "Scan a media folder, probe video/audio/image metadata (using ffprobe or pure-Rust native fallback), auto-pair sidecar .srt / Whisper .json transcripts, and detect overlapping embedded-timecode multicam sync groups.",
            "inputSchema": {
                "type": "object",
                "required": ["dir"],
                "properties": {
                    "dir": { "type": "string", "description": "Directory containing raw footage and optional transcripts." },
                    "output_path": { "type": "string", "description": "Optional path to write the MediaManifest JSON file on disk." },
                    "recursive": { "type": "boolean", "default": true },
                    "include_hidden": { "type": "boolean", "default": false },
                    "extensions": { "type": "array", "items": { "type": "string" }, "description": "Optional file extension filter (e.g. ['mov', 'mp4', 'wav'])." },
                    "prober": { "type": "string", "enum": ["auto", "ffprobe", "native"], "default": "auto" },
                    "threads": { "type": "integer", "minimum": 1, "maximum": 32, "default": 8 }
                }
            }
        }),
        json!({
            "name": "init_draft",
            "description": "Generate a starter stringout/selects DraftSpec JSON from a media folder or pre-scanned MediaManifest, auto-wiring overlapping timecode sync groups into multicams and enabling auto-subtitles when transcripts are paired.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dir": { "type": "string", "description": "Media folder to scan (optional if manifest_path is provided)." },
                    "manifest_path": { "type": "string", "description": "Optional pre-scanned MediaManifest JSON path." },
                    "output_path": { "type": "string", "description": "Optional path to write the generated DraftSpec JSON." },
                    "project_name": { "type": "string" },
                    "sequence_name": { "type": "string", "default": "01_Stringout" },
                    "start_tc": { "type": "string", "default": "01:00:00:00" },
                    "sort": { "type": "string", "enum": ["path", "timecode"], "default": "path" },
                    "group_multicams": { "type": "boolean", "default": true },
                    "include_stills": { "type": "boolean", "default": false },
                    "include_audio": { "type": "boolean", "default": false },
                    "include_subtitles": { "type": "boolean", "default": true },
                    "prober": { "type": "string", "enum": ["auto", "ffprobe", "native"], "default": "auto" }
                }
            }
        }),
        json!({
            "name": "validate_draft",
            "description": "Compile and validate a DraftSpec (inline JSON object or path on disk) against media metadata without writing an output NLE project. Returns structured diagnostics, resolved anchors, and sequence summaries.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "spec": { "type": "object", "description": "Inline DraftSpec JSON object (mutually exclusive with spec_path)." },
                    "spec_path": { "type": "string", "description": "Path to a DraftSpec JSON file on disk." },
                    "manifest_path": { "type": "string", "description": "Optional pre-scanned MediaManifest JSON path." },
                    "media_root": { "type": "string", "description": "Override media_root folder." },
                    "project_name": { "type": "string" },
                    "clamp": { "type": "boolean", "default": false },
                    "strict": { "type": "boolean", "default": false },
                    "prober": { "type": "string", "enum": ["auto", "ffprobe", "native"], "default": "auto" }
                }
            }
        }),
        json!({
            "name": "assemble_draft",
            "description": "Compile a DraftSpec (inline JSON object or path) and export a native NLE project (.drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, or .nleprojz).",
            "inputSchema": {
                "type": "object",
                "required": ["output_path"],
                "properties": {
                    "spec": { "type": "object", "description": "Inline DraftSpec JSON object (mutually exclusive with spec_path)." },
                    "spec_path": { "type": "string", "description": "Path to a DraftSpec JSON file on disk." },
                    "output_path": { "type": "string", "description": "Destination project path with target extension (.drp, .prproj, .fcpxml, .nleproject, etc.)." },
                    "manifest_path": { "type": "string", "description": "Optional pre-scanned MediaManifest JSON path." },
                    "media_root": { "type": "string", "description": "Override media_root folder." },
                    "project_name": { "type": "string" },
                    "clamp": { "type": "boolean", "default": false },
                    "strict": { "type": "boolean", "default": false },
                    "flatten_nested": { "type": "boolean", "default": false },
                    "include_bins": { "type": "boolean", "default": true },
                    "include_unused_media": { "type": "boolean", "default": true },
                    "include_markers": { "type": "boolean", "default": true },
                    "include_clip_colors": { "type": "boolean", "default": true },
                    "premiere_version": { "type": "string", "description": "Optional target Premiere Pro release when output_path is .prproj (e.g. '2026', '2025', '2024', '2023', 'CS6', or 'v43')." },
                    "prober": { "type": "string", "enum": ["auto", "ffprobe", "native"], "default": "auto" }
                }
            }
        }),
        json!({
            "name": "inspect_project",
            "description": "Inspect any NLE project (.drp, .prproj, .fcpxml, .fcpbundle, Avid .avp/.avb, CapCut draft folder/draft_info.json, .kdenlive, .fcproj, .osp, .mlt, .otio/.otioz, .xml, .edl, .aaf, .nleproject/.nleprojz). Pass timeline=true to include full clip-by-clip timeline structure (tracks, clips, multicam angles, transitions, titles, subtitles, markers).",
            "inputSchema": {
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "description": "Path to the NLE project file or bundle." },
                    "target": { "type": "string", "description": "Optional target format for effect mapping analysis (e.g. 'drp', 'prproj', 'fcpxml')." },
                    "sequences": { "type": "array", "items": { "type": "string" }, "description": "Optional sequence IDs or exact names to filter effect and timeline inspection." },
                    "timeline": { "type": "boolean", "default": false, "description": "Include clip-by-clip timeline structure for each selected sequence." }
                }
            }
        }),
        json!({
            "name": "convert_project",
            "description": "Convert an NLE project directly between any supported formats (.prproj, .drp, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, .nleprojz).",
            "inputSchema": {
                "type": "object",
                "required": ["input_path", "output_path"],
                "properties": {
                    "input_path": { "type": "string" },
                    "output_path": { "type": "string" },
                    "overwrite": { "type": "boolean", "default": false, "description": "Allow replacing an existing file at output_path (never overwrites input_path in place)." },
                    "sequences": { "type": "array", "items": { "type": "string" } },
                    "project_name": { "type": "string" },
                    "relink": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["from", "to"],
                            "properties": {
                                "from": { "type": "string" },
                                "to": { "type": "string" },
                                "target": {
                                    "type": "string",
                                    "enum": ["all", "hires", "proxy"],
                                    "default": "all",
                                    "description": "Which media paths to rewrite: 'all' (both HiRes and proxies), 'hires' (HiRes only), or 'proxy' (proxies only)."
                                }
                            }
                        },
                        "description": "Optional path prefix relink rules."
                    },
                    "effect_policy": { "type": "string", "enum": ["recommended", "markers", "skip"], "default": "recommended" },
                    "flatten_nested": { "type": "boolean", "default": false },
                    "include_bins": { "type": "boolean", "default": true },
                    "include_unused_media": { "type": "boolean", "default": true },
                    "include_markers": { "type": "boolean", "default": true },
                    "include_clip_colors": { "type": "boolean", "default": true },
                    "include_grades": { "type": "boolean", "default": true },
                    "inject_fx_markers": { "type": "boolean", "default": true },
                    "premiere_version": { "type": "string", "description": "Optional target Premiere Pro release when output_path is .prproj (e.g. '2026', '2025', '2024', '2023', 'CS6', or 'v43')." }
                }
            }
        }),
        json!({
            "name": "downgrade_premiere_project",
            "description": "Losslessly downgrade an Adobe Premiere Pro project (.prproj), .prodset, or Production folder to an older Premiere Pro version (CS4 through 2026), preserving 100% of native project XML and automatically reconstructing Premiere 2026 sparse parameter bounds for Premiere 2025 and older. Pass dry_run=true to preview what features may be lost, degraded, or auto-handled without writing any files.",
            "inputSchema": {
                "type": "object",
                "required": ["input_path"],
                "properties": {
                    "input_path": { "type": "string", "description": "Path to a .prproj file, .prodset file, or Premiere Pro Production folder." },
                    "output_path": { "type": "string", "description": "Optional output file or Production folder path (defaults to a non-colliding sibling next to input_path)." },
                    "target_version": { "type": "string", "description": "Target Premiere Pro release (e.g. '2025', '2024', '2023', 'CC2019', 'CS6', or 'v43'). Omit to target the release immediately below the source." },
                    "dry_run": { "type": "boolean", "default": false, "description": "Preview downgrade compatibility (features that may be lost, degraded, or auto-reconstructed) without writing any files." },
                    "overwrite": { "type": "boolean", "default": false, "description": "Allow overwriting an existing file at output_path (never overwrites input_path in place)." }
                }
            }
        }),
        json!({
            "name": "patch_project",
            "description": "Non-destructively apply declarative edits (add markers, insert B-roll/audio tracks, add/re-time subtitles, append a selects sequence) onto an existing .nleproject, .drp, .prproj, or .fcpxml while preserving all existing color grades, curves, Power Windows / tracked masks, effects, and audio buses.",
            "inputSchema": {
                "type": "object",
                "required": ["input_path"],
                "properties": {
                    "input_path": { "type": "string", "description": "Existing input project path (.nleproject, .nleprojz, .drp, .prproj, .fcpxml, etc.)." },
                    "output_path": { "type": "string", "description": "Destination project path. Required unless validate_only=true." },
                    "patch": { "type": "object", "description": "Inline PatchSpec JSON object (mutually exclusive with patch_path)." },
                    "patch_path": { "type": "string", "description": "Path to a PatchSpec JSON file on disk." },
                    "manifest_path": { "type": "string", "description": "Optional MediaManifest JSON path for newly added media." },
                    "media_root": { "type": "string", "description": "Optional base folder for newly added media/transcripts." },
                    "clamp": { "type": "boolean", "default": false },
                    "strict": { "type": "boolean", "default": false },
                    "validate_only": { "type": "boolean", "default": false },
                    "in_place": { "type": "boolean", "default": false, "description": "Allow overwriting input_path in place (off by default to protect source projects)." },
                    "prober": { "type": "string", "enum": ["auto", "ffprobe", "native"], "default": "auto" }
                }
            }
        }),
        json!({
            "name": "get_schema",
            "description": "Return the JSON Schema (Draft 2020-12) for DraftSpec ('draft'), MediaManifest ('manifest'), Universal NLE Project ('nleproject'), or PatchSpec ('patch').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["draft", "manifest", "nleproject", "patch"], "default": "draft" }
                }
            }
        }),
    ]
}

fn reject_untrusted_ffprobe_arg(args: &Value) -> Result<(), String> {
    if args.get("ffprobe").is_some_and(|v| !v.is_null()) {
        return Err(
            "The 'ffprobe' tool parameter is disabled for security; configure via --ffprobe or NLE_MCP_FFPROBE"
                .into(),
        );
    }
    Ok(())
}

fn dispatch_tool_call(
    name: &str,
    args: &Value,
    config: &McpServerConfig,
) -> Result<Value, ToolDispatchError> {
    match name {
        "scan_media_folder" => {
            tool_scan_media_folder(args, config).map_err(ToolDispatchError::Execution)
        }
        "init_draft" => tool_init_draft(args, config).map_err(ToolDispatchError::Execution),
        "validate_draft" => tool_validate_draft(args, config).map_err(ToolDispatchError::Execution),
        "assemble_draft" => tool_assemble_draft(args, config).map_err(ToolDispatchError::Execution),
        "inspect_project" => {
            tool_inspect_project(args, config).map_err(ToolDispatchError::Execution)
        }
        "convert_project" => {
            tool_convert_project(args, config).map_err(ToolDispatchError::Execution)
        }
        "downgrade_premiere_project" => {
            tool_downgrade_premiere_project(args, config).map_err(ToolDispatchError::Execution)
        }
        "patch_project" => tool_patch_project(args, config).map_err(ToolDispatchError::Execution),
        "get_schema" => tool_get_schema(args).map_err(ToolDispatchError::Execution),
        other => Err(ToolDispatchError::UnknownTool(other.to_string())),
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("'{key}' must be a string")),
    }
}

fn string_array_arg(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                let s = item
                    .as_str()
                    .ok_or_else(|| format!("'{key}[{idx}]' must be a string"))?;
                out.push(s.to_string());
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("'{key}' must be an array of strings")),
    }
}

fn u64_arg(args: &Value, key: &str) -> Result<Option<u64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("'{key}' must be a non-negative integer")),
        Some(_) => Err(format!("'{key}' must be a non-negative integer")),
    }
}

fn version_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(Value::Number(n)) => n
            .as_u64()
            .map(|v| Some(v.to_string()))
            .ok_or_else(|| format!("'{key}' must be a version string or positive integer")),
        Some(_) => Err(format!("'{key}' must be a version string or positive integer")),
    }
}

fn bool_arg(args: &Value, key: &str, default: bool) -> Result<bool, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("'{key}' must be a boolean")),
    }
}

fn parse_prober_mode(raw: Option<&str>) -> Result<ProberMode, String> {
    match raw.unwrap_or("auto").to_ascii_lowercase().as_str() {
        "auto" => Ok(ProberMode::Auto),
        "ffprobe" => Ok(ProberMode::Ffprobe),
        "native" => Ok(ProberMode::Native),
        other => Err(format!(
            "Invalid prober '{other}'; expected 'auto', 'ffprobe', or 'native'"
        )),
    }
}

pub fn load_any_project(path: &Path) -> Result<Project, String> {
    nle_pipeline::load_project(path)
}

pub fn write_any_project(
    project: &Project,
    target_fmt: NleFormat,
    output: &Path,
    options: &ConversionOptions,
) -> Result<ConversionReport, String> {
    nle_pipeline::write_project(project, target_fmt, output, options)
}

fn read_json_file_bounded(path: &Path, label: &str) -> Result<String, String> {
    let mut f = std::fs::File::open(path)
        .map_err(|e| format!("Failed to read {label} '{}': {e}", path.display()))?;
    nle_core::read_to_string_bounded(&mut f, MAX_MCP_MESSAGE_BYTES, label)
        .map_err(|e| format!("Failed to read {label} '{}': {e}", path.display()))
}

fn load_draft_spec_and_manifest(
    args: &Value,
    config: &McpServerConfig,
) -> Result<(DraftSpec, String, MediaManifest, PathBuf), String> {
    reject_untrusted_ffprobe_arg(args)?;
    let has_inline_spec = args.get("spec").is_some_and(|v| !v.is_null());
    let spec_path_arg = str_arg(args, "spec_path")?;
    if has_inline_spec && spec_path_arg.is_some() {
        return Err("Provide only one of 'spec' or 'spec_path', not both".into());
    }
    let (draft_spec, spec_text, spec_parent): (DraftSpec, String, Option<PathBuf>) =
        if let Some(inline) = args.get("spec").filter(|v| !v.is_null()) {
            let text = serde_json::to_string_pretty(inline).map_err(|e| e.to_string())?;
            let parsed: DraftSpec =
                serde_json::from_value(inline.clone()).map_err(|e| format!("Invalid DraftSpec: {e}"))?;
            (parsed, text, None)
        } else if let Some(sp) = spec_path_arg {
            let p = config.validate_path(Path::new(sp), false)?;
            let text = read_json_file_bounded(&p, "spec_path")?;
            let parsed: DraftSpec =
                serde_json::from_str(&text).map_err(|e| format!("Invalid DraftSpec JSON: {e}"))?;
            let parent = p
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .map(Path::to_path_buf);
            (parsed, text, parent)
        } else {
            return Err("Provide either 'spec' (inline DraftSpec object) or 'spec_path'".into());
        };

    let media_root_override = match str_arg(args, "media_root")? {
        Some(r) if !r.trim().is_empty() => Some(config.validate_path(Path::new(r), false)?),
        _ => None,
    };
    let prober_mode = parse_prober_mode(str_arg(args, "prober")?)?;
    let ffprobe_bin = config.ffprobe_bin.clone();

    let (manifest, resolved_root) = if let Some(mf_path) = str_arg(args, "manifest_path")? {
        let mf_p = config.validate_path(Path::new(mf_path), false)?;
        let text = read_json_file_bounded(&mf_p, "manifest_path")?;
        let mf: MediaManifest =
            serde_json::from_str(&text).map_err(|e| format!("Invalid MediaManifest JSON: {e}"))?;
        let root = media_root_override
            .or_else(|| {
                draft_spec
                    .media_root
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
            })
            .or_else(|| (!mf.media_root.trim().is_empty()).then(|| PathBuf::from(&mf.media_root)))
            .unwrap_or_else(|| PathBuf::from("."));
        let root = config.validate_path(&root, false)?;
        validate_manifest_paths(&mf, &root, config)?;
        (mf, root)
    } else {
        let root = media_root_override
            .or_else(|| {
                draft_spec
                    .media_root
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
            })
            .or(spec_parent)
            .unwrap_or_else(|| PathBuf::from("."));
        let root = config.validate_path(&root, false)?;
        let prober = FallbackProber::new(ffprobe_bin, prober_mode).map_err(|e| e.to_string())?;
        let mf = scan_media_folder(&root, &prober, &ScanOptions::default())
            .map_err(|e| e.to_string())?;
        (mf, root)
    };

    validate_draft_spec_paths(&draft_spec, &resolved_root, config)?;

    Ok((draft_spec, spec_text, manifest, resolved_root))
}

fn tool_scan_media_folder(args: &Value, config: &McpServerConfig) -> Result<Value, String> {
    reject_untrusted_ffprobe_arg(args)?;
    let dir = str_arg(args, "dir")?.ok_or("Missing required argument 'dir'")?;
    let dir_path = config.validate_path(Path::new(dir), false)?;
    let prober_mode = parse_prober_mode(str_arg(args, "prober")?)?;
    let prober =
        FallbackProber::new(config.ffprobe_bin.clone(), prober_mode).map_err(|e| e.to_string())?;

    let extensions = string_array_arg(args, "extensions")?.map(|arr| {
        arr.into_iter()
            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect::<BTreeSet<String>>()
    });
    let threads = u64_arg(args, "threads")?
        .map(|n| (n.min(MAX_SCAN_THREADS as u64) as usize).clamp(1, MAX_SCAN_THREADS))
        .unwrap_or(8);
    let opts = ScanOptions {
        recursive: bool_arg(args, "recursive", true)?,
        include_hidden: bool_arg(args, "include_hidden", false)?,
        extensions,
        max_threads: threads,
    };

    let out_path = match str_arg(args, "output_path")? {
        Some(p) => Some(config.validate_path(Path::new(p), true)?),
        None => None,
    };

    let manifest = scan_media_folder(&dir_path, &prober, &opts).map_err(|e| e.to_string())?;
    if let Some(p) = out_path {
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let serialized = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
        nle_core::atomic_write_bytes(&p, serialized.as_bytes()).map_err(|e| e.to_string())?;
    }

    serde_json::to_value(manifest).map_err(|e| e.to_string())
}

fn tool_init_draft(args: &Value, config: &McpServerConfig) -> Result<Value, String> {
    reject_untrusted_ffprobe_arg(args)?;
    let out_path = match str_arg(args, "output_path")? {
        Some(p) => Some(config.validate_path(Path::new(p), true)?),
        None => None,
    };

    let manifest = if let Some(mf_path) = str_arg(args, "manifest_path")? {
        let mf_p = config.validate_path(Path::new(mf_path), false)?;
        let text = read_json_file_bounded(&mf_p, "manifest_path")?;
        let mut mf: MediaManifest =
            serde_json::from_str(&text).map_err(|e| format!("Invalid MediaManifest JSON: {e}"))?;
        let check_root = if let Some(dir) = str_arg(args, "dir")? {
            let p = config.validate_path(Path::new(dir), false)?;
            let canon = std::fs::canonicalize(&p).unwrap_or(p);
            mf.media_root = canon.to_string_lossy().into_owned();
            canon
        } else if !mf.media_root.is_empty() {
            config.validate_path(Path::new(&mf.media_root), false)?
        } else {
            mf_p.parent()
                .filter(|d| !d.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        };
        validate_manifest_paths(&mf, &check_root, config)?;
        mf
    } else {
        let dir = str_arg(args, "dir")?
            .ok_or("Provide either 'dir' (folder to scan) or 'manifest_path'")?;
        let dir_path = config.validate_path(Path::new(dir), false)?;
        let prober_mode = parse_prober_mode(str_arg(args, "prober")?)?;
        let prober = FallbackProber::new(config.ffprobe_bin.clone(), prober_mode)
            .map_err(|e| e.to_string())?;
        scan_media_folder(&dir_path, &prober, &ScanOptions::default())
            .map_err(|e| e.to_string())?
    };

    let sort = match str_arg(args, "sort")?.unwrap_or("path") {
        "path" => InitSortOrder::Path,
        "timecode" => InitSortOrder::Timecode,
        other => return Err(format!("Invalid sort '{other}'; expected 'path' or 'timecode'")),
    };

    let opts = InitDraftOptions {
        project_name: str_arg(args, "project_name")?.map(str::to_string),
        sequence_name: str_arg(args, "sequence_name")?
            .unwrap_or("01_Stringout")
            .to_string(),
        start_tc: str_arg(args, "start_tc")?
            .unwrap_or("01:00:00:00")
            .to_string(),
        sort,
        group_multicams: bool_arg(args, "group_multicams", true)?,
        include_stills: bool_arg(args, "include_stills", false)?,
        include_audio_only: bool_arg(args, "include_audio", false)?,
        include_subtitles: bool_arg(args, "include_subtitles", true)?,
        ..Default::default()
    };

    let draft_spec = init_draft_from_manifest(&manifest, &opts);
    if let Some(p) = out_path {
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let serialized = serde_json::to_string_pretty(&draft_spec).map_err(|e| e.to_string())?;
        nle_core::atomic_write_bytes(&p, serialized.as_bytes()).map_err(|e| e.to_string())?;
    }

    serde_json::to_value(draft_spec).map_err(|e| e.to_string())
}

fn tool_validate_draft(args: &Value, config: &McpServerConfig) -> Result<Value, String> {
    let (draft_spec, _, manifest, resolved_root) = load_draft_spec_and_manifest(args, config)?;
    let clamp = bool_arg(args, "clamp", false)?;
    let strict = bool_arg(args, "strict", false)?;
    let project_name = str_arg(args, "project_name")?;

    let compiled = compile_draft(
        &draft_spec,
        &manifest,
        &resolved_root,
        CompileOptions {
            clamp,
            strict,
            ..Default::default()
        },
        project_name,
    )
    .map_err(|e| e.to_string())?;

    let valid =
        compiled.report.error_count == 0 && (!strict || compiled.report.warning_count == 0);
    Ok(json!({
        "valid": valid,
        "draft_report": compiled.report
    }))
}

fn tool_assemble_draft(args: &Value, config: &McpServerConfig) -> Result<Value, String> {
    let out_str = str_arg(args, "output_path")?.ok_or("Missing required argument 'output_path'")?;
    let out_path = config.validate_path(Path::new(out_str), true)?;
    let out_ext = out_path.extension().and_then(|s| s.to_str()).unwrap_or("");
    let target_fmt = writable_format_from_ext(out_ext).ok_or_else(|| {
        format!(
            "Unsupported output extension '.{out_ext}'. Supported: .drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, .nleprojz"
        )
    })?;

    let (draft_spec, spec_text, manifest, resolved_root) =
        load_draft_spec_and_manifest(args, config)?;
    let clamp = bool_arg(args, "clamp", false)?;
    let strict = bool_arg(args, "strict", false)?;
    let project_name = str_arg(args, "project_name")?.map(str::to_string);

    let mut compiled = compile_draft(
        &draft_spec,
        &manifest,
        &resolved_root,
        CompileOptions {
            clamp,
            strict,
            ..Default::default()
        },
        project_name.as_deref(),
    )
    .map_err(|e| e.to_string())?;

    let valid =
        compiled.report.error_count == 0 && (!strict || compiled.report.warning_count == 0);
    if !valid {
        return Ok(json!({
            "valid": false,
            "draft_report": compiled.report
        }));
    }

    let mut pre_messages = Vec::new();
    if bool_arg(args, "flatten_nested", false)? {
        let flat = flatten_nested_and_multicam_clips(&mut compiled.project);
        pre_messages.extend(flat.messages);
    }

    let premiere_target_version = match version_arg(args, "premiere_version")? {
        Some(spec) => {
            if target_fmt != NleFormat::PremierePro {
                return Err(format!(
                    "'premiere_version' only applies when assembling to .prproj (output format is {})",
                    target_fmt.display_name()
                ));
            }
            Some(nle_pipeline::resolve_premiere_release(&spec)?)
        }
        None => None,
    };

    let options = ConversionOptions {
        target_format: target_fmt,
        project_name,
        selected_sequence_ids: Vec::new(),
        include_bins: bool_arg(args, "include_bins", true)?,
        include_unused_media: bool_arg(args, "include_unused_media", true)?
            && draft_spec.include_unused_media,
        include_markers: bool_arg(args, "include_markers", true)?,
        include_clip_colors: bool_arg(args, "include_clip_colors", true)?,
        include_lumetri_grades: true,
        inject_effect_review_markers: false,
        flatten_nested_and_multicam: false,
        relink_rules: Vec::new(),
        premiere_target_version,
        fcp_note_mapping: nle_core::FcpNoteMapping::Description,
    };

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let mut conv_report = if target_fmt == NleFormat::NleProject {
        let mut exts = BTreeMap::new();
        exts.insert(
            "aagedal.draft".to_string(),
            json!({
                "spec": draft_spec,
                "report": compiled.report,
            }),
        );
        let mut sidecars = Vec::new();
        if out_ext.eq_ignore_ascii_case("nleprojz") {
            sidecars.push(("sidecars/draft.json".to_string(), spec_text.into_bytes()));
            if let Ok(mf_bytes) = serde_json::to_vec_pretty(&manifest) {
                sidecars.push(("sidecars/manifest.json".to_string(), mf_bytes));
            }
        }
        nle_interchange::write_nleproject_with_extensions(
            &compiled.project,
            &out_path,
            &options,
            exts,
            &sidecars,
        )
        .map_err(|e| e.to_string())?
    } else {
        write_any_project(&compiled.project, target_fmt, &out_path, &options)?
    };

    pre_messages.append(&mut conv_report.messages);
    conv_report.messages = pre_messages;

    Ok(json!({
        "valid": true,
        "draft_report": compiled.report,
        "conversion_report": conv_report
    }))
}

fn tool_inspect_project(args: &Value, config: &McpServerConfig) -> Result<Value, String> {
    let path_str = str_arg(args, "path")?.ok_or("Missing required argument 'path'")?;
    let path = config.validate_path(Path::new(path_str), false)?;
    let project = load_any_project(&path)?;
    let inspection = if config.allowed_roots.is_empty() {
        ProjectInspection::from_project(&project)
    } else {
        ProjectInspection::from_project_with_exists_check(&project, |asset_path| {
            config.validate_path(asset_path, false).is_ok()
        })
    };

    let target_fmt = match str_arg(args, "target")? {
        Some(t) => writable_format_from_ext(t)
            .ok_or_else(|| format!("Unsupported target format '{t}'"))?,
        None => default_target_for_source(project.source_format),
    };

    let seq_selectors = string_array_arg(args, "sequences")?.unwrap_or_default();
    let selected_ids = resolve_selected_sequences(&project, &seq_selectors)?;
    let plan = analyze_project_effects(&project, &selected_ids, target_fmt);

    let mut payload = json!({
        "inspection": inspection,
        "suggested_relink_prefix": detect_common_media_prefix_from_inspection(&inspection),
        "effect_plan": plan
    });

    if bool_arg(args, "timeline", false)? {
        let timelines = TimelineInspection::from_project(&project, &selected_ids);
        payload["timelines"] = serde_json::to_value(timelines).map_err(|e| e.to_string())?;
    }

    Ok(payload)
}

fn tool_convert_project(args: &Value, config: &McpServerConfig) -> Result<Value, String> {
    let input_str = str_arg(args, "input_path")?.ok_or("Missing required argument 'input_path'")?;
    let output_str =
        str_arg(args, "output_path")?.ok_or("Missing required argument 'output_path'")?;
    let input_path = config.validate_path(Path::new(input_str), false)?;
    let output_path = config.validate_path(Path::new(output_str), true)?;
    if paths_refer_to_same_file(&input_path, &output_path) {
        return Err(format!(
            "Refusing to overwrite input project '{}' in place; specify a different 'output_path'",
            input_path.display()
        ));
    }
    if !bool_arg(args, "overwrite", false)? && output_path.exists() {
        return Err(format!(
            "Refusing to overwrite existing output '{}'; set overwrite=true to replace it or choose a different 'output_path'",
            output_path.display()
        ));
    }
    let out_ext = output_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let target_fmt = writable_format_from_ext(out_ext).ok_or_else(|| {
        format!(
            "Unsupported output extension '.{out_ext}'. Supported: .drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf, .nleproject, .nleprojz"
        )
    })?;

    let project = load_any_project(&input_path)?;

    let seq_selectors = string_array_arg(args, "sequences")?.unwrap_or_default();
    let selected_ids = resolve_selected_sequences(&project, &seq_selectors)?;

    let mut relink_rules = Vec::new();
    if let Some(relink_val) = args.get("relink").filter(|v| !v.is_null()) {
        let arr = relink_val
            .as_array()
            .ok_or("'relink' must be an array of {from, to, target?} objects")?;
        for item in arr {
            let from = item
                .get("from")
                .and_then(|v| v.as_str())
                .ok_or("Each relink entry requires 'from' string")?;
            if from.trim().is_empty() {
                return Err("Each relink entry 'from' prefix must not be empty".into());
            }
            let to = item
                .get("to")
                .and_then(|v| v.as_str())
                .ok_or("Each relink entry requires 'to' string")?;
            let target = match item.get("target") {
                None | Some(Value::Null) => nle_core::RelinkTarget::All,
                Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                    "all" | "both" => nle_core::RelinkTarget::All,
                    "hires" | "hi_res" | "hi-res" => nle_core::RelinkTarget::HiRes,
                    "proxy" | "proxies" => nle_core::RelinkTarget::Proxy,
                    other => {
                        return Err(format!(
                            "Invalid relink 'target' '{other}'; expected 'all', 'hires', or 'proxy'"
                        ));
                    }
                },
                Some(_) => {
                    return Err(
                        "Relink 'target' must be a string ('all', 'hires', or 'proxy')".into(),
                    );
                }
            };
            relink_rules.push(PathRelinkRule::with_target(from, to, target));
        }
    }

    let effect_policy =
        EffectPolicy::parse(str_arg(args, "effect_policy")?.unwrap_or("recommended"))?;
    let premiere_target_version = match version_arg(args, "premiere_version")? {
        Some(spec) => {
            if target_fmt != NleFormat::PremierePro {
                return Err(format!(
                    "'premiere_version' only applies when converting to .prproj (output format is {})",
                    target_fmt.display_name()
                ));
            }
            Some(nle_pipeline::resolve_premiere_release(&spec)?)
        }
        None => None,
    };

    let options = ConversionOptions {
        target_format: target_fmt,
        project_name: str_arg(args, "project_name")?.map(str::to_string),
        selected_sequence_ids: selected_ids,
        include_bins: bool_arg(args, "include_bins", true)?,
        include_unused_media: bool_arg(args, "include_unused_media", true)?,
        include_markers: bool_arg(args, "include_markers", true)?,
        include_clip_colors: bool_arg(args, "include_clip_colors", true)?,
        include_lumetri_grades: bool_arg(args, "include_grades", true)?,
        inject_effect_review_markers: bool_arg(args, "inject_fx_markers", true)?,
        flatten_nested_and_multicam: bool_arg(args, "flatten_nested", false)?,
        relink_rules,
        premiere_target_version,
        fcp_note_mapping: nle_core::FcpNoteMapping::Description,
    };

    let report = nle_pipeline::convert_project_owned(
        project,
        ConversionPipelineParams {
            output_path: &output_path,
            options,
            effect_policy,
            decision_overrides: None,
            pre_messages: Vec::new(),
            source_archive_path: Some(&input_path),
            extract_bundle_media: false,
        },
    )?;

    serde_json::to_value(report).map_err(|e| e.to_string())
}

fn tool_downgrade_premiere_project(
    args: &Value,
    config: &McpServerConfig,
) -> Result<Value, String> {
    let input_str = str_arg(args, "input_path")?.ok_or("Missing required argument 'input_path'")?;
    let input_path = config.validate_path(Path::new(input_str), false)?;
    let target_spec = match version_arg(args, "target_version")? {
        Some(spec) => Some(spec),
        None => version_arg(args, "to")?,
    };
    let target_version = match target_spec {
        Some(spec) => Some(nle_pipeline::resolve_premiere_release(&spec)?),
        None => None,
    };
    if bool_arg(args, "dry_run", false)? {
        let preview = nle_pipeline::preview_premiere_downgrade_path(&input_path, target_version)?;
        return serde_json::to_value(preview).map_err(|e| e.to_string());
    }
    let overwrite = bool_arg(args, "overwrite", false)?;

    let output_path = if let Some(out_str) = str_arg(args, "output_path")? {
        config.validate_path(Path::new(out_str), true)?
    } else {
        let info = nle_pipeline::inspect_premiere_version(&input_path)
            .map_err(|e| e.to_string())?;
        let effective = target_version.or(info.suggested_downgrade_version);
        let suggested = if input_path.is_dir() {
            nle_pipeline::default_downgraded_production_dir(&input_path, effective)
        } else if input_path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("prodset"))
        {
            nle_pipeline::default_downgraded_prodset_path(&input_path, effective)
        } else {
            nle_pipeline::default_downgraded_prproj_path(&input_path, effective)
        };
        config.validate_path(&suggested, true)?
    };

    if paths_refer_to_same_file(&input_path, &output_path) {
        return Err(format!(
            "Refusing to overwrite input '{}' in place; specify a different 'output_path'",
            input_path.display()
        ));
    }

    let outcome = nle_pipeline::downgrade_premiere_path(
        &input_path,
        Some(&output_path),
        target_version,
        overwrite,
    )?;
    serde_json::to_value(outcome).map_err(|e| e.to_string())
}

fn tool_patch_project(args: &Value, config: &McpServerConfig) -> Result<Value, String> {
    reject_untrusted_ffprobe_arg(args)?;
    let input_str = str_arg(args, "input_path")?.ok_or("Missing required argument 'input_path'")?;
    let input_path = config.validate_path(Path::new(input_str), false)?;
    let validate_only = bool_arg(args, "validate_only", false)?;
    let output_path = match str_arg(args, "output_path")? {
        Some(p) => Some(config.validate_path(Path::new(p), true)?),
        None => None,
    };
    if !validate_only && output_path.is_none() {
        return Err("Missing required 'output_path' (or set validate_only=true)".into());
    }
    let in_place = bool_arg(args, "in_place", false)?;
    if !validate_only
        && !in_place
        && let Some(out) = &output_path
        && paths_refer_to_same_file(&input_path, out)
    {
        return Err(format!(
            "Refusing to overwrite input project '{}' in place; specify a different 'output_path' (or set in_place=true)",
            input_path.display()
        ));
    }
    let target_fmt = if let Some(out) = &output_path {
        let out_ext = out.extension().and_then(|s| s.to_str()).unwrap_or("");
        Some(writable_format_from_ext(out_ext).ok_or_else(|| {
            format!(
                "Unsupported output extension '.{out_ext}'. Supported: .nleproject, .nleprojz, .drp, .prproj, .fcpxml, .kdenlive, .fcproj, .osp, .mlt, .otio, .xml, .edl, .aaf"
            )
        })?)
    } else {
        None
    };

    let has_inline_patch = args.get("patch").is_some_and(|v| !v.is_null());
    let patch_path_arg = str_arg(args, "patch_path")?;
    if has_inline_patch && patch_path_arg.is_some() {
        return Err("Provide only one of 'patch' or 'patch_path', not both".into());
    }
    let patch_spec: PatchSpec = if let Some(inline) = args.get("patch").filter(|v| !v.is_null()) {
        serde_json::from_value(inline.clone()).map_err(|e| format!("Invalid PatchSpec: {e}"))?
    } else if let Some(pp) = patch_path_arg {
        let patch_p = config.validate_path(Path::new(pp), false)?;
        let text = read_json_file_bounded(&patch_p, "patch_path")?;
        serde_json::from_str(&text).map_err(|e| format!("Invalid PatchSpec JSON: {e}"))?
    } else {
        return Err("Provide either 'patch' (inline PatchSpec object) or 'patch_path'".into());
    };

    let input_ext = input_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (mut project, mut preserved_extensions, preserved_sidecars) =
        if matches!(input_ext.as_str(), "nleproject" | "nleprojz") {
            let doc = nle_interchange::read_nleproject_document(&input_path)
                .map_err(|e| e.to_string())?;
            let sidecars = if input_ext == "nleprojz" {
                nle_interchange::read_nleprojz_sidecars(&input_path)
            } else {
                Vec::new()
            };
            (doc.project, doc.extensions, sidecars)
        } else {
            (load_any_project(&input_path)?, BTreeMap::new(), Vec::new())
        };

    let loaded_manifest = if let Some(mf_path) = str_arg(args, "manifest_path")? {
        let mf_p = config.validate_path(Path::new(mf_path), false)?;
        let text = read_json_file_bounded(&mf_p, "manifest_path")?;
        Some(
            serde_json::from_str::<MediaManifest>(&text)
                .map_err(|e| format!("Invalid MediaManifest JSON: {e}"))?,
        )
    } else {
        None
    };

    let resolved_root = str_arg(args, "media_root")?
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            patch_spec
                .media_root
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            loaded_manifest
                .as_ref()
                .filter(|m| !m.media_root.trim().is_empty())
                .map(|m| PathBuf::from(&m.media_root))
        })
        .or_else(|| {
            if input_path.is_dir() {
                Some(input_path.clone())
            } else {
                input_path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Path::to_path_buf)
            }
        });
    let resolved_root = match resolved_root {
        Some(r) => Some(config.validate_path(&r, false)?),
        None => None,
    };
    let path_check_root = resolved_root
        .as_deref()
        .or_else(|| input_path.parent().filter(|p| !p.as_os_str().is_empty()))
        .unwrap_or_else(|| Path::new("."));
    if let Some(mf) = loaded_manifest.as_ref() {
        validate_manifest_paths(mf, path_check_root, config)?;
    }
    validate_patch_spec_paths(&patch_spec, path_check_root, config)?;

    let prober_mode = parse_prober_mode(str_arg(args, "prober")?)?;
    let ffprobe_bin = config.ffprobe_bin.clone();
    let prober_impl = FallbackProber::new(ffprobe_bin, prober_mode).map_err(|e| e.to_string())?;
    let prober_ref: Option<&dyn nle_draft::MediaProber> =
        Some(&prober_impl as &dyn nle_draft::MediaProber);

    let clamp = bool_arg(args, "clamp", false)?;
    let strict = bool_arg(args, "strict", false)?;
    let patch_report = apply_patch_to_project(
        &mut project,
        &patch_spec,
        loaded_manifest.as_ref(),
        resolved_root.as_deref(),
        prober_ref,
        PatchOptions { clamp, strict },
    )
    .map_err(|e| e.to_string())?;

    let valid = patch_report.error_count == 0 && (!strict || patch_report.warning_count == 0);
    if !valid || validate_only {
        return Ok(json!({
            "valid": valid,
            "patch_report": patch_report
        }));
    }

    let out_path = output_path.expect("checked above");
    let fmt = target_fmt.expect("checked above");
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let options = ConversionOptions {
        target_format: fmt,
        project_name: patch_spec.project_name.clone(),
        selected_sequence_ids: Vec::new(),
        include_bins: true,
        include_unused_media: true,
        include_markers: true,
        include_clip_colors: true,
        include_lumetri_grades: true,
        inject_effect_review_markers: false,
        flatten_nested_and_multicam: false,
        relink_rules: Vec::new(),
        premiere_target_version: None,
        fcp_note_mapping: nle_core::FcpNoteMapping::Description,
    };

    let conv_report = if fmt == NleFormat::NleProject {
        let entry = json!({
            "patch": patch_spec,
            "report": patch_report,
        });
        let history = preserved_extensions
            .entry("aagedal.patches".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(arr) = history.as_array_mut() {
            arr.push(entry);
        }
        nle_interchange::write_nleproject_with_extensions(
            &project,
            &out_path,
            &options,
            preserved_extensions,
            &preserved_sidecars,
        )
        .map_err(|e| e.to_string())?
    } else {
        write_any_project(&project, fmt, &out_path, &options)?
    };

    Ok(json!({
        "valid": true,
        "patch_report": patch_report,
        "conversion_report": conv_report
    }))
}

fn tool_get_schema(args: &Value) -> Result<Value, String> {
    match str_arg(args, "kind")?.unwrap_or("draft") {
        "draft" => Ok(draft_spec_json_schema()),
        "manifest" => Ok(media_manifest_json_schema()),
        "nleproject" => Ok(nle_interchange::nleproject_json_schema()),
        "patch" => Ok(patch_spec_json_schema()),
        other => Err(format!(
            "Unsupported schema kind '{other}'; expected 'draft', 'manifest', 'nleproject', or 'patch'"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_initialize_ping_tools_list_and_get_schema() {
        let input = [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-03-26" }
            })
            .to_string(),
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            })
            .to_string(),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }).to_string(),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }).to_string(),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "get_schema", "arguments": { "kind": "draft" } }
            })
            .to_string(),
        ]
        .join("\n")
            + "\n";

        let mut reader = io::Cursor::new(input.into_bytes());
        let mut out_buf = Vec::new();
        run_with_io(&mut reader, &mut out_buf).unwrap();

        let out_str = String::from_utf8(out_buf).unwrap();
        let responses: Vec<Value> = out_str
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();

        // Notification produces no response -> 4 responses total
        assert_eq!(responses.len(), 4);
        assert_eq!(responses[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(responses[0]["result"]["serverInfo"]["name"], SERVER_NAME);
        assert_eq!(responses[1]["id"], 2);
        let tools = responses[2]["result"]["tools"].as_array().unwrap();
        assert!(tools.len() >= 7);
        assert!(tools.iter().any(|t| t["name"] == "scan_media_folder"));
        assert!(tools.iter().any(|t| t["name"] == "assemble_draft"));
        assert!(tools.iter().any(|t| t["name"] == "inspect_project"));
        assert_eq!(responses[3]["result"]["isError"], false);
        let schema_text = responses[3]["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        let schema_json: Value = serde_json::from_str(schema_text).unwrap();
        assert_eq!(schema_json["title"], "DraftSpec");
    }

    #[test]
    fn supports_content_length_framed_messages() {
        let body = json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" }).to_string();
        let framed = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
        let mut reader = io::Cursor::new(framed.into_bytes());
        let mut out_buf = Vec::new();
        run_with_io(&mut reader, &mut out_buf).unwrap();

        let out_str = String::from_utf8(out_buf).unwrap();
        assert!(out_str.starts_with("Content-Length: "));
        let (_, json_part) = out_str.split_once("\r\n\r\n").unwrap();
        let resp: Value = serde_json::from_str(json_part).unwrap();
        assert_eq!(resp["id"], 9);
    }

    #[test]
    fn rejects_untrusted_ffprobe_arg_and_oversized_content_length_and_enforces_allowed_roots() {
        // 1. No tool schema exposes `ffprobe`
        for tool in list_tools() {
            let props = tool["inputSchema"]["properties"].as_object();
            assert!(
                props.is_none_or(|p| !p.contains_key("ffprobe")),
                "tool {} must not expose untrusted ffprobe parameter",
                tool["name"]
            );
        }

        // 2. Passing `ffprobe` argument is rejected cleanly
        let req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "scan_media_folder",
                "arguments": { "dir": ".", "ffprobe": "/bin/sh" }
            }
        });
        let resp = handle_jsonrpc_message(&req).unwrap();
        assert_eq!(resp["result"]["isError"], true);
        assert!(
            resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("disabled for security")
        );

        // 3. Oversized Content-Length fails without OOM allocation
        let huge = b"Content-Length: 999999999999\r\n\r\n{}".to_vec();
        let mut reader = io::Cursor::new(huge);
        let mut out_buf = Vec::new();
        let err = run_with_io(&mut reader, &mut out_buf).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // 4. allowed_roots blocks paths outside the sandbox
        let allowed_dir = std::env::temp_dir().join(format!(
            "nle_mcp_allowed_root_{}",
            std::process::id()
        ));
        let outside_file = std::env::temp_dir().join(format!(
            "nle_mcp_outside_file_{}.txt",
            std::process::id()
        ));
        std::fs::create_dir_all(&allowed_dir).unwrap();
        std::fs::write(&outside_file, b"outside").unwrap();
        let cfg = McpServerConfig {
            ffprobe_bin: PathBuf::from("ffprobe"),
            allowed_roots: vec![allowed_dir.clone()],
        };
        let outside_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "inspect_project",
                "arguments": { "path": outside_file.to_string_lossy() }
            }
        });
        let resp = handle_jsonrpc_message_with_config(&outside_req, &cfg).unwrap();
        assert_eq!(resp["result"]["isError"], true);
        assert!(
            resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("outside the configured allowed root")
        );
        let _ = std::fs::remove_file(&outside_file);
        let _ = std::fs::remove_dir_all(&allowed_dir);
    }

    #[test]
    fn allowed_roots_blocks_nested_payload_paths_dangling_symlinks_and_existence_oracle() {
        let base = std::env::temp_dir().join(format!(
            "nle_mcp_sandbox_regression_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let sandbox = base.join("sandbox");
        let outside = base.join("outside");
        std::fs::create_dir_all(&sandbox).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let outside_secret_srt = outside.join("secret.srt");
        std::fs::write(
            &outside_secret_srt,
            "1\n00:00:00,000 --> 00:00:02,000\nTOP SECRET\n",
        )
        .unwrap();

        // Create a valid .nleproject inside sandbox referencing `outside_secret_srt` as a media asset
        let proj_path = sandbox.join("edit.nleproject");
        let mut proj = Project {
            name: "SandboxEdit".into(),
            source_format: NleFormat::NleProject,
            media_assets: vec![nle_core::MediaAsset {
                id: "m1".into(),
                name: "outside_probe.mov".into(),
                path: outside_secret_srt.to_string_lossy().into_owned(),
                proxy_path: None,
                audio_stream_channels: Vec::new(),
                audio_track_mappings: Vec::new(),
                media_kind: nle_core::MediaKind::Video,
                width: 1920,
                height: 1080,
                frame_rate: nle_core::Rational::FPS_25,
                duration_frames: 100,
                source_tc_frame: 0,
                source_tc_string: "00:00:00:00".into(),
                audio_channels: 2,
                audio_sample_rate: 48_000,
                color_space: None,
                video_codec: None,
                audio_codec: None,
                pixel_aspect_ratio: Some(1.0),
                alpha_mode: nle_core::AlphaMode::default(),
                data_levels: nle_core::DataLevels::default(),
                rotation_deg: None,
                label_name: None,
                label_preset_index: None,
                mark_in: None,
                mark_out: None,
                markers: Vec::new(),
                metadata: BTreeMap::new(),
                custom_metadata: BTreeMap::new(),
            }],
            sequences: vec![nle_core::Sequence {
                id: "s1".into(),
                name: "Main".into(),
                kind: nle_core::SequenceKind::Timeline,
                width: 1920,
                height: 1080,
                frame_rate: nle_core::Rational::FPS_25,
                duration_frames: 100,
                start_tc_frame: 0,
                mark_in: None,
                mark_out: None,
                video_tracks: Vec::new(),
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                audio_buses: Vec::new(),
                markers: Vec::new(),
                metadata: BTreeMap::new(),
            }],
            ..Default::default()
        };
        nle_interchange::write_nleproject_file(
            &proj,
            &proj_path,
            &ConversionOptions::default(),
        )
        .unwrap();

        let cfg = McpServerConfig {
            ffprobe_bin: PathBuf::from("ffprobe"),
            allowed_roots: vec![sandbox.clone()],
        };

        // 1. patch_project must reject nested `from_transcript` pointing outside allowed_roots
        let patch_req = json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "patch_project",
                "arguments": {
                    "input_path": proj_path.to_string_lossy(),
                    "validate_only": true,
                    "patch": {
                        "schema_version": 1,
                        "sequence_patches": [{
                            "sequence": "Main",
                            "add_subtitles": [{
                                "name": "Leak",
                                "from_transcript": outside_secret_srt.to_string_lossy()
                            }]
                        }]
                    }
                }
            }
        });
        let resp = handle_jsonrpc_message_with_config(&patch_req, &cfg).unwrap();
        assert_eq!(resp["result"]["isError"], true);
        assert!(
            resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("outside the configured allowed root")
        );

        // 2. validate_draft must reject nested `media_annotations[].transcript` pointing outside
        let draft_req = json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "validate_draft",
                "arguments": {
                    "media_root": sandbox.to_string_lossy(),
                    "spec": {
                        "schema_version": 1,
                        "media_annotations": [{
                            "media": "clip.mov",
                            "transcript": outside_secret_srt.to_string_lossy()
                        }],
                        "sequences": []
                    }
                }
            }
        });
        let resp = handle_jsonrpc_message_with_config(&draft_req, &cfg).unwrap();
        assert_eq!(resp["result"]["isError"], true);
        assert!(
            resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("outside the configured allowed root")
        );

        // 3. inspect_project must NOT leak `exists_on_disk: true` for assets outside allowed_roots
        let inspect_req = json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "inspect_project",
                "arguments": { "path": proj_path.to_string_lossy() }
            }
        });
        let resp = handle_jsonrpc_message_with_config(&inspect_req, &cfg).unwrap();
        assert_ne!(resp["result"]["isError"], true);
        let inspect_json: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            inspect_json["inspection"]["media_preview"][0]["exists_on_disk"],
            false
        );

        // 4. Dangling symlink inside sandbox targeting outside must be rejected on write
        #[cfg(unix)]
        {
            let dangling_leaf = sandbox.join("dangling_out.json");
            let outside_target = outside.join("should_not_be_created.json");
            std::os::unix::fs::symlink(&outside_target, &dangling_leaf).unwrap();
            let err = cfg
                .validate_path(&dangling_leaf, true)
                .expect_err("dangling leaf symlink must be rejected");
            assert!(err.contains("Dangling symlink"));

            let dangling_dir = sandbox.join("dangling_dir");
            std::os::unix::fs::symlink(outside.join("new_dir"), &dangling_dir).unwrap();
            let err = cfg
                .validate_path(&dangling_dir.join("out.json"), true)
                .expect_err("dangling intermediate dir symlink must be rejected");
            assert!(err.contains("Dangling symlink"));
        }

        // 5. convert_project rejects input == output AND preserves injected fx markers when include_markers == false
        proj.source_format = NleFormat::PremierePro;
        proj.sequences[0].markers.push(nle_core::Marker {
            frame: 10,
            duration_frames: 1,
            name: "SourceMarker".into(),
            comment: String::new(),
            color: "Green".into(),
            scope: nle_core::MarkerScope::Sequence,
            ..Default::default()
        });
        proj.sequences[0].video_tracks.push(nle_core::Track {
            index: 1,
            kind: nle_core::TrackKind::Video,
            name: "V1".into(),
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            audio_channels: 0,
            output_bus_id: None,
            extra_output_bus_ids: Vec::new(),
            send_bus_ids: Vec::new(),
            volume_db: 0.0,
            pan: 0.0,
            clips: vec![nle_core::Clip {
                id: "c1".into(),
                name: "Clip1".into(),
                media_id: "m1".into(),
                media_path: "/media/clip.mov".into(),
                media_kind: nle_core::MediaKind::Video,
                source_kind: nle_core::ClipSourceKind::Media,
                start_frame: 0,
                end_frame: 50,
                source_in_frame: 0,
                source_out_frame: 50,
                source_fps: nle_core::Rational::FPS_25,
                speed_percent: 100.0,
                enabled: true,
                effects: vec![nle_core::EffectInstance {
                    id: "e1".into(),
                    match_name: "AE.Vendor.UnmappedFx".into(),
                    display_name: "UnmappedFx".into(),
                    category: nle_core::EffectCategory::Other,
                    media_kind: nle_core::TrackKind::Video,
                    enabled: true,
                    is_intrinsic: false,
                    is_animated: false,
                    parameters: Vec::new(),
                    masks: Vec::new(),
                }],
                ..Default::default()
            }],
            transitions: Vec::new(),
            markers: Vec::new(),
        });
        let fx_proj_path = sandbox.join("with_fx.nleproject");
        nle_interchange::write_nleproject_file(
            &proj,
            &fx_proj_path,
            &ConversionOptions::default(),
        )
        .unwrap();

        // Same-file clobber check
        let clobber_req = json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "convert_project",
                "arguments": {
                    "input_path": fx_proj_path.to_string_lossy(),
                    "output_path": fx_proj_path.to_string_lossy()
                }
            }
        });
        let resp = handle_jsonrpc_message_with_config(&clobber_req, &cfg).unwrap();
        assert_eq!(resp["result"]["isError"], true);
        assert!(
            resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Refusing to overwrite input project")
        );

        // include_markers: false + inject_fx_markers: true must drop SourceMarker but still write the injected FX review marker
        let out_drp = sandbox.join("converted.drp");
        let conv_req = json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "convert_project",
                "arguments": {
                    "input_path": fx_proj_path.to_string_lossy(),
                    "output_path": out_drp.to_string_lossy(),
                    "include_markers": false,
                    "inject_fx_markers": true
                }
            }
        });
        let resp = handle_jsonrpc_message_with_config(&conv_req, &cfg).unwrap();
        assert_ne!(resp["result"]["isError"], true, "resp: {resp}");
        let conv_json: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(conv_json["effect_markers_injected"], 1);
        assert_eq!(conv_json["markers_written"], 1);
        let reread = load_any_project(&out_drp).unwrap();
        assert_eq!(reread.sequences[0].markers.len(), 1);
        assert_ne!(reread.sequences[0].markers[0].name, "SourceMarker");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mcp_downgrade_premiere_project_and_convert_premiere_version() {
        let base = std::env::temp_dir().join(format!(
            "aagedal_mcp_premiere_downgrade_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let cfg = McpServerConfig {
            allowed_roots: vec![std::fs::canonicalize(&base).unwrap()],
            ffprobe_bin: PathBuf::from("ffprobe"),
        };

        let demo_pr = base.join("demo_2026.prproj");
        nle_pipeline::write_demo_project(&demo_pr).unwrap();
        let out_2025 = base.join("demo_2025.prproj");

        // Dry-run compatibility preview returns structured PremiereDowngradePreview without writing
        let preview_req = json!({
            "jsonrpc": "2.0",
            "id": 98,
            "method": "tools/call",
            "params": {
                "name": "downgrade_premiere_project",
                "arguments": {
                    "input_path": demo_pr.to_string_lossy(),
                    "target_version": "2014",
                    "dry_run": true
                }
            }
        });
        let preview_resp = handle_jsonrpc_message_with_config(&preview_req, &cfg).unwrap();
        assert_ne!(preview_resp["result"]["isError"], true, "resp: {preview_resp}");
        let preview_body: Value = serde_json::from_str(
            preview_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(preview_body["source_version"], 45);
        assert_eq!(preview_body["target_version"], 27);
        assert!(preview_body["loss_count"].as_u64().unwrap() >= 1);

        let req = json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "tools/call",
            "params": {
                "name": "downgrade_premiere_project",
                "arguments": {
                    "input_path": demo_pr.to_string_lossy(),
                    "output_path": out_2025.to_string_lossy(),
                    "target_version": "2025"
                }
            }
        });
        let resp = handle_jsonrpc_message_with_config(&req, &cfg).unwrap();
        assert_ne!(resp["result"]["isError"], true, "resp: {resp}");
        let body: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["kind"], "project");
        assert_eq!(body["source_version"], 45);
        assert_eq!(body["target_version"], 43);

        // Convert demo.prproj -> demo_2023.prproj with premiere_version="2023"
        let out_2023 = base.join("converted_2023.prproj");
        let conv_req = json!({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "tools/call",
            "params": {
                "name": "convert_project",
                "arguments": {
                    "input_path": demo_pr.to_string_lossy(),
                    "output_path": out_2023.to_string_lossy(),
                    "premiere_version": "2023"
                }
            }
        });
        let conv_resp = handle_jsonrpc_message_with_config(&conv_req, &cfg).unwrap();
        assert_ne!(conv_resp["result"]["isError"], true, "resp: {conv_resp}");
        let ver_info = nle_pipeline::inspect_premiere_version(&out_2023).unwrap();
        assert_eq!(ver_info.project_version, 41);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mcp_framing_and_empty_json_object_validation() {
        // 1. Arbitrary colon text is NOT treated as an MCP framing header (returns immediately)
        let mut cursor = io::Cursor::new("foo: bar\n");
        let (msg, framed) = read_mcp_message(&mut cursor).unwrap().unwrap();
        assert!(!framed);
        assert_eq!(msg.trim(), "foo: bar");

        // 2. If JSON arrives after Content-Type header without a blank line, header mode aborts
        let mut cursor2 = io::Cursor::new(
            "Content-Type: application/json\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
        );
        let (msg2, framed2) = read_mcp_message(&mut cursor2).unwrap().unwrap();
        assert!(!framed2);
        assert!(msg2.trim().starts_with('{'));

        // 3. Empty JSON object `{}` (missing both `id` and `method`) returns -32600 Invalid Request
        let empty_resp = handle_jsonrpc_message(&json!({})).expect("must return -32600 error");
        assert_eq!(empty_resp["error"]["code"], -32600);
        assert_eq!(empty_resp["id"], Value::Null);

        // 4. Valid notification (has `method`, no `id`) still returns None
        assert!(
            handle_jsonrpc_message(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }))
            .is_none()
        );

        // 5. Wrong jsonrpc version, null/object id, and non-object arguments return JSON-RPC errors
        let bad_ver = handle_jsonrpc_message(&json!({
            "jsonrpc": "1.0",
            "id": 1,
            "method": "ping"
        }))
        .unwrap();
        assert_eq!(bad_ver["error"]["code"], -32600);

        let bad_id = handle_jsonrpc_message(&json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "method": "ping"
        }))
        .unwrap();
        assert_eq!(bad_id["error"]["code"], -32600);

        let bad_args = handle_jsonrpc_message(&json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "list_formats",
                "arguments": "not-an-object"
            }
        }))
        .unwrap();
        assert_eq!(bad_args["error"]["code"], -32602);

        // 6. Conflicting duplicate Content-Length headers are rejected with InvalidData
        let mut conflict = io::Cursor::new(
            b"Content-Length: 10\r\nContent-Length: 20\r\n\r\n{\"jsonrpc\":\"2.0\"}".to_vec(),
        );
        let err = read_mcp_message(&mut conflict).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // 7. Large Content-Length with truncated body returns UnexpectedEof without eager allocation
        let mut truncated = io::Cursor::new(b"Content-Length: 16000000\r\n\r\n{\"a\":1}".to_vec());
        let err_eof = read_mcp_message(&mut truncated).unwrap_err();
        assert_eq!(err_eof.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn mcp_rejects_wrong_typed_boolean_and_array_tool_arguments() {
        // String "true" for boolean safety flag must error instead of silently coercing to false
        let bad_bool = handle_jsonrpc_message(&json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "downgrade_premiere_project",
                "arguments": {
                    "input_path": "/nonexistent.prproj",
                    "dry_run": "true"
                }
            }
        }))
        .unwrap();
        assert_eq!(bad_bool["result"]["isError"], true);
        let msg = bad_bool["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            msg.contains("dry_run") || msg.contains("boolean") || msg.contains("does not exist"),
            "unexpected error text: {msg}"
        );

        let args = json!({
            "dry_run": "true",
            "sequences": "Main",
            "threads": "4"
        });
        assert!(bool_arg(&args, "dry_run", false).is_err());
        assert!(string_array_arg(&args, "sequences").is_err());
        assert!(u64_arg(&args, "threads").is_err());
        assert!(!bool_arg(&json!({}), "dry_run", false).unwrap());
        assert_eq!(
            string_array_arg(&json!({"sequences": ["A", "B"]}), "sequences").unwrap(),
            Some(vec!["A".to_string(), "B".to_string()])
        );
        assert!(string_array_arg(&json!({"sequences": [123]}), "sequences").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_path_for_containment_blocks_trailing_slash_symlink_bypass() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!(
            "nle_mcp_symlink_trailing_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let sandbox = base.join("sandbox");
        let outside = base.join("outside");
        std::fs::create_dir_all(&sandbox).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let outside_file = outside.join("secret.drp");
        std::fs::write(&outside_file, b"secret").unwrap();
        let live_link = sandbox.join("evil.drp");
        symlink(&outside_file, &live_link).unwrap();

        let dangling_link = sandbox.join("dangling.json");
        symlink(outside.join("new.json"), &dangling_link).unwrap();

        let canon_sandbox = std::fs::canonicalize(&sandbox).unwrap();

        // Live file symlink with trailing `/` or `/.` must resolve to outside path (caught by starts_with)
        for suffix in ["/", "/."] {
            let attack_live = PathBuf::from(format!("{}{}", live_link.display(), suffix));
            let resolved = resolve_path_for_containment(&attack_live, true)
                .expect("live symlink resolves to target");
            assert!(
                !resolved.starts_with(&canon_sandbox),
                "trailing '{suffix}' must not hide symlink target inside sandbox: {}",
                resolved.display()
            );

            // Dangling symlink with trailing `/` or `/.` must be rejected outright
            let attack_dangling = PathBuf::from(format!("{}{}", dangling_link.display(), suffix));
            assert!(
                resolve_path_for_containment(&attack_dangling, true).is_err(),
                "dangling symlink with trailing '{suffix}' must be rejected"
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}

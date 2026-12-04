use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn mcp_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_nle-mcp"))
}

fn temp_test_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nle_mcp_test_{label}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn stdio_mcp_binary_end_to_end_scan_init_assemble_inspect_and_convert() {
    let dir = temp_test_dir("e2e");
    std::fs::create_dir_all(dir.join("Audio")).unwrap();
    std::fs::create_dir_all(dir.join("Stills")).unwrap();

    // Minimal valid 2s WAV + 1920x1080 PNG so NativeProber works deterministically everywhere
    let mut fmt = [0u8; 16];
    fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[2..4].copy_from_slice(&2u16.to_le_bytes());
    fmt[4..8].copy_from_slice(&48_000u32.to_le_bytes());
    fmt[8..12].copy_from_slice(&(48_000u32 * 4).to_le_bytes());
    fmt[12..14].copy_from_slice(&4u16.to_le_bytes());
    fmt[14..16].copy_from_slice(&16u16.to_le_bytes());
    let data_bytes = vec![0u8; 48_000 * 4 * 2];
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&0u32.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    wav.extend_from_slice(&fmt);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_bytes.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data_bytes);
    let riff_size = (wav.len() - 8) as u32;
    wav[4..8].copy_from_slice(&riff_size.to_le_bytes());
    std::fs::write(dir.join("Audio/Narration.wav"), &wav).unwrap();

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&1920u32.to_be_bytes());
    png.extend_from_slice(&1080u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    std::fs::write(dir.join("Stills/TitleCard.png"), &png).unwrap();

    let manifest_path = dir.join("manifest.json");
    let draft_path = dir.join("draft.json");
    let nleproj_path = dir.join("rough.nleproject");
    let drp_path = dir.join("rough.drp");

    let requests = vec![
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "scan_media_folder",
                "arguments": {
                    "dir": dir.to_str().unwrap(),
                    "prober": "native",
                    "output_path": manifest_path.to_str().unwrap()
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "init_draft",
                "arguments": {
                    "manifest_path": manifest_path.to_str().unwrap(),
                    "output_path": draft_path.to_str().unwrap(),
                    "project_name": "MCP Rough Cut",
                    "include_audio": true
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "validate_draft",
                "arguments": {
                    "spec_path": draft_path.to_str().unwrap(),
                    "manifest_path": manifest_path.to_str().unwrap()
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "assemble_draft",
                "arguments": {
                    "spec_path": draft_path.to_str().unwrap(),
                    "manifest_path": manifest_path.to_str().unwrap(),
                    "output_path": nleproj_path.to_str().unwrap()
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "inspect_project",
                "arguments": {
                    "path": nleproj_path.to_str().unwrap(),
                    "timeline": true
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "patch_project",
                "arguments": {
                    "input_path": nleproj_path.to_str().unwrap(),
                    "output_path": nleproj_path.to_str().unwrap(),
                    "in_place": true,
                    "patch": {
                        "schema_version": 1,
                        "sequence_patches": [
                            {
                                "add_markers": [
                                    { "at": 0.5, "name": "MCP Marker", "color": "yellow" }
                                ]
                            }
                        ]
                    }
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "convert_project",
                "arguments": {
                    "input_path": nleproj_path.to_str().unwrap(),
                    "output_path": drp_path.to_str().unwrap()
                }
            }
        }),
    ];

    let mut child = Command::new(mcp_bin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        for req in &requests {
            writeln!(stdin, "{}", serde_json::to_string(req).unwrap()).unwrap();
        }
    }

    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "nle-mcp exited non-zero: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).unwrap();
    let resps: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(resps.len(), 8, "expected 8 responses (1 notification omitted)");

    let parse_tool_json = |resp: &Value| -> Value {
        assert_eq!(resp["result"]["isError"], false, "tool error: {resp}");
        let txt = resp["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(txt).unwrap()
    };

    // 2: scan_media_folder
    let scanned = parse_tool_json(&resps[1]);
    assert_eq!(scanned["assets"].as_array().unwrap().len(), 2);

    // 3: init_draft
    let init_spec = parse_tool_json(&resps[2]);
    assert_eq!(init_spec["project_name"], "MCP Rough Cut");

    // 4: validate_draft
    let val = parse_tool_json(&resps[3]);
    assert_eq!(val["valid"], true);

    // 5: assemble_draft
    let asm = parse_tool_json(&resps[4]);
    assert_eq!(asm["valid"], true);
    assert!(nleproj_path.exists());

    // 6: inspect_project --timeline
    let insp = parse_tool_json(&resps[5]);
    assert_eq!(insp["inspection"]["name"], "MCP Rough Cut");
    let timelines = insp["timelines"].as_array().unwrap();
    assert_eq!(timelines.len(), 1);
    assert_eq!(timelines[0]["name"], "01_Stringout");

    // 7: patch_project
    let patched = parse_tool_json(&resps[6]);
    assert_eq!(patched["valid"], true);
    assert_eq!(patched["patch_report"]["markers_added"], 1);

    // 8: convert_project -> .drp
    let conv = parse_tool_json(&resps[7]);
    assert_eq!(conv["sequences_converted"], 1);
    assert_eq!(conv["markers_written"], 1);
    assert!(drp_path.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

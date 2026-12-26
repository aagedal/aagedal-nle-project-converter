use super::bplist::{PlistValue, parse_bplist_nskeyed};
use super::sqlite::{SqlValue, SqliteDb};
use crate::fcpxml::time::FcpTime;
use nle_core::{
    AlphaMode, DataLevels, Marker, MediaAsset, MediaKind, NleResult, Rational, Sequence,
    frames_to_timecode,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone)]
pub(super) struct BundleAsset {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) path: String,
    pub(super) proxy_path: Option<String>,
    pub(super) media_kind: MediaKind,
    pub(super) has_video: bool,
    pub(super) has_audio: bool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fps: Rational,
    pub(super) start: FcpTime,
    pub(super) duration: FcpTime,
    pub(super) audio_channels: u32,
    pub(super) audio_stream_channels: Vec<u32>,
    pub(super) audio_sample_rate: u32,
    pub(super) color_space: Option<String>,
    pub(super) pixel_aspect_ratio: Option<f64>,
    pub(super) mark_in: Option<i64>,
    pub(super) mark_out: Option<i64>,
    pub(super) markers: Vec<Marker>,
    pub(super) metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub(super) enum BundleContainerDef {
    Compound(Sequence),
    Multicam {
        seq: Sequence,
        /// `angle_id -> angle display name`
        angle_names: HashMap<String, String>,
    },
}

impl BundleContainerDef {
    pub(super) fn sequence(&self) -> &Sequence {
        match self {
            BundleContainerDef::Compound(seq) => seq,
            BundleContainerDef::Multicam { seq, .. } => seq,
        }
    }

    pub(super) fn resolve_angle_name(&self, raw_angle: Option<&str>) -> Option<String> {
        let BundleContainerDef::Multicam { seq, angle_names } = self else {
            return None;
        };
        if let Some(raw) = raw_angle.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(name) = angle_names.get(raw) {
                return Some(name.clone());
            }
            if let Some(t) = seq
                .video_tracks
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(raw))
            {
                return Some(t.name.clone());
            }
            if let Ok(idx) = raw.parse::<usize>()
                && let Some(t) = seq.video_tracks.get(idx)
            {
                return Some(t.name.clone());
            }
            return Some(raw.to_string());
        }
        seq.video_tracks.first().map(|t| t.name.clone())
    }
}

impl BundleAsset {
    pub(super) fn to_media_asset(&self) -> MediaAsset {
        let source_tc_frame = self.start.to_frames(self.fps).max(0);
        let duration_frames = if self.media_kind == MediaKind::Image {
            0
        } else {
            self.duration.to_frames(self.fps).max(0)
        };
        MediaAsset {
            id: self.id.clone(),
            name: self.name.clone(),
            path: self.path.clone(),
            proxy_path: self.proxy_path.clone(),
            audio_stream_channels: self.audio_stream_channels.clone(),
            audio_track_mappings: Vec::new(),
            media_kind: self.media_kind,
            width: if self.has_video { self.width } else { 0 },
            height: if self.has_video { self.height } else { 0 },
            frame_rate: self.fps,
            duration_frames,
            source_tc_frame,
            source_tc_string: frames_to_timecode(source_tc_frame, self.fps),
            audio_channels: self.audio_channels,
            audio_sample_rate: self.audio_sample_rate,
            color_space: self.color_space.clone(),
            video_codec: None,
            audio_codec: None,
            alpha_mode: AlphaMode::Default,
            data_levels: DataLevels::Auto,
            pixel_aspect_ratio: self.pixel_aspect_ratio,
            rotation_deg: None,
            label_name: None,
            label_preset_index: None,
            mark_in: self.mark_in,
            mark_out: self.mark_out,
            markers: self.markers.clone(),
            metadata: self.metadata.clone(),
            custom_metadata: BTreeMap::new(),
        }
    }
}

pub(super) struct EventGraph {
    pub(super) nodes: HashMap<i64, GraphNode>,
    pub(super) children: HashMap<i64, Vec<i64>>,
}

pub(super) struct GraphNode {
    pub(super) pk: i64,
    pub(super) ztype: String,
    pub(super) zname: String,
    pub(super) zident: String,
    pub(super) plist: Option<PlistValue>,
}

impl EventGraph {
    pub(super) fn load(db_path: &Path) -> NleResult<Self> {
        let db = SqliteDb::open(db_path)?;

        // ZCOLLECTIONMD: Z_PK(0), Z_ENT(1), Z_OPT(2), ZCOLLECTION(3), ZIDENTIFIER(4), ZDICTIONARYDATA(5)
        let mut md_by_pk: HashMap<i64, Vec<u8>> = HashMap::new();
        for (rowid, cols) in db.read_table("ZCOLLECTIONMD")? {
            let pk = cols.first().and_then(SqlValue::as_i64).unwrap_or(rowid);
            if let Some(blob) = cols.get(5).and_then(SqlValue::as_bytes) {
                md_by_pk.insert(pk, blob.to_vec());
            }
        }

        // ZCOLLECTION: Z_PK(0), Z_ENT(1), Z_OPT(2), ZFLAGS(3), ZCATALOG(4), ZMETADATA(5), ZIDENTIFIER(6), ZNAME(7), ZTYPE(8)
        let mut nodes = HashMap::new();
        for (rowid, cols) in db.read_table("ZCOLLECTION")? {
            let pk = cols.first().and_then(SqlValue::as_i64).unwrap_or(rowid);
            let md_pk = cols.get(5).and_then(SqlValue::as_i64);
            let zident = cols
                .get(6)
                .and_then(SqlValue::as_str)
                .unwrap_or("")
                .to_string();
            let zname = cols
                .get(7)
                .and_then(SqlValue::as_str)
                .unwrap_or("")
                .to_string();
            let ztype = cols
                .get(8)
                .and_then(SqlValue::as_str)
                .unwrap_or("")
                .to_string();
            let plist = md_pk
                .and_then(|mpk| md_by_pk.get(&mpk))
                .and_then(|blob| parse_bplist_nskeyed(blob));

            nodes.insert(
                pk,
                GraphNode {
                    pk,
                    ztype,
                    zname,
                    zident,
                    plist,
                },
            );
        }

        // Z_3CHILDCOLLECTIONS: Z_3PARENTCOLLECTIONS(0), Z_3CHILDCOLLECTIONS(1)
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        for (_rowid, cols) in db.read_table("Z_3CHILDCOLLECTIONS")? {
            if let (Some(p), Some(c)) = (
                cols.first().and_then(SqlValue::as_i64),
                cols.get(1).and_then(SqlValue::as_i64),
            ) {
                children.entry(p).or_default().push(c);
            }
        }

        Ok(Self { nodes, children })
    }

    pub(super) fn named_child_items(&self, parent_pk: i64, relation_name: &str) -> Vec<i64> {
        let Some(direct) = self.children.get(&parent_pk) else {
            return Vec::new();
        };
        for &cid in direct {
            if let Some(node) = self.nodes.get(&cid)
                && node.zname == relation_name
            {
                let raw_children = self.children.get(&cid).cloned().unwrap_or_default();
                // If this NSArray carries an explicit `$order` UUID array, sort children by it!
                if let Some(order_ids) = node
                    .plist
                    .as_ref()
                    .and_then(|p| p.get("$order"))
                    .and_then(PlistValue::as_array)
                {
                    let mut by_ident: HashMap<&str, i64> = HashMap::new();
                    for &item_pk in &raw_children {
                        if let Some(item) = self.nodes.get(&item_pk)
                            && !item.zident.is_empty()
                        {
                            by_ident.insert(item.zident.as_str(), item_pk);
                        }
                    }
                    let mut ordered = Vec::with_capacity(raw_children.len());
                    let mut used = HashSet::new();
                    for oid in order_ids {
                        if let Some(s) = oid.as_str()
                            && let Some(&pk) = by_ident.get(s)
                            && used.insert(pk)
                        {
                            ordered.push(pk);
                        }
                    }
                    for pk in raw_children {
                        if used.insert(pk) {
                            ordered.push(pk);
                        }
                    }
                    return ordered;
                }
                return raw_children;
            }
        }
        Vec::new()
    }
}

pub(super) struct EventReadResult {
    pub(super) assets: Vec<BundleAsset>,
    pub(super) containers: Vec<(Vec<String>, BundleContainerDef)>,
    pub(super) meta_by_media_id: HashMap<String, BTreeMap<String, String>>,
    pub(super) markers_by_media_id: HashMap<String, Vec<Marker>>,
    pub(super) marks_by_media_id: HashMap<String, (Option<i64>, Option<i64>)>,
    pub(super) referenced_media_ids: Vec<String>,
}

pub(super) fn extract_fcp_metadata_dict(md: &PlistValue, out: &mut BTreeMap<String, String>) {
    for (plist_key, canon) in [
        ("reel", "Tape Name"),
        ("scene", "Scene"),
        ("shot", "Shot"),
        ("take", "Take"),
        ("cameraName", "Camera #"),
        ("com.apple.proapps.cameraName", "Camera #"),
        ("angle", "Angle"),
        ("cameraAngle", "Angle"),
        ("notes", "Description"),
    ] {
        if let Some(v) = md
            .get(plist_key)
            .and_then(PlistValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.entry(canon.to_string()).or_insert_with(|| v.to_string());
        }
    }
    // IPTC StarRating (e.g. still images in FFMediaRep metadata) -> canonical Rating ("1".."5").
    if let Some(rating) = md
        .get("{IPTC}.StarRating")
        .and_then(|v| v.as_f64().or_else(|| v.as_i64().map(|i| i as f64)))
        && rating.is_finite()
        && rating >= 0.5
    {
        let stars = rating.round().clamp(1.0, 5.0) as u8;
        out.entry("Rating".to_string())
            .or_insert_with(|| stars.to_string());
    }
}


/// Parse FCP range/pair string `"{(num1/den1),(num2/den2)}"` into `(FcpTime, FcpTime)`.
pub(super) fn parse_fcp_range(s: &str) -> Option<(FcpTime, FcpTime)> {
    let inner = s.trim().strip_prefix('{')?.strip_suffix('}')?;
    let (left, right) = inner.split_once(',')?;
    let t1 = FcpTime::parse(left.trim().trim_matches(['(', ')']))?;
    let t2 = FcpTime::parse(right.trim().trim_matches(['(', ')']))?;
    Some((t1, t2))
}

/// Parse FCP audio component `scopeStartEndTimes` string `"{(start|indef),(end|indef)}"`.
pub(super) fn parse_fcp_scope_range(s: &str) -> Option<(Option<FcpTime>, Option<FcpTime>)> {
    let inner = s.trim().strip_prefix('{')?.strip_suffix('}')?;
    let (left, right) = inner.split_once(',')?;
    let parse_bound = |tok: &str| -> Option<Option<FcpTime>> {
        let cleaned = tok.trim().trim_matches(['(', ')']);
        if cleaned.eq_ignore_ascii_case("indef") {
            Some(None)
        } else {
            FcpTime::parse(cleaned).map(Some)
        }
    };
    Some((parse_bound(left)?, parse_bound(right)?))
}

/// Parse OZML rational time text `"num den 1 0"` into seconds.
pub(super) fn parse_ozml_time_seconds(text: &str) -> Option<f64> {
    let mut parts = text.split_whitespace();
    let num: i64 = parts.next()?.parse().ok()?;
    let den: i64 = parts.next()?.parse().ok()?;
    if den == 0 {
        return None;
    }
    Some(num as f64 / den as f64)
}

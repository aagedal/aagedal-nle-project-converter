use super::helpers::{finite_or, video_time_display_format};
use super::{MEDIA_TYPE_DATA, PrprojBuilder, START_KF_SENTINEL};
use crate::text::{
    PREMIERE_TITLE_BOX_H, PREMIERE_TITLE_BOX_W, encode_premiere_formatted_text_b64_with_hash,
    premiere_binary_hash,
};
use nle_core::{Rational, SubtitleTrack, TitleData, xml_escape};
use uuid::Uuid;

impl<'a> PrprojBuilder<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_synthetic_video_source(
        &mut self,
        fourcc_path: &str,
        media_title: &str,
        master_name: &str,
        is_adjustment_layer: bool,
        add_to_bin: bool,
        importer_prefs: Option<(String, String)>,
        fps: Rational,
        w: u32,
        h: u32,
    ) -> (u64, String, u64, i64) {
        let frame_ticks = fps.frames_to_adobe_ticks(1);
        let dur_ticks = 10_973_491_200_000_000i64; // 12h synthetic infinite duration (matches Premiere Pro 2026)

        let vs_id = self.alloc_id();
        let alpha_xml = if !is_adjustment_layer && importer_prefs.is_none() {
            "\t\t<AlphaInfoIsUncertain>true</AlphaInfoIsUncertain>\n\t\t<AlphaType>1</AlphaType>\n"
        } else {
            ""
        };
        self.push(format!(
            "\t<VideoStream ObjectID=\"{vs_id}\" ClassID=\"a36e4719-3ec6-4a0c-ab11-8b4aab377aa5\" Version=\"23\">\n\
             \t\t<Duration>{dur_ticks}</Duration>\n\
             \t\t<CodecType>1431194446</CodecType>\n\
             \t\t<IsStill>true</IsStill>\n\
             \t\t<IsContinuousTime>true</IsContinuousTime>\n\
             \t\t<OriginalColorSpace>{{\"baseColorProfile\":{{\"colorProfileName\":\"BT.709 RGB Full\"}},\"baseProfileType\":1}}</OriginalColorSpace>\n\
             {alpha_xml}\
             \t\t<FieldTypeIsUncertain>true</FieldTypeIsUncertain>\n\
             \t\t<FrameRate>{frame_ticks}</FrameRate>\n\
             \t\t<FrameRect>0,0,{w},{h}</FrameRect>\n\
             \t</VideoStream>"
        ));

        let prefs_xml = importer_prefs
            .map(|(b64, hash)| {
                format!("\t\t<ImporterPrefs Encoding=\"base64\" BinaryHash=\"{hash}\">{b64}</ImporterPrefs>\n")
            })
            .unwrap_or_default();
        let media_uid = Uuid::new_v4().to_string();
        self.push(format!(
            "\t<Media ObjectUID=\"{media_uid}\" ClassID=\"7a5c103e-f3ac-4391-b6b4-7cc3d2f9a7ff\" Version=\"30\">\n\
             \t\t<VideoStream ObjectRef=\"{vs_id}\" />\n\
             \t\t<ImplementationID>42008e7a-de6f-4270-96de-7e287abb9b4b</ImplementationID>\n\
             \t\t<Infinite>true</Infinite>\n\
             {prefs_xml}\
             \t\t<ActualMediaFilePath>{fourcc_path}</ActualMediaFilePath>\n\
             \t\t<FilePath>{fourcc_path}</FilePath>\n\
             \t\t<Title>{}</Title>\n\
             \t</Media>",
            xml_escape(media_title)
        ));

        let vms_id = self.alloc_id();
        self.push(format!(
            "\t<VideoMediaSource ObjectID=\"{vms_id}\" ClassID=\"e64ddf74-8fac-4682-8aa8-0e0ca2248949\" Version=\"2\">\n\
             \t\t<MediaSource Version=\"4\">\n\
             \t\t\t<Content Version=\"10\">\n\
             \t\t\t</Content>\n\
             \t\t\t<Media ObjectURef=\"{media_uid}\" />\n\
             \t\t</MediaSource>\n\
             \t\t<OriginalDuration>{dur_ticks}</OriginalDuration>\n\
             \t</VideoMediaSource>"
        ));

        let log_id = self.alloc_id();
        let td = video_time_display_format(fps, None);
        self.push(format!(
            "\t<ClipLoggingInfo ObjectID=\"{log_id}\" ClassID=\"77ab7fdd-dcdf-465d-9906-7a330ca1e738\" Version=\"10\">\n\
             \t\t<CaptureMode>2</CaptureMode>\n\
             \t\t<ClipName>{}</ClipName>\n\
             \t\t<MediaFrameRate>{frame_ticks}</MediaFrameRate>\n\
             \t\t<TimecodeFormat>{td}</TimecodeFormat>\n\
             \t</ClipLoggingInfo>",
            xml_escape(master_name)
        ));

        let mc_vc_id = self.alloc_id();
        self.push(format!(
            "\t<VideoClip ObjectID=\"{mc_vc_id}\" ClassID=\"9308dbef-2440-4acb-9ab2-953b9a4e82ec\" Version=\"11\">\n\
             \t\t<Clip Version=\"18\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<BE.Prefs.SyntheticMedia.DefaultIsDropFrame>false</BE.Prefs.SyntheticMedia.DefaultIsDropFrame>\n\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<Source ObjectRef=\"{vms_id}\" />\n\
             \t\t\t<ClipID>{}</ClipID>\n\
             \t\t\t<InUse>false</InUse>\n\
             \t\t\t<InPoint>0</InPoint>\n\
             \t\t\t<OutPoint>1270080000000</OutPoint>\n\
             \t\t</Clip>\n\
             \t</VideoClip>",
            Uuid::new_v4()
        ));

        let ch_grp_id = self.alloc_id();
        self.push(format!(
            "\t<ClipChannelGroupVectorSerializer ObjectID=\"{ch_grp_id}\" ClassID=\"a3127a8c-95d4-456e-a7f5-171b3f922426\" Version=\"1\">\n\
             \t\t<ClipChannelVectors Version=\"1\">\n\
             \t\t</ClipChannelVectors>\n\
             \t</ClipChannelGroupVectorSerializer>"
        ));

        let mc_uid = Uuid::new_v4().to_string();
        let adj_flag = if is_adjustment_layer {
            "\t\t<IsAdjustmentLayer>true</IsAdjustmentLayer>\n"
        } else {
            ""
        };
        self.push(format!(
            "\t<MasterClip ObjectUID=\"{mc_uid}\" ClassID=\"fb11c33a-b0a9-4465-aa94-b6d5db2628cf\" Version=\"12\">\n\
             \t\t<LoggingInfo ObjectRef=\"{log_id}\" />\n\
             \t\t<Clips Version=\"1\">\n\
             \t\t\t<Clip Index=\"0\" ObjectRef=\"{mc_vc_id}\" />\n\
             \t\t</Clips>\n\
             \t\t<AudioClipChannelGroups ObjectRef=\"{ch_grp_id}\" />\n\
             \t\t<Name>{}</Name>\n\
             {adj_flag}\
             \t\t<MasterClipChangeVersion>1</MasterClipChangeVersion>\n\
             \t</MasterClip>",
            xml_escape(master_name)
        ));

        // Premiere Pro stores Adjustment Layer & Color Matte MasterClips in a bin ClipProjectItem
        // (unlike Essential Graphics & Captions). Omitting this causes Premiere to create a
        // "Recovered Clips" bin on open.
        if is_adjustment_layer || add_to_bin {
            let cpi_uid = Uuid::new_v4().to_string();
            self.push(format!(
                "\t<ClipProjectItem ObjectUID=\"{cpi_uid}\" ClassID=\"cb4e0ed7-aca1-4171-8525-e3658dec06dd\" Version=\"1\">\n\
                 \t\t<ProjectItem Version=\"1\">\n\
                 \t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t<Column.PropertyText.Label>BE.Prefs.LabelColors.3</Column.PropertyText.Label>\n\
                 \t\t\t\t</Properties>\n\
                 \t\t\t</Node>\n\
                 \t\t\t<Name>{}</Name>\n\
                 \t\t</ProjectItem>\n\
                 \t\t<MasterClip ObjectURef=\"{mc_uid}\" />\n\
                 \t</ClipProjectItem>",
                xml_escape(master_name)
            ));
            self.extra_root_cpis.push(cpi_uid);
        }

        let markers_id = self.emit_markers(&[], fps);
        (vms_id, mc_uid, markers_id, dur_ticks)
    }

    /// Emit a native Premiere Pro 2026 Essential Graphics `AE.ADBE Text` `VideoFilterComponent`.
    pub(super) fn emit_text_component(
        &mut self,
        title: &TitleData,
        comp_id_num: u32,
        seq_w: u32,
        seq_h: u32,
    ) -> u64 {
        let (fb_b64, fb_hash) =
            encode_premiere_formatted_text_b64_with_hash(&title.text, &title.style, false);
        let p_src = self.alloc_id();
        self.push(format!(
            "\t<ArbVideoComponentParam ObjectID=\"{p_src}\" ClassID=\"313e54d4-6903-49ad-b0bf-8262cdd10f4e\" Version=\"3\">\n\
             \t\t<Node Version=\"1\">\n\
             \t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t<ECP.Graphics.Expanded>true</ECP.Graphics.Expanded>\n\
             \t\t\t</Properties>\n\
             \t\t</Node>\n\
             \t\t<Name>Source Text</Name>\n\
             \t\t<ParameterControlType>9</ParameterControlType>\n\
             \t\t<ParameterID>1</ParameterID>\n\
             \t\t<StartKeyframePosition>{START_KF_SENTINEL}</StartKeyframePosition>\n\
             \t\t<StartKeyframeValue Encoding=\"base64\" BinaryHash=\"{fb_hash}\">{fb_b64}</StartKeyframeValue>\n\
             \t</ArbVideoComponentParam>"
        ));

        let p_tr = self.emit_bool_video_param(Some("Transform"), 2, false, Some(11), Some(false));
        // `AE.ADBE Text` places the TOP-LEFT corner of the `PREMIERE_TITLE_BOX_W × PREMIERE_TITLE_BOX_H`
        // paragraph box at `Position` (with `Anchor Point = 0:0`), whereas canonical `TextStyle`
        // stores the normalized center `(0.5, 0.5)` = frame center.
        let cx = title
            .style
            .position_x
            .filter(|v| v.is_finite())
            .unwrap_or(0.5)
            .clamp(-2.0, 3.0);
        let cy = title
            .style
            .position_y
            .filter(|v| v.is_finite())
            .unwrap_or(0.5)
            .clamp(-2.0, 3.0);
        let half_box_w = PREMIERE_TITLE_BOX_W / (2.0 * (seq_w.max(1) as f64));
        let half_box_h = PREMIERE_TITLE_BOX_H / (2.0 * (seq_h.max(1) as f64));
        let px = (cx - half_box_w).clamp(-4.0, 4.0);
        let py = (cy - half_box_h).clamp(-4.0, 4.0);
        let p_pos = self.emit_point_video_param("Position", 3, px, py);
        let p_scale = self.emit_float_video_param("Scale", 4, 100.0, None, 0.0, 4000.0);
        let p_hscale = self.emit_float_video_param("Horizontal Scale", 5, 100.0, None, 0.0, 4000.0);
        let p_uni = self.emit_bool_video_param(Some(" "), 6, true, None, None);
        let p_rot = self.emit_float_video_param("Rotation", 7, 0.0, Some(3), -32768.0, 32767.0);
        let p_op = self.emit_float_video_param("Opacity", 8, 100.0, None, 0.0, 100.0);
        let p_anc = self.emit_point_video_param("Anchor Point", 9, 0.0, 0.0);
        let p_tr_end = self.emit_bool_video_param(None, 10, false, Some(12), Some(false));
        let p_11 = self.emit_int_float_video_param(" ", 11, 0.0, 0, 32768);
        let p_12 = self.emit_int_float_video_param(" ", 12, 0.0, 0, 32768);
        let p_13 = self.emit_int_float_video_param("start", 13, 2.0, -100, 1_000_000_000);
        let p_14 = self.emit_int_float_video_param("end", 14, 2.0, -100, 1_000_000_000);
        let p_15 = self.emit_bool_video_param(Some(" "), 15, false, None, None);
        let p_16 = self.emit_bool_video_param(Some(" "), 16, false, None, None);
        let p_17 = self.emit_bool_video_param(Some(" "), 17, false, None, None);
        let p_18 = self.emit_bool_video_param(Some(" "), 18, false, None, None);
        let p_19 = self.emit_float_video_param("Parent Width", 19, 0.0, None, 0.0, 20000.0);
        let p_20 = self.emit_float_video_param("Parent Height", 20, 0.0, None, 0.0, 20000.0);
        let p_21 =
            self.emit_float_video_param("Parent Rotation", 21, 0.0, Some(3), -32768.0, 32767.0);
        let p_22 = self.emit_bool_video_param(Some(" "), 22, false, None, None);

        let params = [
            p_src, p_tr, p_pos, p_scale, p_hscale, p_uni, p_rot, p_op, p_anc, p_tr_end, p_11,
            p_12, p_13, p_14, p_15, p_16, p_17, p_18, p_19, p_20, p_21, p_22,
        ];
        let mut params_xml = String::new();
        for (idx, pid) in params.iter().enumerate() {
            params_xml.push_str(&format!(
                "\t\t\t\t<Param Index=\"{idx}\" ObjectRef=\"{pid}\" />\n"
            ));
        }

        let instance_name = title
            .text
            .lines()
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Text");
        let cid = self.alloc_id();
        let priv_hash = premiere_binary_hash(&[0u8]);
        self.push(format!(
            "\t<VideoFilterComponent ObjectID=\"{cid}\" ClassID=\"d10da199-beea-4dd1-b941-ed3a78766d50\" Version=\"9\">\n\
             \t\t<Component Version=\"7\">\n\
             \t\t\t<Node Version=\"1\">\n\
             \t\t\t\t<Properties Version=\"1\">\n\
             \t\t\t\t\t<BE.VideoComponentChain.ChildPinID>{comp_id_num}</BE.VideoComponentChain.ChildPinID>\n\
             \t\t\t\t\t<ECP.Filter.Expanded>true</ECP.Filter.Expanded>\n\
             \t\t\t\t</Properties>\n\
             \t\t\t</Node>\n\
             \t\t\t<Params Version=\"1\">\n\
             {params_xml}\
             \t\t\t</Params>\n\
             \t\t\t<ID>{comp_id_num}</ID>\n\
             \t\t\t<DisplayName>Text</DisplayName>\n\
             \t\t\t<InstanceName>{}</InstanceName>\n\
             \t\t</Component>\n\
             \t\t<PremiereFilterPrivateData Encoding=\"base64\" BinaryHash=\"{priv_hash}\">AA==</PremiereFilterPrivateData>\n\
             \t\t<VideoFilterType>2</VideoFilterType>\n\
             \t\t<MatchName>AE.ADBE Text</MatchName>\n\
             \t</VideoFilterComponent>",
            xml_escape(instance_name)
        ));
        cid
    }

    pub(super) fn emit_bool_video_param(
        &mut self,
        name: Option<&str>,
        param_id: i32,
        val: bool,
        control_type: Option<i32>,
        upper_bound: Option<bool>,
    ) -> u64 {
        let id = self.alloc_id();
        let v = if val { "true" } else { "false" };
        let name_el = name
            .map(|n| format!("\t\t<Name>{}</Name>\n", xml_escape(n)))
            .unwrap_or_default();
        let ctl_el = control_type
            .map(|c| format!("\t\t<ParameterControlType>{c}</ParameterControlType>\n"))
            .unwrap_or_default();
        let ub_el = upper_bound
            .map(|b| {
                format!(
                    "\t\t<UpperBound>{}</UpperBound>\n",
                    if b { "true" } else { "false" }
                )
            })
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{id}\" ClassID=\"cc12343e-f113-4d3b-ae05-b287db77d461\" Version=\"10\">\n\
             {name_el}\
             {ctl_el}\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{v},0,0,0,0,0,0</StartKeyframe>\n\
             {ub_el}\
             \t</VideoComponentParam>"
        ));
        id
    }

    pub(super) fn emit_float_video_param(
        &mut self,
        name: &str,
        param_id: i32,
        val: f64,
        control_type: Option<i32>,
        lower: f64,
        upper: f64,
    ) -> u64 {
        let id = self.alloc_id();
        let val = finite_or(val, 0.0);
        let ctl_el = control_type
            .map(|c| format!("\t\t<ParameterControlType>{c}</ParameterControlType>\n"))
            .unwrap_or_default();
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{id}\" ClassID=\"fe47129e-6c94-4fc0-95d5-c056a517aaf3\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             {ctl_el}\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val:.6},0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        id
    }

    pub(super) fn emit_int_float_video_param(
        &mut self,
        name: &str,
        param_id: i32,
        val: f64,
        lower: i64,
        upper: i64,
    ) -> u64 {
        let id = self.alloc_id();
        let val = finite_or(val, 0.0);
        self.push(format!(
            "\t<VideoComponentParam ObjectID=\"{id}\" ClassID=\"a4ff2d6e-7ac2-44f8-9d52-17d9ca50e542\" Version=\"10\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{val:.1},0,0,0,0,0,0</StartKeyframe>\n\
             \t\t<LowerBound>{lower}</LowerBound>\n\
             \t\t<UpperBound>{upper}</UpperBound>\n\
             \t</VideoComponentParam>",
            xml_escape(name)
        ));
        id
    }

    pub(super) fn emit_point_video_param(&mut self, name: &str, param_id: i32, x: f64, y: f64) -> u64 {
        let id = self.alloc_id();
        let x = finite_or(x, 0.5);
        let y = finite_or(y, 0.5);
        self.push(format!(
            "\t<PointComponentParam ObjectID=\"{id}\" ClassID=\"ca81d347-309b-44d2-acc7-1c572efb973c\" Version=\"4\">\n\
             \t\t<Name>{}</Name>\n\
             \t\t<ParameterID>{param_id}</ParameterID>\n\
             \t\t<StartKeyframe>{START_KF_SENTINEL},{x:.6}:{y:.6},0,0,0,0,0,0,5,4,0,0,0,0</StartKeyframe>\n\
             \t</PointComponentParam>",
            xml_escape(name)
        ));
        id
    }

    /// Emit a native Premiere Pro 2026 `<CaptionDataClipTrack>` and all of its `<CaptionDataClipTrackItem>`
    /// + `<Block><FormattedTextData>` objects.
    pub(super) fn emit_caption_track(&mut self, track: &SubtitleTrack, track_idx: usize, fps: Rational) -> String {
        let frame_ticks = fps.frames_to_adobe_ticks(1);
        let synth_dur = 10_973_491_200_000_000i64;
        let zero_ticks = 914_457_600_000_000i64; // 01:00:00:00 base offset for SyntheticCaption InPoint

        let mut item_ids: Vec<u64> = Vec::new();
        for cue in &track.cues {
            if cue.end_frame <= cue.start_frame || cue.text.trim().is_empty() {
                continue;
            }
            let start_f = cue.start_frame.max(0);
            let end_f = cue.end_frame.max(start_f.saturating_add(1));
            let start_ticks = fps.frames_to_adobe_ticks(start_f);
            let end_ticks = fps.frames_to_adobe_ticks(end_f);

            let ds_id = self.alloc_id();
            self.push(format!(
                "\t<DataStream ObjectID=\"{ds_id}\" ClassID=\"9e4e76eb-b72f-4b9b-9ea8-2887b1cc24fd\" Version=\"1\">\n\
                 \t\t<Duration>{synth_dur}</Duration>\n\
                 \t\t<FrameRate>{frame_ticks}</FrameRate>\n\
                 \t</DataStream>"
            ));

            let media_uid = Uuid::new_v4().to_string();
            self.push(format!(
                "\t<Media ObjectUID=\"{media_uid}\" ClassID=\"7a5c103e-f3ac-4391-b6b4-7cc3d2f9a7ff\" Version=\"30\">\n\
                 \t\t<DataStream ObjectRef=\"{ds_id}\" />\n\
                 \t\t<ImplementationID>42008e7a-de6f-4270-96de-7e287abb9b4b</ImplementationID>\n\
                 \t\t<Infinite>true</Infinite>\n\
                 \t\t<ActualMediaFilePath>1396920390</ActualMediaFilePath>\n\
                 \t\t<FilePath>1396920390</FilePath>\n\
                 \t\t<Title>SyntheticCaption</Title>\n\
                 \t</Media>"
            ));

            let dms_id = self.alloc_id();
            self.push(format!(
                "\t<DataMediaSource ObjectID=\"{dms_id}\" ClassID=\"ff36343e-4ece-4d37-ab61-e99b758f9d30\" Version=\"1\">\n\
                 \t\t<MediaSource Version=\"4\">\n\
                 \t\t\t<Content Version=\"10\">\n\
                 \t\t\t</Content>\n\
                 \t\t\t<Media ObjectURef=\"{media_uid}\" />\n\
                 \t\t</MediaSource>\n\
                 \t\t<OriginalDuration>{synth_dur}</OriginalDuration>\n\
                 \t</DataMediaSource>"
            ));

            let log_id = self.alloc_id();
            self.push(format!(
                "\t<ClipLoggingInfo ObjectID=\"{log_id}\" ClassID=\"77ab7fdd-dcdf-465d-9906-7a330ca1e738\" Version=\"10\">\n\
                 \t</ClipLoggingInfo>"
            ));
            let mc_clip_id = self.alloc_id();
            self.push(format!(
                "\t<TranscriptClip ObjectID=\"{mc_clip_id}\" ClassID=\"9e0179bb-153c-4884-b34b-eb7082f34384\" Version=\"2\">\n\
                 \t\t<DataClip Version=\"1\">\n\
                 \t\t\t<Clip Version=\"18\">\n\
                 \t\t\t\t<Source ObjectRef=\"{dms_id}\" />\n\
                 \t\t\t\t<ClipID>{}</ClipID>\n\
                 \t\t\t\t<InUse>false</InUse>\n\
                 \t\t\t</Clip>\n\
                 \t\t</DataClip>\n\
                 \t</TranscriptClip>",
                Uuid::new_v4()
            ));
            let ch_grp_id = self.alloc_id();
            self.push(format!(
                "\t<ClipChannelGroupVectorSerializer ObjectID=\"{ch_grp_id}\" ClassID=\"a3127a8c-95d4-456e-a7f5-171b3f922426\" Version=\"1\">\n\
                 \t\t<ClipChannelVectors Version=\"1\">\n\
                 \t\t</ClipChannelVectors>\n\
                 \t</ClipChannelGroupVectorSerializer>"
            ));
            let mc_uid = Uuid::new_v4().to_string();
            self.push(format!(
                "\t<MasterClip ObjectUID=\"{mc_uid}\" ClassID=\"fb11c33a-b0a9-4465-aa94-b6d5db2628cf\" Version=\"12\">\n\
                 \t\t<LoggingInfo ObjectRef=\"{log_id}\" />\n\
                 \t\t<Clips Version=\"1\">\n\
                 \t\t\t<Clip Index=\"0\" ObjectRef=\"{mc_clip_id}\" />\n\
                 \t\t</Clips>\n\
                 \t\t<AudioClipChannelGroups ObjectRef=\"{ch_grp_id}\" />\n\
                 \t\t<Name>SyntheticCaption</Name>\n\
                 \t\t<MasterClipChangeVersion>0</MasterClipChangeVersion>\n\
                 \t</MasterClip>"
            ));

            let tc_id = self.alloc_id();
            self.push(format!(
                "\t<TranscriptClip ObjectID=\"{tc_id}\" ClassID=\"9e0179bb-153c-4884-b34b-eb7082f34384\" Version=\"2\">\n\
                 \t\t<DataClip Version=\"1\">\n\
                 \t\t\t<Clip Version=\"18\">\n\
                 \t\t\t\t<Node Version=\"1\">\n\
                 \t\t\t\t\t<Properties Version=\"1\">\n\
                 \t\t\t\t\t\t<asl.clip.label.name>BE.Prefs.LabelColors.7</asl.clip.label.name>\n\
                 \t\t\t\t\t</Properties>\n\
                 \t\t\t\t</Node>\n\
                 \t\t\t\t<Source ObjectRef=\"{dms_id}\" />\n\
                 \t\t\t\t<ClipID>{}</ClipID>\n\
                 \t\t\t\t<InPoint>{}</InPoint>\n\
                 \t\t\t\t<OutPoint>{}</OutPoint>\n\
                 \t\t\t</Clip>\n\
                 \t\t</DataClip>\n\
                 \t</TranscriptClip>",
                Uuid::new_v4(),
                zero_ticks.saturating_add(start_ticks),
                zero_ticks.saturating_add(end_ticks)
            ));

            let sc_id = self.alloc_id();
            self.push(format!(
                "\t<SubClip ObjectID=\"{sc_id}\" ClassID=\"e0c58dc9-dbdd-4166-aef7-5db7e3f22e84\" Version=\"6\">\n\
                 \t\t<Clip ObjectRef=\"{tc_id}\" />\n\
                 \t\t<MasterClip ObjectURef=\"{mc_uid}\" />\n\
                 \t\t<Name>SyntheticCaption</Name>\n\
                 \t\t<OrigChGrp>0</OrigChGrp>\n\
                 \t</SubClip>"
            ));

            let chain_id = self.alloc_id();
            self.push(format!(
                "\t<DataComponentChain ObjectID=\"{chain_id}\" ClassID=\"1d83b349-453e-4099-801d-6b23edae1724\" Version=\"1\">\n\
                 \t\t<ComponentChain Version=\"3\">\n\
                 \t\t</ComponentChain>\n\
                 \t</DataComponentChain>"
            ));

            let cue_style = cue.style_override.as_ref().unwrap_or(&track.style);
            let (ftd_b64, ftd_hash) =
                encode_premiere_formatted_text_b64_with_hash(&cue.text, cue_style, true);
            let blk_id = self.alloc_id();
            self.push(format!(
                "\t<Block ObjectID=\"{blk_id}\" ClassID=\"d3782b80-516f-47e3-a7e8-e83779f0ed01\" Version=\"1\">\n\
                 \t\t<FormattedTextData Encoding=\"base64\" BinaryHash=\"{ftd_hash}\">{ftd_b64}</FormattedTextData>\n\
                 \t</Block>"
            ));

            let ti_id = self.alloc_id();
            let start_el = if start_ticks > 0 {
                format!("\t\t\t\t\t<Start>{start_ticks}</Start>\n")
            } else {
                String::new()
            };
            let dis_el = if !cue.enabled {
                "\t\t\t\t\t<Disabled>true</Disabled>\n"
            } else {
                ""
            };
            self.push(format!(
                "\t<CaptionDataClipTrackItem ObjectID=\"{ti_id}\" ClassID=\"541ba122-fe61-4350-abe5-040ed395006e\" Version=\"3\">\n\
                 \t\t<DataClipTrackItem Version=\"1\">\n\
                 \t\t\t<ClipTrackItem Version=\"8\">\n\
                 \t\t\t\t<ComponentOwner Version=\"1\">\n\
                 \t\t\t\t\t<Components ObjectRef=\"{chain_id}\" />\n\
                 \t\t\t\t</ComponentOwner>\n\
                 \t\t\t\t<TrackItem Version=\"4\">\n\
                 {start_el}\
                 \t\t\t\t\t<End>{end_ticks}</End>\n\
                 {dis_el}\
                 \t\t\t\t</TrackItem>\n\
                 \t\t\t\t<SubClip ObjectRef=\"{sc_id}\" />\n\
                 \t\t\t</ClipTrackItem>\n\
                 \t\t</DataClipTrackItem>\n\
                 \t\t<BlockVector Version=\"1\">\n\
                 \t\t\t<BlockVectorItem Index=\"0\" ObjectRef=\"{blk_id}\" />\n\
                 \t\t</BlockVector>\n\
                 \t</CaptionDataClipTrackItem>"
            ));
            item_ids.push(ti_id);
        }

        let mut items_xml = String::new();
        for (i, id) in item_ids.iter().enumerate() {
            items_xml.push_str(&format!(
                "\t\t\t\t\t\t<TrackItem Index=\"{i}\" ObjectRef=\"{id}\" />\n"
            ));
        }

        let track_uid = Uuid::new_v4().to_string();
        let (tpl_b64, tpl_hash) =
            encode_premiere_formatted_text_b64_with_hash("a", &track.style, true);
        let name_prop = if !track.name.is_empty() {
            format!(
                "\t\t\t\t\t\t\t<MZ.TrackName>{}</MZ.TrackName>\n",
                xml_escape(&track.name)
            )
        } else {
            String::new()
        };
        let muted_el = if !track.enabled {
            "\t\t\t\t\t<IsMuted>true</IsMuted>\n"
        } else {
            ""
        };
        let locked_el = if track.locked {
            "\t\t\t\t\t<IsLocked>true</IsLocked>\n"
        } else {
            ""
        };
        let lang_code = track
            .language
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("en-us");
        let lang_el = format!("\t\t<LanguageCodeISO>{}</LanguageCodeISO>\n", xml_escape(lang_code));

        self.push(format!(
            "\t<CaptionDataClipTrack ObjectUID=\"{track_uid}\" ClassID=\"b9d20db2-f229-482d-87fd-10f1fa157107\" Version=\"1\">\n\
             \t\t<DataClipTrack Version=\"1\">\n\
             \t\t\t<ClipTrack Version=\"2\">\n\
             \t\t\t\t<Track Version=\"4\">\n\
             \t\t\t\t\t<Node Version=\"1\">\n\
             \t\t\t\t\t\t<Properties Version=\"1\">\n\
             {name_prop}\
             \t\t\t\t\t\t\t<TL.SQTrackExpanded>0</TL.SQTrackExpanded>\n\
             \t\t\t\t\t\t\t<TL.SQTrackExpandedHeight>25</TL.SQTrackExpandedHeight>\n\
             \t\t\t\t\t\t\t<TL.SQTrackShy>0</TL.SQTrackShy>\n\
             \t\t\t\t\t\t</Properties>\n\
             \t\t\t\t\t</Node>\n\
             {muted_el}\
             {locked_el}\
             \t\t\t\t\t<ID>{}</ID>\n\
             \t\t\t\t\t<MediaType>{MEDIA_TYPE_DATA}</MediaType>\n\
             \t\t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t\t</Track>\n\
             \t\t\t\t<ClipItems Version=\"3\">\n\
             \t\t\t\t\t<TrackItems Version=\"1\">\n\
             {items_xml}\
             \t\t\t\t\t</TrackItems>\n\
             \t\t\t\t\t<MediaType>{MEDIA_TYPE_DATA}</MediaType>\n\
             \t\t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t\t</ClipItems>\n\
             \t\t\t\t<TransitionItems Version=\"3\">\n\
             \t\t\t\t\t<MediaType>{MEDIA_TYPE_DATA}</MediaType>\n\
             \t\t\t\t\t<Index>{track_idx}</Index>\n\
             \t\t\t\t</TransitionItems>\n\
             \t\t\t</ClipTrack>\n\
             \t\t</DataClipTrack>\n\
             \t\t<CaptionDataTemplateStyle Encoding=\"base64\" BinaryHash=\"{tpl_hash}\">{tpl_b64}</CaptionDataTemplateStyle>\n\
             {lang_el}\
             \t</CaptionDataClipTrack>",
            track_idx + 1
        ));

        track_uid
    }
}

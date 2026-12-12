#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Avc,
    Hevc,
}

impl Codec {
    #[allow(dead_code)]
    pub fn name(self) -> &'static str {
        match self {
            Codec::Avc => "avc",
            Codec::Hevc => "hevc",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct AccessUnit {
    pub config: Vec<u8>,
    pub data: Vec<u8>,
    pub key: bool,
}

impl AccessUnit {
    pub fn clear(&mut self) {
        self.config.clear();
        self.data.clear();
        self.key = false;
    }
}

const START: [u8; 4] = [0, 0, 0, 1];

struct NalInfo {
    vcl: bool,
    first_slice: bool,
    starts_au: bool,
    param_set: bool,
    key: bool,
}

fn classify(codec: Codec, nal: &[u8]) -> NalInfo {
    match codec {
        Codec::Avc => {
            let t = nal[0] & 0x1f;
            let vcl = (1..=5).contains(&t);
            NalInfo {
                vcl,
                first_slice: vcl && nal.len() > 1 && nal[1] & 0x80 != 0,
                starts_au: matches!(t, 6..=9 | 14..=18),
                param_set: matches!(t, 7 | 8),
                key: t == 5,
            }
        }
        Codec::Hevc => {
            let t = (nal[0] >> 1) & 0x3f;
            let vcl = t <= 31;
            NalInfo {
                vcl,
                first_slice: vcl && nal.len() > 2 && nal[2] & 0x80 != 0,
                starts_au: matches!(t, 32..=35 | 39 | 41..=44 | 48..=55),
                param_set: matches!(t, 32..=34),
                key: (16..=21).contains(&t),
            }
        }
    }
}

fn find_start(buf: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    while i + 3 <= buf.len() {
        if buf[i + 2] > 1 {
            i += 3;
            continue;
        }
        if buf[i] == 0 && buf[i + 1] == 0 && buf[i + 2] == 1 {
            if i > from && buf[i - 1] == 0 {
                return Some((i - 1, 4));
            }
            return Some((i, 3));
        }
        i += 1;
    }
    None
}

pub struct AnnexBSplitter {
    codec: Codec,
    #[allow(dead_code)]
    buf: Vec<u8>,
    #[allow(dead_code)]
    sc_len: usize,
    #[allow(dead_code)]
    header_done: bool,
    #[allow(dead_code)]
    cur: AccessUnit,
    #[allow(dead_code)]
    cur_has_vcl: bool,
}

fn append_nal_to_au(codec: Codec, nal: &[u8], out: &mut AccessUnit) -> bool {
    let mut end = nal.len();
    while end > 0 && nal[end - 1] == 0 {
        end -= 1;
    }
    let nal = &nal[..end];
    if nal.is_empty() {
        return false;
    }
    let info = classify(codec, nal);
    if info.param_set {
        let patched = match codec {
            Codec::Avc if (nal[0] & 0x1f) == 7 => patch_avc_sps(nal),
            Codec::Hevc if ((nal[0] >> 1) & 0x3f) == 33 => patch_hevc_sps(nal),
            _ => None,
        };
        let bytes = patched.as_deref().unwrap_or(nal);
        out.config.extend_from_slice(&START);
        out.config.extend_from_slice(bytes);
    } else {
        out.data.extend_from_slice(&START);
        out.data.extend_from_slice(nal);
    }
    if info.vcl && info.key {
        out.key = true;
    }
    info.vcl
}

impl AnnexBSplitter {
    pub fn new(codec: Codec) -> Self {
        Self {
            codec,
            buf: Vec::with_capacity(1 << 20),
            sc_len: 0,
            header_done: false,
            cur: AccessUnit::default(),
            cur_has_vcl: false,
        }
    }

    /// Parse a single aligned Access Unit in place without draining or allocating per-NAL Vecs.
    /// Returns `true` if `out` contains at least one VCL NAL.
    pub fn parse_au(&self, bytes: &[u8], out: &mut AccessUnit) -> bool {
        out.clear();
        let Some((mut pos, mut sc_len)) = find_start(bytes, 0) else {
            return false;
        };
        let mut has_vcl = false;
        loop {
            let nal_start = pos + sc_len;
            if nal_start >= bytes.len() {
                break;
            }
            match find_start(bytes, nal_start) {
                Some((next_pos, next_len)) => {
                    has_vcl |= append_nal_to_au(self.codec, &bytes[nal_start..next_pos], out);
                    pos = next_pos;
                    sc_len = next_len;
                }
                None => {
                    has_vcl |= append_nal_to_au(self.codec, &bytes[nal_start..], out);
                    break;
                }
            }
        }
        has_vcl
    }

    #[allow(dead_code)]
    pub fn push(&mut self, bytes: &[u8], out: &mut Vec<AccessUnit>) {
        self.buf.extend_from_slice(bytes);
        if self.sc_len == 0 {
            match find_start(&self.buf, 0) {
                Some((s, l)) => {
                    self.buf.drain(..s);
                    self.sc_len = l;
                    self.header_done = false;
                }
                None => {
                    let keep = self.buf.len().min(3);
                    let cut = self.buf.len() - keep;
                    self.buf.drain(..cut);
                    return;
                }
            }
        }
        loop {
            if !self.header_done {
                if self.buf.len() < self.sc_len + 3 {
                    return;
                }
                let hdr = [
                    self.buf[self.sc_len],
                    self.buf[self.sc_len + 1],
                    self.buf[self.sc_len + 2],
                ];
                let info = classify(self.codec, &hdr);
                if self.cur_has_vcl && (info.starts_au || info.first_slice) {
                    out.push(std::mem::take(&mut self.cur));
                    self.cur_has_vcl = false;
                }
                self.header_done = true;
            }

            match find_start(&self.buf, self.sc_len) {
                Some((next_sc, next_len)) => {
                    let nal = self.buf[self.sc_len..next_sc].to_vec();
                    self.append_nal(&nal);
                    self.buf.drain(..next_sc);
                    self.sc_len = next_len;
                    self.header_done = false;
                }
                None => return,
            }
        }
    }

    #[allow(dead_code)]
    pub fn flush_pending(&mut self, out: &mut Vec<AccessUnit>) {
        if self.sc_len > 0 && self.buf.len() > self.sc_len {
            let nal = self.buf[self.sc_len..].to_vec();
            if !self.header_done {
                let mut hdr = [0u8; 3];
                for (i, b) in nal.iter().take(3).enumerate() {
                    hdr[i] = *b;
                }
                let info = classify(self.codec, &hdr);
                if self.cur_has_vcl && (info.starts_au || info.first_slice) {
                    out.push(std::mem::take(&mut self.cur));
                    self.cur_has_vcl = false;
                }
            }
            self.append_nal(&nal);
            self.buf.clear();
            self.sc_len = 0;
            self.header_done = false;
        }
        if self.cur_has_vcl {
            out.push(std::mem::take(&mut self.cur));
            self.cur_has_vcl = false;
        }
    }

    #[allow(dead_code)]
    fn append_nal(&mut self, nal: &[u8]) {
        if append_nal_to_au(self.codec, nal, &mut self.cur) {
            self.cur_has_vcl = true;
        }
    }
}

struct BitReader {
    bits: Vec<u8>,
    pos: usize,
}

impl BitReader {
    fn from_ebsp(ebsp: &[u8]) -> Self {
        let mut rbsp = Vec::with_capacity(ebsp.len());
        let mut i = 0;
        while i < ebsp.len() {
            if i + 2 < ebsp.len() && ebsp[i] == 0 && ebsp[i + 1] == 0 && ebsp[i + 2] == 3 {
                rbsp.push(0);
                rbsp.push(0);
                i += 3;
            } else {
                rbsp.push(ebsp[i]);
                i += 1;
            }
        }
        let mut bits = Vec::with_capacity(rbsp.len() * 8);
        for b in rbsp {
            for shift in (0..8).rev() {
                bits.push((b >> shift) & 1);
            }
        }
        Self { bits, pos: 0 }
    }

    fn u(&mut self, n: usize) -> Option<u32> {
        if n > 32 || self.pos + n > self.bits.len() {
            return None;
        }
        let mut v = 0u32;
        for &bit in &self.bits[self.pos..self.pos + n] {
            v = (v << 1) | bit as u32;
        }
        self.pos += n;
        Some(v)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        if self.pos + n > self.bits.len() {
            return None;
        }
        self.pos += n;
        Some(())
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0usize;
        while *self.bits.get(self.pos)? == 0 {
            zeros += 1;
            self.pos += 1;
            if zeros > 31 {
                return None;
            }
        }
        self.pos += 1;
        let suffix = if zeros > 0 { self.u(zeros)? } else { 0 };
        Some(((1u32 << zeros) - 1).checked_add(suffix)?)
    }

    fn se(&mut self) -> Option<i32> {
        let v = self.ue()?;
        let mag = ((v + 1) >> 1) as i32;
        Some(if v & 1 != 0 { mag } else { -mag })
    }
}

fn push_ue(out: &mut Vec<u8>, val: u32) {
    let v = val as u64 + 1;
    let bit_len = 64 - v.leading_zeros() as usize;
    out.resize(out.len() + bit_len - 1, 0);
    for shift in (0..bit_len).rev() {
        out.push(((v >> shift) & 1) as u8);
    }
}

fn bits_to_ebsp(header: &[u8], mut bits: Vec<u8>, append_rbsp_stop: bool) -> Vec<u8> {
    if append_rbsp_stop {
        bits.push(1);
    }
    while bits.len() % 8 != 0 {
        bits.push(0);
    }
    let mut rbsp = Vec::with_capacity(bits.len() / 8);
    for chunk in bits.chunks_exact(8) {
        let mut b = 0u8;
        for &bit in chunk {
            b = (b << 1) | (bit & 1);
        }
        rbsp.push(b);
    }
    let mut out = Vec::with_capacity(header.len() + rbsp.len() + 4);
    out.extend_from_slice(header);
    let mut zeros = 0usize;
    for b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        out.push(b);
        if b == 0 {
            zeros += 1;
        } else {
            zeros = 0;
        }
    }
    out
}

fn skip_scaling_list(br: &mut BitReader, size: usize) -> Option<()> {
    let mut last = 8i32;
    let mut next = 8i32;
    for _ in 0..size {
        if next != 0 {
            let delta = br.se()?;
            next = (last + delta + 256) % 256;
        }
        last = if next == 0 { last } else { next };
    }
    Some(())
}

fn skip_hrd(br: &mut BitReader) -> Option<()> {
    let cpb_cnt = br.ue()? + 1;
    br.skip(8)?;
    for _ in 0..cpb_cnt {
        br.ue()?;
        br.ue()?;
        br.u(1)?;
    }
    br.skip(20)?;
    Some(())
}

/// Force H.264 SPS VUI `num_reorder_frames = 0` and `max_dec_frame_buffering = max(1, max_num_ref_frames)`.
/// Without this, Intel VA-API writes `max_dec_frame_buffering = 2` and Qualcomm Venus holds 1 frame (+16.7ms).
fn patch_avc_sps(nal: &[u8]) -> Option<Vec<u8>> {
    if nal.len() < 4 {
        return None;
    }
    let mut br = BitReader::from_ebsp(&nal[1..]);
    let profile_idc = br.u(8)?;
    br.skip(16)?; // constraint flags + level_idc
    br.ue()?; // seq_parameter_set_id
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        let chroma = br.ue()?;
        if chroma == 3 {
            br.u(1)?;
        }
        br.ue()?;
        br.ue()?;
        br.u(1)?;
        if br.u(1)? == 1 {
            let count = if chroma != 3 { 8 } else { 12 };
            for i in 0..count {
                if br.u(1)? == 1 {
                    skip_scaling_list(&mut br, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    br.ue()?; // log2_max_frame_num_minus4
    let poc_type = br.ue()?;
    if poc_type == 0 {
        br.ue()?;
    } else if poc_type == 1 {
        br.u(1)?;
        br.se()?;
        br.se()?;
        let n = br.ue()?;
        for _ in 0..n {
            br.se()?;
        }
    }
    let max_ref = br.ue()?.max(1);
    br.u(1)?; // gaps_in_frame_num_value_allowed_flag
    br.ue()?; // pic_width_in_mbs_minus1
    br.ue()?; // pic_height_in_map_units_minus1
    if br.u(1)? == 0 {
        br.u(1)?;
    }
    br.u(1)?; // direct_8x8_inference_flag
    if br.u(1)? == 1 {
        br.ue()?;
        br.ue()?;
        br.ue()?;
        br.ue()?;
    }

    let vui_flag_pos = br.pos;
    let vui_present = br.u(1)?;
    if vui_present == 0 {
        let mut out_bits = br.bits[..vui_flag_pos].to_vec();
        out_bits.push(1); // vui_parameters_present_flag = 1
        // aspect_ratio, overscan, video_signal, chroma_loc, timing, nal_hrd, vcl_hrd, pic_struct = 0 (8 zero bits)
        out_bits.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        out_bits.push(1); // bitstream_restriction_flag = 1
        out_bits.push(1); // motion_vectors_over_pic_boundaries_flag = 1
        push_ue(&mut out_bits, 0); // max_bytes_per_pic_denom
        push_ue(&mut out_bits, 0); // max_bits_per_mb_denom
        push_ue(&mut out_bits, 16); // log2_max_mv_length_horizontal
        push_ue(&mut out_bits, 16); // log2_max_mv_length_vertical
        push_ue(&mut out_bits, 0); // max_num_reorder_frames = 0
        push_ue(&mut out_bits, max_ref); // max_dec_frame_buffering
        return Some(bits_to_ebsp(&nal[..1], out_bits, true));
    }

    if br.u(1)? == 1 && br.u(8)? == 255 {
        br.skip(32)?;
    }
    if br.u(1)? == 1 {
        br.u(1)?;
    }
    if br.u(1)? == 1 {
        br.skip(4)?;
        if br.u(1)? == 1 {
            br.skip(24)?;
        }
    }
    if br.u(1)? == 1 {
        br.ue()?;
        br.ue()?;
    }
    if br.u(1)? == 1 {
        br.skip(65)?;
    }
    let nal_hrd = br.u(1)?;
    if nal_hrd == 1 {
        skip_hrd(&mut br)?;
    }
    let vcl_hrd = br.u(1)?;
    if vcl_hrd == 1 {
        skip_hrd(&mut br)?;
    }
    if nal_hrd == 1 || vcl_hrd == 1 {
        br.u(1)?;
    }
    br.u(1)?; // pic_struct_present_flag

    let bsr_pos = br.pos;
    let bsr = br.u(1)?;
    if bsr == 0 {
        let mut out_bits = br.bits[..bsr_pos].to_vec();
        out_bits.push(1); // bitstream_restriction_flag = 1
        out_bits.push(1); // motion_vectors_over_pic_boundaries_flag = 1
        push_ue(&mut out_bits, 0);
        push_ue(&mut out_bits, 0);
        push_ue(&mut out_bits, 16);
        push_ue(&mut out_bits, 16);
        push_ue(&mut out_bits, 0);
        push_ue(&mut out_bits, max_ref);
        return Some(bits_to_ebsp(&nal[..1], out_bits, true));
    }

    br.u(1)?; // motion_vectors_over_pic_boundaries_flag
    br.ue()?;
    br.ue()?;
    br.ue()?;
    br.ue()?;
    let reorder_pos = br.pos;
    let _old_reorder = br.ue()?;
    let _old_buf = br.ue()?;
    let mut out_bits = br.bits[..reorder_pos].to_vec();
    push_ue(&mut out_bits, 0);
    push_ue(&mut out_bits, max_ref);
    Some(bits_to_ebsp(&nal[..1], out_bits, true))
}

/// Force HEVC SPS `sps_max_num_reorder_pics = 0` and `sps_max_latency_increase_plus1 = 1` (`SpsMaxLatencyPictures = 0`).
fn patch_hevc_sps(nal: &[u8]) -> Option<Vec<u8>> {
    if nal.len() < 6 {
        return None;
    }
    let mut br = BitReader::from_ebsp(&nal[2..]);
    br.u(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = br.u(3)? as usize;
    if max_sub_layers_minus1 != 0 {
        return None;
    }
    br.u(1)?; // sps_temporal_id_nesting_flag
    br.skip(96)?; // profile_tier_level(1, 0) = 12 bytes = 96 bits
    br.ue()?; // sps_seq_parameter_set_id
    let chroma_format_idc = br.ue()?;
    if chroma_format_idc == 3 {
        br.u(1)?;
    }
    br.ue()?; // pic_width_in_luma_samples
    br.ue()?; // pic_height_in_luma_samples
    if br.u(1)? == 1 {
        br.ue()?;
        br.ue()?;
        br.ue()?;
        br.ue()?;
    }
    br.ue()?; // bit_depth_luma_minus8
    br.ue()?; // bit_depth_chroma_minus8
    br.ue()?; // log2_max_pic_order_cnt_lsb_minus4
    let _sub_layer_ordering = br.u(1)?;

    let ordering_pos = br.pos;
    let max_dec_pic_buffering_minus1 = br.ue()?;
    let _old_reorder = br.ue()?;
    let _old_latency = br.ue()?;
    let tail_pos = br.pos;

    let mut out_bits = br.bits[..ordering_pos].to_vec();
    push_ue(&mut out_bits, max_dec_pic_buffering_minus1);
    push_ue(&mut out_bits, 0); // sps_max_num_reorder_pics[0] = 0
    push_ue(&mut out_bits, 1); // sps_max_latency_increase_plus1[0] = 1 -> 0 latency pictures
    out_bits.extend_from_slice(&br.bits[tail_pos..]);
    Some(bits_to_ebsp(&nal[..2], out_bits, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_vah264_sps_buffering_to_one() {
        let raw = [
            0x27, 0x42, 0xc0, 0x2a, 0xab, 0x40, 0x3c, 0x01, 0x12, 0xf2, 0xff, 0xe0, 0x00, 0x20,
            0x00, 0x22, 0x00, 0x00, 0x03, 0x00, 0x02, 0x00, 0x00, 0x03, 0x00, 0xf1, 0x3b, 0x41,
            0x00, 0x85, 0xc0,
        ];
        let patched = patch_avc_sps(&raw).expect("should patch H.264 SPS");
        assert_ne!(patched.as_slice(), raw.as_slice());
        // Last byte changes 0b..._1_011_1000 (0x85, 0xc0 -> reorder=0, buf=2) to reorder=0, buf=1
        let repatched = patch_avc_sps(&patched).expect("idempotent re-patch");
        assert_eq!(patched, repatched);
    }

    #[test]
    fn patches_vah265_sps_zero_latency_pictures() {
        let raw = [
            0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00,
            0x00, 0x03, 0x00, 0x7b, 0xa0, 0x03, 0xc0, 0x80, 0x11, 0x07, 0xcb, 0xb2, 0xe4, 0x91,
            0xb6, 0xaf, 0xfc, 0x00, 0x04, 0x00, 0x04, 0x04, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00,
            0x00, 0x03, 0x00, 0xf0, 0x20,
        ];
        let patched = patch_hevc_sps(&raw).expect("should patch HEVC SPS");
        assert_ne!(patched.as_slice(), raw.as_slice());
        let repatched = patch_hevc_sps(&patched).expect("idempotent re-patch");
        assert_eq!(patched, repatched);
    }

    #[test]
    fn patches_nvenc_poc2_sps_cleanly() {
        let raw = [
            0x67, 0x42, 0xc0, 0x33, 0x95, 0x90, 0x06, 0x40, 0x79, 0xb0, 0x16, 0xa0, 0x20, 0x20,
            0x28, 0x00, 0x00, 0x1f, 0x40, 0x00, 0x1d, 0x4c, 0x04, 0x20,
        ];
        let patched = patch_avc_sps(&raw).expect("should patch NVENC poc_type=2 SPS");
        let repatched = patch_avc_sps(&patched).expect("idempotent re-patch");
        assert_eq!(patched, repatched);
    }

    #[test]
    fn parse_au_matches_push_and_reuses_capacity() {
        let mut avc_au = Vec::new();
        avc_au.extend_from_slice(&[0, 0, 0, 1]);
        avc_au.extend_from_slice(&[
            0x67, 0x42, 0xc0, 0x33, 0x95, 0x90, 0x06, 0x40, 0x79, 0xb0, 0x16, 0xa0, 0x20, 0x20,
            0x28, 0x00, 0x00, 0x1f, 0x40, 0x00, 0x1d, 0x4c, 0x04, 0x20,
        ]);
        avc_au.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]);
        avc_au.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21, 0x00]);

        let mut splitter = AnnexBSplitter::new(Codec::Avc);
        let mut pushed = Vec::new();
        splitter.push(&avc_au, &mut pushed);
        splitter.flush_pending(&mut pushed);
        assert_eq!(pushed.len(), 1);

        let mut parsed = AccessUnit::default();
        assert!(splitter.parse_au(&avc_au, &mut parsed));
        assert_eq!(parsed.config, pushed[0].config);
        assert_eq!(parsed.data, pushed[0].data);
        assert_eq!(parsed.key, pushed[0].key);

        let hevc_au = [
            0, 0, 0, 1, 0x40, 0x01, 0x0c, 0x01,
            0, 0, 0, 1, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00,
            0x03, 0x00, 0x00, 0x03, 0x00, 0x7b, 0xa0, 0x03, 0xc0, 0x80, 0x11, 0x07, 0xcb, 0xb2,
            0xe4, 0x91, 0xb6, 0xaf, 0xfc, 0x00, 0x04, 0x00, 0x04, 0x04, 0x00, 0x00, 0x03, 0x00,
            0x04, 0x00, 0x00, 0x03, 0x00, 0xf0, 0x20,
            0, 0, 0, 1, 0x44, 0x01, 0xc1, 0x72,
            0, 0, 0, 1, 0x26, 0x01, 0xaf, 0x08,
        ];
        let mut hevc_splitter = AnnexBSplitter::new(Codec::Hevc);
        let mut hevc_pushed = Vec::new();
        hevc_splitter.push(&hevc_au, &mut hevc_pushed);
        hevc_splitter.flush_pending(&mut hevc_pushed);
        assert_eq!(hevc_pushed.len(), 1);

        let cap_before = parsed.data.capacity().max(128);
        parsed.data.reserve(cap_before);
        let ptr_cap = parsed.data.capacity();
        assert!(hevc_splitter.parse_au(&hevc_au, &mut parsed));
        assert_eq!(parsed.config, hevc_pushed[0].config);
        assert_eq!(parsed.data, hevc_pushed[0].data);
        assert_eq!(parsed.key, hevc_pushed[0].key);
        assert!(parsed.data.capacity() >= ptr_cap);
    }
}

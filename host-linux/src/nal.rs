#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Avc,
    Hevc,
}

impl Codec {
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
    buf: Vec<u8>,
    sc_len: usize,
    header_done: bool,
    cur: AccessUnit,
    cur_has_vcl: bool,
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

            match find_start(&self.buf, self.sc_len + 1) {
                Some((next_sc, next_len)) => {
                    let nal = self.buf[self.sc_len..next_sc].to_vec();
                    self.buf.drain(..next_sc);
                    self.sc_len = next_len;
                    self.header_done = false;
                    if !nal.is_empty() {
                        self.append_nal(&nal);
                    }
                }
                None => return,
            }
        }
    }

    fn append_nal(&mut self, nal: &[u8]) {
        let info = classify(self.codec, nal);
        if info.param_set {
            self.cur.config.extend_from_slice(&START);
            self.cur.config.extend_from_slice(nal);
        } else {
            self.cur.data.extend_from_slice(&START);
            self.cur.data.extend_from_slice(nal);
        }
        if info.vcl {
            self.cur_has_vcl = true;
            if info.key {
                self.cur.key = true;
            }
        }
    }

    pub fn flush(&mut self, out: &mut Vec<AccessUnit>) {
        if self.sc_len > 0 && self.buf.len() > self.sc_len {
            let nal = self.buf[self.sc_len..].to_vec();
            if !nal.is_empty() {
                self.append_nal(&nal);
            }
        }
        if self.cur_has_vcl {
            out.push(std::mem::take(&mut self.cur));
            self.cur_has_vcl = false;
        }
        self.buf.clear();
        self.sc_len = 0;
        self.header_done = false;
    }
}

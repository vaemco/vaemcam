use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const MAX_PREVIEW_EDGE: usize = 960;
const PREVIEW_INTERVAL: Duration = Duration::from_millis(50);
const PREVIEW_INTERVAL_LOW_POWER: Duration = Duration::from_millis(100);

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Rotation {
    pub fn degrees(self) -> u16 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Deg0 => "0°",
            Self::Deg90 => "90°",
            Self::Deg180 => "180°",
            Self::Deg270 => "270°",
        }
    }

    pub fn is_quarter_turn(self) -> bool {
        matches!(self, Self::Deg90 | Self::Deg270)
    }

    #[cfg(test)]
    pub fn next_cw(self) -> Self {
        match self {
            Self::Deg0 => Self::Deg90,
            Self::Deg90 => Self::Deg180,
            Self::Deg180 => Self::Deg270,
            Self::Deg270 => Self::Deg0,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VideoTransform {
    pub rotation: Rotation,
    pub mirror_h: bool,
    pub flip_v: bool,
}

impl Default for VideoTransform {
    fn default() -> Self {
        Self {
            rotation: Rotation::Deg180,
            mirror_h: false,
            flip_v: false,
        }
    }
}

impl VideoTransform {
    #[cfg(test)]
    pub fn is_identity(self) -> bool {
        self.rotation == Rotation::Deg0 && !self.mirror_h && !self.flip_v
    }

    pub fn is_default_orientation(self) -> bool {
        self == Self::default()
    }

    pub fn is_quarter_turn(self) -> bool {
        self.rotation.is_quarter_turn()
    }

    /// Returns `(flip_h, flip_v)` to apply to NV12 frames after any FFmpeg
    /// `transpose=1` (90 deg CW). XORing with `rot180` maps user-facing
    /// post-rotation mirror/flip cleanly for 180 and 270 deg rotations.
    pub fn effective_flips(self) -> (bool, bool) {
        let rot180 = matches!(self.rotation, Rotation::Deg180 | Rotation::Deg270);
        (self.mirror_h ^ rot180, self.flip_v ^ rot180)
    }

    /// Returns the matching FFmpeg `transpose_cuda=dir=...` parameter, or `None`
    /// when the transform is the identity orientation.
    pub fn cuda_transpose_dir(self) -> Option<&'static str> {
        let (eff_h, eff_v) = self.effective_flips();
        if self.is_quarter_turn() {
            match (eff_h, eff_v) {
                (false, false) => Some("clock"),
                (true, false) => Some("cclock_flip"),
                (false, true) => Some("clock_flip"),
                (true, true) => Some("cclock"),
            }
        } else {
            match (eff_h, eff_v) {
                (false, false) => None,
                (true, false) => Some("hflip"),
                (false, true) => Some("vflip"),
                (true, true) => Some("reversal"),
            }
        }
    }

    pub fn to_bits(self) -> u8 {
        let rot = match self.rotation {
            Rotation::Deg0 => 0,
            Rotation::Deg90 => 1,
            Rotation::Deg180 => 2,
            Rotation::Deg270 => 3,
        };
        rot | (u8::from(self.mirror_h) << 2) | (u8::from(self.flip_v) << 3)
    }

    pub fn from_bits(bits: u8) -> Self {
        let rotation = match bits & 0b11 {
            1 => Rotation::Deg90,
            2 => Rotation::Deg180,
            3 => Rotation::Deg270,
            _ => Rotation::Deg0,
        };
        Self {
            rotation,
            mirror_h: (bits & 0b0100) != 0,
            flip_v: (bits & 0b1000) != 0,
        }
    }
}

pub struct TransformState(AtomicU8);

impl Default for TransformState {
    fn default() -> Self {
        Self(AtomicU8::new(VideoTransform::default().to_bits()))
    }
}

impl TransformState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self) -> VideoTransform {
        VideoTransform::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub fn set(&self, t: VideoTransform) {
        self.0.store(t.to_bits(), Ordering::Relaxed);
    }
}

/// Optional chroma-focused 3D denoising applied inside FFmpeg via `hqdn3d`.
/// Defaults to `Off` so native camera texture passes through untouched.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DenoiseLevel {
    #[default]
    Off,
    Low,
    Medium,
    High,
}

impl DenoiseLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Returns a conservative `hqdn3d` filter specification that suppresses
    /// color noise while preserving fine luma texture, or `None` when off.
    pub fn ffmpeg_hqdn3d(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::Low => Some("hqdn3d=0.6:3.0:1.2:4.0"),
            Self::Medium => Some("hqdn3d=1.2:4.8:2.4:6.5"),
            Self::High => Some("hqdn3d=2.0:7.0:3.5:9.0"),
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        if s.eq_ignore_ascii_case("low") {
            Self::Low
        } else if s.eq_ignore_ascii_case("medium") {
            Self::Medium
        } else if s.eq_ignore_ascii_case("high") {
            Self::High
        } else {
            Self::Off
        }
    }

    pub fn to_bits(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Low => 1,
            Self::Medium => 2,
            Self::High => 3,
        }
    }

    pub fn from_bits(bits: u8) -> Self {
        match bits {
            1 => Self::Low,
            2 => Self::Medium,
            3 => Self::High,
            _ => Self::Off,
        }
    }
}

#[derive(Default)]
pub struct DenoiseState(AtomicU8);

impl DenoiseState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self) -> DenoiseLevel {
        DenoiseLevel::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub fn set(&self, level: DenoiseLevel) {
        self.0.store(level.to_bits(), Ordering::Relaxed);
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ImageGrade {
    pub brightness: f32, // -0.5..=0.5, default 0.0
    pub contrast: f32,   // 0.5..=1.8, default 1.0
    pub saturation: f32, // 0.0..=2.0, default 1.0
    pub warmth: f32,     // -0.5..=0.5, default 0.0
    pub gamma: f32,      // 0.6..=1.6, default 1.0
}

impl Default for ImageGrade {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            warmth: 0.0,
            gamma: 1.0,
        }
    }
}

#[derive(Copy, Clone, Debug)]
pub struct GradeLuts {
    pub y: [u8; 256],
    pub u: [u8; 256],
    pub v: [u8; 256],
}

impl ImageGrade {
    pub fn is_neutral(self) -> bool {
        self.brightness.abs() < 1e-3
            && (self.contrast - 1.0).abs() < 1e-3
            && (self.saturation - 1.0).abs() < 1e-3
            && self.warmth.abs() < 1e-3
            && (self.gamma - 1.0).abs() < 1e-3
    }

    pub fn build_luts(self) -> GradeLuts {
        let brightness = self.brightness.clamp(-0.5, 0.5);
        let contrast = self.contrast.clamp(0.5, 1.8);
        let saturation = self.saturation.clamp(0.0, 2.0);
        let warmth = self.warmth.clamp(-0.5, 0.5);
        let inv_gamma = 1.0 / self.gamma.clamp(0.6, 1.6);

        let mut y = [0u8; 256];
        let mut u = [0u8; 256];
        let mut v = [0u8; 256];

        for (i, ((yo, uo), vo)) in y.iter_mut().zip(u.iter_mut()).zip(v.iter_mut()).enumerate() {
            let val = i as f32;
            let yf = ((val - 16.0) / 219.0).clamp(0.0, 1.0);
            let yg = yf.powf(inv_gamma);
            let yc = (yg - 0.5) * contrast + 0.5 + brightness;
            *yo = (16.0 + yc.clamp(0.0, 1.0) * 219.0).round() as u8;

            let c = val - 128.0;
            *uo = (128.0 + c * saturation - warmth * 24.0)
                .round()
                .clamp(16.0, 240.0) as u8;
            *vo = (128.0 + c * saturation + warmth * 24.0)
                .round()
                .clamp(16.0, 240.0) as u8;
        }

        GradeLuts { y, u, v }
    }
}

struct GradeInner {
    grade: ImageGrade,
    luts: GradeLuts,
}

pub struct GradeState {
    is_neutral: AtomicBool,
    inner: Mutex<GradeInner>,
}

impl Default for GradeState {
    fn default() -> Self {
        Self::new()
    }
}

impl GradeState {
    pub fn new() -> Self {
        let grade = ImageGrade::default();
        Self {
            is_neutral: AtomicBool::new(true),
            inner: Mutex::new(GradeInner {
                grade,
                luts: grade.build_luts(),
            }),
        }
    }

    pub fn is_neutral(&self) -> bool {
        self.is_neutral.load(Ordering::Acquire)
    }

    pub fn get(&self) -> ImageGrade {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .grade
    }

    pub fn set(&self, grade: ImageGrade) {
        let luts = grade.build_luts();
        let neutral = grade.is_neutral();
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.grade = grade;
        inner.luts = luts;
        self.is_neutral.store(neutral, Ordering::Release);
    }

    pub fn apply_in_place(&self, nv12: &mut [u8], width: usize, height: usize) {
        if self.is_neutral() {
            return;
        }
        let Some(y_len) = width.checked_mul(height) else {
            return;
        };
        let Some(total) = y_len.checked_add(y_len / 2) else {
            return;
        };
        if nv12.len() < total || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return;
        }
        // Copy 768 bytes of LUTs and release the mutex immediately so UI updates never block.
        let luts = self
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .luts;
        let (y_plane, uv_plane) = nv12[..total].split_at_mut(y_len);
        let (y_chunks, y_rem) = y_plane.as_chunks_mut::<8>();
        for chunk in y_chunks {
            chunk[0] = luts.y[usize::from(chunk[0])];
            chunk[1] = luts.y[usize::from(chunk[1])];
            chunk[2] = luts.y[usize::from(chunk[2])];
            chunk[3] = luts.y[usize::from(chunk[3])];
            chunk[4] = luts.y[usize::from(chunk[4])];
            chunk[5] = luts.y[usize::from(chunk[5])];
            chunk[6] = luts.y[usize::from(chunk[6])];
            chunk[7] = luts.y[usize::from(chunk[7])];
        }
        for p in y_rem {
            *p = luts.y[usize::from(*p)];
        }
        let (uv_chunks, uv_rem) = uv_plane.as_chunks_mut::<8>();
        for chunk in uv_chunks {
            chunk[0] = luts.u[usize::from(chunk[0])];
            chunk[1] = luts.v[usize::from(chunk[1])];
            chunk[2] = luts.u[usize::from(chunk[2])];
            chunk[3] = luts.v[usize::from(chunk[3])];
            chunk[4] = luts.u[usize::from(chunk[4])];
            chunk[5] = luts.v[usize::from(chunk[5])];
            chunk[6] = luts.u[usize::from(chunk[6])];
            chunk[7] = luts.v[usize::from(chunk[7])];
        }
        for pair in uv_rem.as_chunks_mut::<2>().0 {
            pair[0] = luts.u[usize::from(pair[0])];
            pair[1] = luts.v[usize::from(pair[1])];
        }
    }
}

pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub seq: u64,
}

pub struct PreviewHub {
    enabled: AtomicBool,
    window_visible: AtomicBool,
    low_power: AtomicBool,
    seq: AtomicU64,
    latest: Mutex<Option<PreviewFrame>>,
    last_converted: Mutex<Option<Instant>>,
}

impl Default for PreviewHub {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewHub {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            window_visible: AtomicBool::new(true),
            low_power: AtomicBool::new(false),
            seq: AtomicU64::new(0),
            latest: Mutex::new(None),
            last_converted: Mutex::new(None),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Release);
        if !on {
            self.clear();
        }
    }

    pub fn set_window_visible(&self, visible: bool) {
        self.window_visible.store(visible, Ordering::Release);
        if !visible {
            self.clear();
        }
    }

    pub fn set_low_power(&self, low: bool) {
        self.low_power.store(low, Ordering::Release);
    }

    pub fn is_active(&self) -> bool {
        self.is_enabled() && self.window_visible.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub fn latest_seq(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    pub fn publish_nv12(&self, nv12: &[u8], src_w: usize, src_h: usize) {
        let Some(y_len) = src_w.checked_mul(src_h) else {
            return;
        };
        let Some(total) = y_len.checked_add(y_len / 2) else {
            return;
        };
        if !self.is_active() || src_w < 2 || src_h < 2 || nv12.len() < total {
            return;
        }
        let interval = if self.low_power.load(Ordering::Relaxed) {
            PREVIEW_INTERVAL_LOW_POWER
        } else {
            PREVIEW_INTERVAL
        };
        let now = Instant::now();
        {
            let last = self
                .last_converted
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if last.is_some_and(|prev| now.duration_since(prev) < interval) {
                return;
            }
        }
        // Convert outside mutex locks so the UI never blocks on color conversion.
        let mut bgra = Vec::new();
        let (width, height) = nv12_to_preview_bgra(&nv12[..total], src_w, src_h, &mut bgra);
        if width == 0 || height == 0 || !self.is_active() {
            return;
        }
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let mut last = self
            .last_converted
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Re-check under lock so disabling or hiding mid-conversion does not store a stale frame.
        if !self.is_active() {
            return;
        }
        let seq = self.seq.fetch_add(1, Ordering::AcqRel) + 1;
        *latest = Some(PreviewFrame {
            width,
            height,
            bgra,
            seq,
        });
        *last = Some(now);
    }

    pub fn take_if_newer(&self, seen_seq: u64) -> Option<PreviewFrame> {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        if latest.as_ref().is_some_and(|frame| frame.seq > seen_seq) {
            latest.take()
        } else {
            None
        }
    }

    #[cfg(test)]
    pub fn has_frame(&self) -> bool {
        self.latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    pub fn clear(&self) {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let mut last = self
            .last_converted
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *latest = None;
        *last = None;
        self.seq.fetch_add(1, Ordering::AcqRel);
    }
}

pub fn apply_nv12(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    height: usize,
    flip_h: bool,
    flip_v: bool,
) {
    let Some(y_len) = width.checked_mul(height) else {
        return;
    };
    let uv_len = y_len / 2;
    let Some(total) = y_len.checked_add(uv_len) else {
        return;
    };
    if src.len() < total
        || dst.len() < total
        || !width.is_multiple_of(2)
        || !height.is_multiple_of(2)
    {
        return;
    }
    if !flip_h && !flip_v {
        dst[..total].copy_from_slice(&src[..total]);
        return;
    }

    let (src_y, src_uv) = src[..total].split_at(y_len);
    let (dst_y, dst_uv) = dst[..total].split_at_mut(y_len);
    for row in 0..height {
        let src_row = if flip_v { height - 1 - row } else { row };
        let s = &src_y[src_row * width..(src_row + 1) * width];
        let d = &mut dst_y[row * width..(row + 1) * width];
        if flip_h {
            for (dp, &sp) in d.iter_mut().zip(s.iter().rev()) {
                *dp = sp;
            }
        } else {
            d.copy_from_slice(s);
        }
    }

    // Reverse UV rows in 2-byte chunks so interleaved [U, V] order is preserved.
    let uv_rows = height / 2;
    for row in 0..uv_rows {
        let src_row = if flip_v { uv_rows - 1 - row } else { row };
        let s = &src_uv[src_row * width..(src_row + 1) * width];
        let d = &mut dst_uv[row * width..(row + 1) * width];
        if flip_h {
            for (dp, sp) in d
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(s.as_chunks::<2>().0.iter().rev())
            {
                *dp = *sp;
            }
        } else {
            d.copy_from_slice(s);
        }
    }
}

pub fn preview_dimensions(src_w: usize, src_h: usize) -> (usize, usize) {
    if src_w < 2 || src_h < 2 {
        return (0, 0);
    }
    let max_dim = src_w.max(src_h);
    if max_dim <= MAX_PREVIEW_EDGE {
        return (src_w & !1, src_h & !1);
    }
    if src_w >= src_h {
        let dst_w = MAX_PREVIEW_EDGE;
        let dst_h = ((src_h * dst_w + src_w / 2) / src_w).max(2) & !1;
        (dst_w, dst_h)
    } else {
        let dst_h = MAX_PREVIEW_EDGE;
        let dst_w = ((src_w * dst_h + src_h / 2) / src_h).max(2) & !1;
        (dst_w, dst_h)
    }
}

/// Converts BT.709 limited-range YUV (Y: 16..=235, U/V: 16..=240) to BGRA bytes
/// for GPUI 0.3.0 `RenderImage` (`DXGI_FORMAT_B8G8R8A8_UNORM`). Signed `y - 16`
/// preserves footroom accuracy to match FFmpeg's limited-range conversion.
#[inline]
fn bt709_to_bgra(y: i32, u: i32, v: i32, out: &mut [u8]) {
    let c = y - 16;
    let d = u - 128;
    let e = v - 128;
    out[0] = ((298 * c + 541 * d + 128) >> 8).clamp(0, 255) as u8;
    out[1] = ((298 * c - 55 * d - 136 * e + 128) >> 8).clamp(0, 255) as u8;
    out[2] = ((298 * c + 459 * e + 128) >> 8).clamp(0, 255) as u8;
    out[3] = 255;
}

/// Converts an NV12 frame into a crisp BT.709 BGRA preview buffer up to
/// `MAX_PREVIEW_EDGE` pixels on the longest edge (1:1 when smaller or equal).
pub fn nv12_to_preview_bgra(
    nv12: &[u8],
    src_w: usize,
    src_h: usize,
    out_bgra: &mut Vec<u8>,
) -> (u32, u32) {
    let (dst_w, dst_h) = preview_dimensions(src_w, src_h);
    if dst_w == 0 || dst_h == 0 || !src_w.is_multiple_of(2) || !src_h.is_multiple_of(2) {
        out_bgra.clear();
        return (0, 0);
    }
    let Some(y_len) = src_w.checked_mul(src_h) else {
        out_bgra.clear();
        return (0, 0);
    };
    let Some(total) = y_len.checked_add(y_len / 2) else {
        out_bgra.clear();
        return (0, 0);
    };
    if nv12.len() < total {
        out_bgra.clear();
        return (0, 0);
    }

    out_bgra.clear();
    out_bgra.resize(dst_w * dst_h * 4, 0);
    let (y_plane, uv_plane) = nv12[..total].split_at(y_len);

    if dst_w == src_w && dst_h == src_h {
        for py in 0..dst_h {
            let y_row = &y_plane[py * src_w..(py + 1) * src_w];
            let uv_row = &uv_plane[(py >> 1) * src_w..((py >> 1) + 1) * src_w];
            let dst_row = &mut out_bgra[py * dst_w * 4..(py + 1) * dst_w * 4];
            for px in 0..dst_w {
                let cx = px & !1;
                bt709_to_bgra(
                    i32::from(y_row[px]),
                    i32::from(uv_row[cx]),
                    i32::from(uv_row[cx + 1]),
                    &mut dst_row[px * 4..px * 4 + 4],
                );
            }
        }
        return (dst_w as u32, dst_h as u32);
    }

    // Fast exact integer decimation (e.g. 1920x1080 -> 960x540, 3840x2160 -> 960x540).
    let step = src_w / dst_w;
    if step >= 2 && src_w == dst_w * step && src_h == dst_h * step {
        for py in 0..dst_h {
            let sy = py * step;
            let y_row = &y_plane[sy * src_w..(sy + 1) * src_w];
            let uv_row = &uv_plane[(sy >> 1) * src_w..((sy >> 1) + 1) * src_w];
            let dst_row = &mut out_bgra[py * dst_w * 4..(py + 1) * dst_w * 4];
            for px in 0..dst_w {
                let sx = px * step;
                let cx = sx & !1;
                bt709_to_bgra(
                    i32::from(y_row[sx]),
                    i32::from(uv_row[cx]),
                    i32::from(uv_row[cx + 1]),
                    &mut dst_row[px * 4..px * 4 + 4],
                );
            }
        }
        return (dst_w as u32, dst_h as u32);
    }

    // Crisp fixed-point bilinear downsampling (keeps edges sharp without 2x2 box blur).
    let src_cw = src_w / 2;
    let src_ch = src_h / 2;
    let x_step = ((src_w as u64) << 16) / (dst_w as u64);
    let y_step = ((src_h as u64) << 16) / (dst_h as u64);
    let max_y = (src_h - 1) as u64;
    let max_x = (src_w - 1) as u64;

    let mut x_coords: Vec<(usize, usize, i32)> = Vec::with_capacity(dst_w);
    let mut cx_coords: Vec<(usize, usize, i32)> = Vec::with_capacity(dst_w);
    for px in 0..dst_w {
        let pos = ((px as u64 * x_step) + (x_step >> 1)).saturating_sub(32768);
        let x0 = ((pos >> 16).min(max_x)) as usize;
        let x1 = (x0 + 1).min(src_w - 1);
        let fx = ((pos & 0xFFFF) >> 8) as i32;
        x_coords.push((x0, x1, fx));

        let cpos = pos >> 1;
        let cx0 = ((cpos >> 16).min((src_cw - 1) as u64)) as usize;
        let cx1 = (cx0 + 1).min(src_cw - 1);
        let cfx = ((cpos & 0xFFFF) >> 8) as i32;
        cx_coords.push((cx0 * 2, cx1 * 2, cfx));
    }

    for py in 0..dst_h {
        let pos = ((py as u64 * y_step) + (y_step >> 1)).saturating_sub(32768);
        let y0 = ((pos >> 16).min(max_y)) as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = ((pos & 0xFFFF) >> 8) as i32;
        let inv_fy = 256 - fy;

        let cpos = pos >> 1;
        let cy0 = ((cpos >> 16).min((src_ch - 1) as u64)) as usize;
        let cy1 = (cy0 + 1).min(src_ch - 1);
        let cfy = ((cpos & 0xFFFF) >> 8) as i32;
        let inv_cfy = 256 - cfy;

        let y_row0 = &y_plane[y0 * src_w..(y0 + 1) * src_w];
        let y_row1 = &y_plane[y1 * src_w..(y1 + 1) * src_w];
        let uv_row0 = &uv_plane[cy0 * src_w..(cy0 + 1) * src_w];
        let uv_row1 = &uv_plane[cy1 * src_w..(cy1 + 1) * src_w];
        let dst_row = &mut out_bgra[py * dst_w * 4..(py + 1) * dst_w * 4];

        for px in 0..dst_w {
            let (x0, x1, fx) = x_coords[px];
            let inv_fx = 256 - fx;
            let yt = i32::from(y_row0[x0]) * inv_fx + i32::from(y_row0[x1]) * fx;
            let yb = i32::from(y_row1[x0]) * inv_fx + i32::from(y_row1[x1]) * fx;
            let y = (yt * inv_fy + yb * fy + 32768) >> 16;

            let (cx0, cx1, cfx) = cx_coords[px];
            let inv_cfx = 256 - cfx;
            let ut = i32::from(uv_row0[cx0]) * inv_cfx + i32::from(uv_row0[cx1]) * cfx;
            let ub = i32::from(uv_row1[cx0]) * inv_cfx + i32::from(uv_row1[cx1]) * cfx;
            let u = (ut * inv_cfy + ub * cfy + 32768) >> 16;

            let vt = i32::from(uv_row0[cx0 + 1]) * inv_cfx + i32::from(uv_row0[cx1 + 1]) * cfx;
            let vb = i32::from(uv_row1[cx0 + 1]) * inv_cfx + i32::from(uv_row1[cx1 + 1]) * cfx;
            let v = (vt * inv_cfy + vb * cfy + 32768) >> 16;

            bt709_to_bgra(y, u, v, &mut dst_row[px * 4..px * 4 + 4]);
        }
    }

    (dst_w as u32, dst_h as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill_nv12(w: usize, h: usize, y: u8, u: u8, v: u8) -> Vec<u8> {
        let y_len = w * h;
        let mut frame = vec![y; y_len + y_len / 2];
        for pair in frame[y_len..].as_chunks_mut::<2>().0 {
            pair[0] = u;
            pair[1] = v;
        }
        frame
    }

    #[test]
    fn rotation_helpers_match_contract() {
        assert_eq!(Rotation::Deg0.degrees(), 0);
        assert_eq!(Rotation::Deg90.degrees(), 90);
        assert_eq!(Rotation::Deg180.degrees(), 180);
        assert_eq!(Rotation::Deg270.degrees(), 270);
        assert_eq!(Rotation::Deg0.label(), "0°");
        assert_eq!(Rotation::Deg90.label(), "90°");
        assert_eq!(Rotation::Deg180.label(), "180°");
        assert_eq!(Rotation::Deg270.label(), "270°");
        assert!(!Rotation::Deg0.is_quarter_turn());
        assert!(Rotation::Deg90.is_quarter_turn());
        assert!(!Rotation::Deg180.is_quarter_turn());
        assert!(Rotation::Deg270.is_quarter_turn());
        assert_eq!(Rotation::Deg0.next_cw(), Rotation::Deg90);
        assert_eq!(Rotation::Deg90.next_cw(), Rotation::Deg180);
        assert_eq!(Rotation::Deg180.next_cw(), Rotation::Deg270);
        assert_eq!(Rotation::Deg270.next_cw(), Rotation::Deg0);
    }

    #[test]
    fn video_transform_bit_round_trip_and_cuda_transpose_mapping() {
        let rotations = [
            Rotation::Deg0,
            Rotation::Deg90,
            Rotation::Deg180,
            Rotation::Deg270,
        ];
        for rotation in rotations {
            for mirror_h in [false, true] {
                for flip_v in [false, true] {
                    let t = VideoTransform {
                        rotation,
                        mirror_h,
                        flip_v,
                    };
                    assert_eq!(VideoTransform::from_bits(t.to_bits()), t);
                    assert_eq!(
                        t.is_identity(),
                        rotation == Rotation::Deg0 && !mirror_h && !flip_v
                    );
                    assert_eq!(t.is_quarter_turn(), rotation.is_quarter_turn());
                    assert_eq!(
                        t.cuda_transpose_dir().is_none(),
                        !t.is_quarter_turn() && t.effective_flips() == (false, false)
                    );
                }
            }
        }
        assert_eq!(
            VideoTransform {
                rotation: Rotation::Deg180,
                mirror_h: false,
                flip_v: false,
            }
            .cuda_transpose_dir(),
            Some("reversal")
        );
        assert_eq!(
            VideoTransform {
                rotation: Rotation::Deg90,
                mirror_h: false,
                flip_v: false,
            }
            .cuda_transpose_dir(),
            Some("clock")
        );
        assert_eq!(
            VideoTransform {
                rotation: Rotation::Deg90,
                mirror_h: true,
                flip_v: false,
            }
            .cuda_transpose_dir(),
            Some("cclock_flip")
        );
        assert_eq!(
            VideoTransform {
                rotation: Rotation::Deg90,
                mirror_h: false,
                flip_v: true,
            }
            .cuda_transpose_dir(),
            Some("clock_flip")
        );
        assert_eq!(
            VideoTransform {
                rotation: Rotation::Deg270,
                mirror_h: false,
                flip_v: false,
            }
            .cuda_transpose_dir(),
            Some("cclock")
        );
    }

    #[test]
    fn effective_flips_truth_table() {
        let rotations = [
            (Rotation::Deg0, false),
            (Rotation::Deg90, false),
            (Rotation::Deg180, true),
            (Rotation::Deg270, true),
        ];
        for (rotation, rot180) in rotations {
            for mirror_h in [false, true] {
                for flip_v in [false, true] {
                    let t = VideoTransform {
                        rotation,
                        mirror_h,
                        flip_v,
                    };
                    assert_eq!(t.effective_flips(), (mirror_h ^ rot180, flip_v ^ rot180));
                }
            }
        }
    }

    #[test]
    fn apply_nv12_transforms_4x4_and_preserves_uv_order() {
        let src: [u8; 24] = [
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 100, 200, 101, 201, 102, 202,
            103, 203,
        ];
        let mut dst = [0u8; 24];

        apply_nv12(&src, &mut dst, 4, 4, false, false);
        assert_eq!(dst, src);

        apply_nv12(&src, &mut dst, 4, 4, true, false);
        assert_eq!(
            dst,
            [
                4, 3, 2, 1, 8, 7, 6, 5, 12, 11, 10, 9, 16, 15, 14, 13, 101, 201, 100, 200, 103,
                203, 102, 202,
            ]
        );

        apply_nv12(&src, &mut dst, 4, 4, false, true);
        assert_eq!(
            dst,
            [
                13, 14, 15, 16, 9, 10, 11, 12, 5, 6, 7, 8, 1, 2, 3, 4, 102, 202, 103, 203, 100,
                200, 101, 201,
            ]
        );

        apply_nv12(&src, &mut dst, 4, 4, true, true);
        assert_eq!(
            dst,
            [
                16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 103, 203, 102, 202, 101,
                201, 100, 200,
            ]
        );
    }

    #[test]
    fn preview_dimensions_keep_native_up_to_960() {
        assert_eq!(preview_dimensions(960, 540), (960, 540));
        assert_eq!(preview_dimensions(1280, 720), (960, 540));
        assert_eq!(preview_dimensions(1920, 1080), (960, 540));
        assert_eq!(preview_dimensions(3840, 2160), (960, 540));
        assert_eq!(preview_dimensions(1080, 1920), (540, 960));
        assert_eq!(preview_dimensions(640, 360), (640, 360));
    }

    #[test]
    fn nv12_to_preview_bgra_colors_and_dynamic_sizes() {
        let mut bgra = Vec::new();
        let (pw, ph) = nv12_to_preview_bgra(&fill_nv12(16, 16, 16, 128, 128), 16, 16, &mut bgra);
        assert_eq!((pw, ph), (16, 16));
        assert_eq!(bgra.len(), 16 * 16 * 4);
        assert_eq!(&bgra[..4], &[0, 0, 0, 255]);

        let (pw, ph) = nv12_to_preview_bgra(&fill_nv12(16, 16, 235, 128, 128), 16, 16, &mut bgra);
        assert_eq!((pw, ph), (16, 16));
        assert_eq!(&bgra[..4], &[255, 255, 255, 255]);

        nv12_to_preview_bgra(&fill_nv12(16, 16, 81, 90, 240), 16, 16, &mut bgra);
        assert!(bgra[2] > bgra[1] && bgra[1] > bgra[0]);
        assert_eq!(bgra[3], 255);

        nv12_to_preview_bgra(&fill_nv12(16, 16, 41, 240, 110), 16, 16, &mut bgra);
        assert!(bgra[0] > bgra[1] && bgra[1] > bgra[2]);
        assert_eq!(bgra[3], 255);

        // Exact 2x integer decimation: 1920x1080 -> 960x540.
        let (dw, dh) =
            nv12_to_preview_bgra(&fill_nv12(1920, 1080, 200, 128, 128), 1920, 1080, &mut bgra);
        assert_eq!((dw, dh), (960, 540));
        assert_eq!(bgra.len(), 960 * 540 * 4);
        assert!((212..=216).contains(&bgra[0]));
        assert_eq!(bgra[3], 255);

        // Exact 4x integer decimation: 3840x2160 -> 960x540.
        let (uw, uh) =
            nv12_to_preview_bgra(&fill_nv12(3840, 2160, 200, 128, 128), 3840, 2160, &mut bgra);
        assert_eq!((uw, uh), (960, 540));
        assert_eq!(bgra.len(), 960 * 540 * 4);
        assert!((212..=216).contains(&bgra[0]));
        assert_eq!(bgra[3], 255);

        // Footroom luma (Y < 16) uses signed (Y - 16) to match FFmpeg BT.709 limited-range output.
        nv12_to_preview_bgra(&fill_nv12(16, 16, 6, 219, 94), 16, 16, &mut bgra);
        assert_eq!(&bgra[..4], &[181, 0, 0, 255]);
    }

    #[test]
    fn preview_hub_lifecycle_and_take_if_newer() {
        let hub = PreviewHub::new();
        assert!(!hub.is_enabled());
        assert_eq!(hub.latest_seq(), 0);
        assert!(!hub.has_frame());

        let frame = fill_nv12(128, 72, 128, 128, 128);
        hub.publish_nv12(&frame, 128, 72);
        assert!(!hub.has_frame());

        hub.set_enabled(true);
        assert!(hub.is_enabled());
        hub.publish_nv12(&frame, 128, 72);
        assert!(hub.has_frame());
        let seq1 = hub.latest_seq();
        assert!(seq1 > 0);
        assert!(hub.take_if_newer(seq1).is_none());

        let taken = hub.take_if_newer(0).expect("new frame");
        assert_eq!(taken.width, 128);
        assert_eq!(taken.height, 72);
        assert_eq!(taken.bgra.len(), 128 * 72 * 4);
        assert_eq!(taken.seq, seq1);
        assert!(!hub.has_frame());

        hub.clear();
        let seq_after_clear = hub.latest_seq();
        assert!(seq_after_clear > seq1);

        hub.publish_nv12(&frame, 128, 72);
        assert!(hub.has_frame());

        hub.set_enabled(false);
        assert!(!hub.is_enabled());
        assert!(!hub.has_frame());
        let seq_disabled = hub.latest_seq();
        hub.publish_nv12(&frame, 128, 72);
        assert!(!hub.has_frame());
        assert_eq!(hub.latest_seq(), seq_disabled);
    }

    #[test]
    fn grade_luts_neutral_is_identity() {
        let grade = ImageGrade::default();
        assert!(grade.is_neutral());
        let luts = grade.build_luts();
        for i in 16u8..=235 {
            assert_eq!(luts.y[usize::from(i)], i);
        }
        for i in 16u8..=240 {
            assert_eq!(luts.u[usize::from(i)], i);
            assert_eq!(luts.v[usize::from(i)], i);
        }
    }

    #[test]
    fn grade_luts_brightness_saturation_warmth() {
        let brighter = ImageGrade {
            brightness: 0.25,
            ..ImageGrade::default()
        }
        .build_luts();
        let darker = ImageGrade {
            brightness: -0.25,
            ..ImageGrade::default()
        }
        .build_luts();
        assert!(brighter.y[128] > 128 && brighter.y[235] == 235);
        assert!(darker.y[128] < 128 && darker.y[16] == 16);
        assert!(brighter.y.iter().all(|&v| (16..=235).contains(&v)));
        assert!(darker.y.iter().all(|&v| (16..=235).contains(&v)));

        let gray = ImageGrade {
            saturation: 0.0,
            ..ImageGrade::default()
        }
        .build_luts();
        assert!(gray.u.iter().all(|&v| v == 128));
        assert!(gray.v.iter().all(|&v| v == 128));

        let warm = ImageGrade {
            warmth: 0.4,
            ..ImageGrade::default()
        }
        .build_luts();
        assert!(warm.v[128] > 128);
        assert!(warm.u[128] < 128);
    }

    #[test]
    fn grade_state_apply_in_place_and_neutral_fast_path() {
        let state = GradeState::new();
        assert!(state.is_neutral());
        let original: [u8; 24] = [
            100, 110, 120, 130, 140, 150, 160, 170, 80, 90, 100, 110, 120, 130, 140, 150, 100, 150,
            120, 140, 90, 160, 110, 130,
        ];
        let mut frame = original;
        state.apply_in_place(&mut frame, 4, 4);
        assert_eq!(frame, original);

        let grade = ImageGrade {
            brightness: 0.2,
            warmth: 0.3,
            ..ImageGrade::default()
        };
        state.set(grade);
        assert!(!state.is_neutral());
        assert_eq!(state.get(), grade);

        state.apply_in_place(&mut frame, 4, 4);
        for (&after, &before) in frame[..16].iter().zip(&original[..16]) {
            assert!(after > before);
        }
        for (after, before) in frame[16..]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(original[16..].as_chunks::<2>().0.iter())
        {
            assert!(after[0] < before[0]);
            assert!(after[1] > before[1]);
        }
    }

    #[test]
    fn default_orientation_is_180_deg() {
        let default = VideoTransform::default();
        assert_eq!(default.rotation, Rotation::Deg180);
        assert!(!default.mirror_h);
        assert!(!default.flip_v);
        assert!(default.is_default_orientation());
        assert!(!default.is_identity());

        let state = TransformState::new();
        assert_eq!(state.get(), default);
    }

    #[test]
    fn denoise_level_round_trips_and_hqdn3d_specs() {
        for level in [
            DenoiseLevel::Off,
            DenoiseLevel::Low,
            DenoiseLevel::Medium,
            DenoiseLevel::High,
        ] {
            assert_eq!(DenoiseLevel::from_bits(level.to_bits()), level);
            assert_eq!(DenoiseLevel::from_str_name(level.as_str()), level);
            assert_eq!(
                DenoiseLevel::from_str_name(&level.as_str().to_ascii_uppercase()),
                level
            );
        }
        assert_eq!(DenoiseLevel::Off.ffmpeg_hqdn3d(), None);
        assert!(DenoiseLevel::Low.ffmpeg_hqdn3d().is_some());
        assert!(DenoiseLevel::Medium.ffmpeg_hqdn3d().is_some());
        assert!(DenoiseLevel::High.ffmpeg_hqdn3d().is_some());
        assert_eq!(DenoiseLevel::from_bits(99), DenoiseLevel::Off);
        assert_eq!(DenoiseLevel::from_str_name("unknown"), DenoiseLevel::Off);
    }

    #[test]
    fn preview_hub_window_hidden_clears_and_suppresses_publish() {
        let hub = PreviewHub::new();
        let frame = fill_nv12(128, 72, 128, 128, 128);
        hub.set_enabled(true);
        assert!(hub.is_active());
        hub.publish_nv12(&frame, 128, 72);
        assert!(hub.has_frame());

        hub.set_window_visible(false);
        assert!(hub.is_enabled());
        assert!(!hub.is_active());
        assert!(!hub.has_frame());
        let seq_hidden = hub.latest_seq();
        hub.publish_nv12(&frame, 128, 72);
        assert!(!hub.has_frame());
        assert_eq!(hub.latest_seq(), seq_hidden);

        hub.set_window_visible(true);
        assert!(hub.is_active());
        hub.publish_nv12(&frame, 128, 72);
        assert!(hub.has_frame());
    }
}

use crate::transform::{
    DenoiseLevel, GradeState, PreviewHub, TransformState, VideoTransform, apply_nv12,
};
use crate::video_pipe::{HEADER_LEN, VideoFormat, VideoPipe};
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};

#[derive(Default)]
pub struct Counters {
    pub decoded: AtomicU64,
    pub published: AtomicU64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Cuda,
    D3d11va,
    Software,
}

impl Backend {
    pub fn fallback(self) -> Option<Self> {
        match self {
            Self::Cuda => Some(Self::D3d11va),
            Self::D3d11va => Some(Self::Software),
            Self::Software => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cuda => "NVDEC",
            Self::D3d11va => "D3D11VA",
            Self::Software => "CPU",
        }
    }
}

pub struct DecoderSpec {
    pub codec: String,
    pub backend: Backend,
    pub src_w: u32,
    pub src_h: u32,
    pub src_fps: u32,
    pub out_format: VideoFormat,
    pub transform: VideoTransform,
    pub denoise: DenoiseLevel,
}

impl DecoderSpec {
    pub fn post_transpose_size(&self) -> (u32, u32) {
        if self.transform.is_quarter_turn() {
            (self.src_h, self.src_w)
        } else {
            (self.src_w, self.src_h)
        }
    }

    pub fn is_one_to_one(&self) -> bool {
        let (tw, th) = self.post_transpose_size();
        tw == self.out_format.width && th == self.out_format.height
    }

    pub fn needs_padding(&self) -> bool {
        let (tw, th) = self.post_transpose_size();
        u64::from(tw) * u64::from(self.out_format.height)
            != u64::from(self.out_format.width) * u64::from(th)
    }

    pub fn pre_decimate_stride(&self) -> u32 {
        let out_fps = self.out_format.fps_rounded().max(1);
        if self.src_fps >= out_fps.saturating_mul(2) {
            (self.src_fps / out_fps).max(1)
        } else {
            1
        }
    }

    pub fn build_filter_chain(&self) -> Option<String> {
        let mut filters: Vec<String> = Vec::with_capacity(6);
        let stride = self.pre_decimate_stride();
        if stride > 1 {
            filters.push(format!("select='not(mod(n,{stride}))'"));
        }
        let needs_scale = !self.is_one_to_one();
        let needs_pad = needs_scale && self.needs_padding();
        let out_w = self.out_format.width;
        let out_h = self.out_format.height;

        if self.backend == Backend::Cuda {
            if let Some(dir) = self.transform.cuda_transpose_dir() {
                filters.push(format!("transpose_cuda=dir={dir}"));
            }
            if needs_scale {
                filters.push(format!(
                    "scale_cuda=w={out_w}:h={out_h}:interp_algo=lanczos:force_original_aspect_ratio=decrease:force_divisible_by=2:reset_sar=1"
                ));
            }
            // Only emit pad_cuda when aspect ratios differ; FFmpeg 9.0.2 can mismatch
            // hwframe contexts on a no-op pad_cuda followed by hwdownload.
            if needs_pad {
                filters.push(format!(
                    "pad_cuda=w={out_w}:h={out_h}:x=(ow-iw)/2:y=(oh-ih)/2"
                ));
            }
            filters.push("hwdownload".into());
            filters.push("format=nv12".into());
            if let Some(hqdn3d) = self.denoise.ffmpeg_hqdn3d() {
                filters.push(hqdn3d.into());
            }
        } else {
            // D3D11VA only decodes. Run the existing CPU transforms on NV12.
            if self.backend == Backend::D3d11va {
                filters.push("hwdownload".into());
                filters.push("format=nv12".into());
            }
            if self.transform.is_quarter_turn() {
                filters.push("transpose=1".into());
            }
            if needs_scale {
                filters.push(format!(
                    "scale={out_w}:{out_h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos+accurate_rnd+full_chroma_int"
                ));
                if needs_pad {
                    filters.push(format!("pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2"));
                }
                filters.push("setsar=1".into());
            }
            if let Some(hqdn3d) = self.denoise.ffmpeg_hqdn3d() {
                filters.push(hqdn3d.into());
            }
        }

        if filters.is_empty() {
            None
        } else {
            Some(filters.join(","))
        }
    }
}

pub struct Decoder {
    child: Child,
    input: Option<SyncSender<Vec<u8>>>,
    workers: Vec<JoinHandle<()>>,
    pipe_return: Option<Receiver<VideoPipe>>,
    pub counts: Arc<Counters>,
    pub backend: Backend,
    pub out_format: VideoFormat,
    pub transform: VideoTransform,
    pub denoise: DenoiseLevel,
    pub one_to_one: bool,
}

pub(crate) fn executable() -> io::Result<PathBuf> {
    // Do not search the current working directory for a decoder.
    let beside = std::env::current_exe()?.with_file_name("ffmpeg.exe");
    std::iter::once(beside)
        .chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .filter(|p| p.is_absolute())
                .map(|p| p.join("ffmpeg.exe")),
        )
        .find(|p| p.is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "FFmpeg missing. Add ffmpeg.exe to PATH or place it beside vaemcam.exe.",
            )
        })
}

impl Decoder {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        spec: DecoderSpec,
        mut pipe: VideoPipe,
        transform_state: Arc<TransformState>,
        grade: Arc<GradeState>,
        preview: Arc<PreviewHub>,
    ) -> Result<Self, Box<(io::Error, VideoPipe)>> {
        let Some(out_bytes) = spec.out_format.payload_len() else {
            return Err(Box::new((
                io::Error::other("Invalid output frame dimensions."),
                pipe,
            )));
        };
        let ffmpeg = match executable() {
            Ok(path) => path,
            Err(err) => return Err(Box::new((err, pipe))),
        };

        let mut command = Command::new(ffmpeg);
        let decode_threads = if spec.backend == Backend::Software {
            "0"
        } else {
            "2"
        };
        command
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .args([
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-protocol_whitelist",
                "pipe",
                "-probesize",
                "4096",
                "-analyzeduration",
                "0",
                "-threads",
                decode_threads,
                "-flags",
                "low_delay",
            ]);
        if spec.backend == Backend::Cuda {
            command.args([
                "-hwaccel",
                "cuda",
                "-hwaccel_output_format",
                "cuda",
                "-f",
                &spec.codec,
                "-c:v",
                &format!("{}_cuvid", spec.codec),
            ]);
        } else {
            if spec.backend == Backend::D3d11va {
                command.args(["-hwaccel", "d3d11va", "-hwaccel_output_format", "d3d11"]);
            }
            command.args(["-f", &spec.codec]);
        }
        command.args(["-i", "pipe:0", "-an", "-sn", "-dn"]);
        if let Some(filter) = spec.build_filter_chain() {
            command.args(["-vf", &filter]);
        }
        command.args([
            "-fps_mode",
            "passthrough",
            "-threads",
            "1",
            "-pix_fmt",
            "nv12",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => return Err(Box::new((err, pipe))),
        };
        let mut output = child.stdout.take().expect("piped output");
        let mut input = child.stdin.take().expect("piped input");

        pipe.flush_for_handoff();
        let (pipe_tx, pipe_rx) = mpsc::sync_channel::<VideoPipe>(1);
        let counts = Arc::new(Counters::default());
        let counter = counts.clone();
        let backend = spec.backend;
        let out_format = spec.out_format;
        let stride = spec.pre_decimate_stride();
        let src_fps = (spec.src_fps / stride).max(1);
        let out_fps = out_format.fps_rounded().max(1);
        let out_w = out_format.width as usize;
        let out_h = out_format.height as usize;
        let one_to_one = spec.is_one_to_one();
        let total_buf_len = HEADER_LEN + out_bytes;

        let reader = thread::spawn(move || {
            let mut pipe = pipe;
            let mut frame_buf = vec![0u8; total_buf_len];
            let mut scratch: Vec<u8> = Vec::new();
            let mut emit_acc = 0u64;

            loop {
                if frame_buf.len() != total_buf_len {
                    frame_buf.resize(total_buf_len, 0);
                }
                if output.read_exact(&mut frame_buf[HEADER_LEN..]).is_err() {
                    break;
                }
                counter.decoded.fetch_add(1, Ordering::Relaxed);
                let _ = pipe.poll_target();

                let should_emit = if out_fps >= src_fps {
                    true
                } else {
                    emit_acc += u64::from(out_fps);
                    if emit_acc >= u64::from(src_fps) {
                        emit_acc -= u64::from(src_fps);
                        true
                    } else {
                        false
                    }
                };
                if !should_emit {
                    continue;
                }

                let want_pipe = pipe.poll_connected();
                let want_preview = preview.is_active();
                if !want_pipe && !want_preview {
                    continue;
                }

                let do_grade = !grade.is_neutral();
                if backend == Backend::Cuda {
                    // On CUDA decode, orientation transforms already ran on the GPU.
                    // Grade directly in-place to avoid copying the entire NV12 frame.
                    if do_grade {
                        grade.apply_in_place(&mut frame_buf[HEADER_LEN..], out_w, out_h);
                    }
                    if want_preview {
                        preview.publish_nv12(&frame_buf[HEADER_LEN..], out_w, out_h);
                    }
                    if want_pipe && pipe.try_submit_frame(&mut frame_buf, out_format) {
                        counter.published.fetch_add(1, Ordering::Relaxed);
                    }
                } else {
                    let (eff_h, eff_v) = transform_state.get().effective_flips();
                    if eff_h || eff_v {
                        if scratch.len() != total_buf_len {
                            scratch.resize(total_buf_len, 0);
                        }
                        apply_nv12(
                            &frame_buf[HEADER_LEN..],
                            &mut scratch[HEADER_LEN..],
                            out_w,
                            out_h,
                            eff_h,
                            eff_v,
                        );
                        if do_grade {
                            grade.apply_in_place(&mut scratch[HEADER_LEN..], out_w, out_h);
                        }
                        if want_preview {
                            preview.publish_nv12(&scratch[HEADER_LEN..], out_w, out_h);
                        }
                        if want_pipe && pipe.try_submit_frame(&mut scratch, out_format) {
                            counter.published.fetch_add(1, Ordering::Relaxed);
                        }
                    } else {
                        if do_grade {
                            grade.apply_in_place(&mut frame_buf[HEADER_LEN..], out_w, out_h);
                        }
                        if want_preview {
                            preview.publish_nv12(&frame_buf[HEADER_LEN..], out_w, out_h);
                        }
                        if want_pipe && pipe.try_submit_frame(&mut frame_buf, out_format) {
                            counter.published.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            pipe.flush_for_handoff();
            let _ = pipe_tx.send(pipe);
        });

        // Buffer ~1 second at 60 fps so CUDA context initialization does not trigger backpressure.
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(64);
        let writer = thread::spawn(move || {
            for packet in rx {
                if input.write_all(&packet).is_err() {
                    break;
                }
            }
        });

        Ok(Self {
            child,
            input: Some(tx),
            workers: vec![reader, writer],
            pipe_return: Some(pipe_rx),
            counts,
            backend,
            out_format,
            transform: spec.transform,
            denoise: spec.denoise,
            one_to_one,
        })
    }

    pub fn feed(&mut self, data: Vec<u8>) -> bool {
        self.input
            .as_ref()
            .is_some_and(|tx| tx.try_send(data).is_ok())
    }

    pub fn stopped(&self) -> bool {
        self.workers.iter().any(JoinHandle::is_finished)
    }

    pub fn into_pipe(mut self) -> Option<VideoPipe> {
        self.shutdown_workers()
    }

    fn shutdown_workers(&mut self) -> Option<VideoPipe> {
        self.input.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        self.pipe_return.take().and_then(|rx| rx.recv().ok())
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.shutdown_workers();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transform::Rotation;

    fn spec(
        backend: Backend,
        src: (u32, u32),
        out: (u32, u32),
        rot: Rotation,
        denoise: DenoiseLevel,
    ) -> DecoderSpec {
        DecoderSpec {
            codec: "hevc".into(),
            backend,
            src_w: src.0,
            src_h: src.1,
            src_fps: 60,
            out_format: VideoFormat {
                width: out.0,
                height: out.1,
                fps_num: 60,
                fps_den: 1,
            },
            transform: VideoTransform {
                rotation: rot,
                mirror_h: false,
                flip_v: false,
            },
            denoise,
        }
    }

    #[test]
    fn decoder_fallback_is_bounded() {
        assert_eq!(Backend::Cuda.fallback(), Some(Backend::D3d11va));
        assert_eq!(Backend::D3d11va.fallback(), Some(Backend::Software));
        assert_eq!(Backend::Software.fallback(), None);
    }

    #[test]
    fn d3d11_downloads_before_cpu_transforms() {
        let mut s = spec(
            Backend::D3d11va,
            (1920, 1080),
            (1920, 1080),
            Rotation::Deg0,
            DenoiseLevel::Off,
        );
        assert_eq!(
            s.build_filter_chain().as_deref(),
            Some("hwdownload,format=nv12")
        );
        s.transform.rotation = Rotation::Deg270;
        s.denoise = DenoiseLevel::Low;
        s.out_format.fps_num = 30;
        let chain = s.build_filter_chain().unwrap();
        assert!(
            chain.starts_with("select='not(mod(n,2))',hwdownload,format=nv12,transpose=1,scale=")
        );
        assert!(chain.contains("pad=1920:1080:(ow-iw)/2:(oh-ih)/2,setsar=1,hqdn3d="));
        assert!(!chain.contains("cuda"));
    }

    #[test]
    fn cuda_passthrough_skips_scale_and_pad() {
        let s = spec(
            Backend::Cuda,
            (1920, 1080),
            (1920, 1080),
            Rotation::Deg180,
            DenoiseLevel::Off,
        );
        assert!(s.is_one_to_one());
        assert_eq!(
            s.build_filter_chain().as_deref(),
            Some("transpose_cuda=dir=reversal,hwdownload,format=nv12")
        );

        let id = spec(
            Backend::Cuda,
            (3840, 2160),
            (3840, 2160),
            Rotation::Deg0,
            DenoiseLevel::Off,
        );
        assert_eq!(
            id.build_filter_chain().as_deref(),
            Some("hwdownload,format=nv12")
        );
    }

    #[test]
    fn cuda_scaling_uses_lanczos_and_pads_only_when_needed() {
        let same_ar = spec(
            Backend::Cuda,
            (3840, 2160),
            (1920, 1080),
            Rotation::Deg180,
            DenoiseLevel::Off,
        );
        assert!(!same_ar.is_one_to_one());
        assert!(!same_ar.needs_padding());
        let f = same_ar.build_filter_chain().unwrap();
        assert!(f.contains("interp_algo=lanczos"));
        assert!(!f.contains("pad_cuda"));

        let portrait = spec(
            Backend::Cuda,
            (1920, 1080),
            (1920, 1080),
            Rotation::Deg90,
            DenoiseLevel::Low,
        );
        assert!(!portrait.is_one_to_one());
        assert!(portrait.needs_padding());
        let pf = portrait.build_filter_chain().unwrap();
        assert!(pf.contains("transpose_cuda=dir=clock"));
        assert!(pf.contains("interp_algo=lanczos"));
        assert!(pf.contains("pad_cuda="));
        assert!(pf.contains("hqdn3d="));
    }

    #[test]
    fn software_fallback_uses_lanczos_without_fast_bilinear() {
        let same = spec(
            Backend::Software,
            (1920, 1080),
            (1920, 1080),
            Rotation::Deg180,
            DenoiseLevel::Off,
        );
        assert_eq!(same.build_filter_chain(), None);

        let scaled = spec(
            Backend::Software,
            (3840, 2160),
            (1280, 720),
            Rotation::Deg0,
            DenoiseLevel::Medium,
        );
        let f = scaled.build_filter_chain().unwrap();
        assert!(f.contains("flags=lanczos+accurate_rnd+full_chroma_int"));
        assert!(!f.contains("fast_bilinear"));
        assert!(!f.contains("pad="));
        assert!(f.contains("hqdn3d="));
    }

    #[test]
    fn pre_decimate_runs_before_cuda_transpose_and_download() {
        let mut s = spec(
            Backend::Cuda,
            (1920, 1080),
            (1920, 1080),
            Rotation::Deg180,
            DenoiseLevel::Off,
        );
        s.out_format.fps_num = 30;
        assert_eq!(s.pre_decimate_stride(), 2);
        assert_eq!(
            s.build_filter_chain().as_deref(),
            Some("select='not(mod(n,2))',transpose_cuda=dir=reversal,hwdownload,format=nv12")
        );
    }
}

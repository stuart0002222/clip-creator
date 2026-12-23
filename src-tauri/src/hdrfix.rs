//! "Fix washed-out HDR": recordings of an HDR game that OBS stored as if they were SDR.
//!
//! The picture in such a file is HDR (PQ brightness, BT.2020 colours), but the file says it's
//! ordinary BT.709, so players show it grey and flat. Two ways to put that right:
//! * relabel: keep every pixel and only correct what the file says about its colours (lossless)
//! * convert: work out the ordinary SDR picture and encode that (looks right everywhere)
//!
//! `to_sdr` below and the shader in ui/js/hdrfix.js do the same sums, so the editor's preview
//! matches the export. Change them together.

use std::path::PathBuf;
use std::sync::OnceLock;

use crate::export::{go, job_ffmpeg, set, sv};
use crate::media::VideoInfo;
use crate::queue::{Flags, JobRef};
use crate::tools::*;
use crate::util::paths;

/// The HDR brightness (in nits) that becomes SDR white at 100% brightness.
const WHITE: f64 = 160.0;
/// The brightest the game goes. Anything between the knee and this is rolled off smoothly.
const PEAK: f64 = 1000.0;
const KNEE: f64 = 0.6;
const LUT_SIZE: usize = 65;

/// Checks a fix chosen in the window: "sdr", "hdr" (lossless) or "both". Anything else is none.
pub fn clean_mode(s: &str) -> &'static str {
    match s {
        "sdr" => "sdr",
        "hdr" => "hdr",
        "both" => "both",
        _ => "",
    }
}

/// Brightness in percent, 100 = the normal look.
pub fn clean_brightness(b: Option<f64>) -> f64 {
    b.filter(|x| x.is_finite())
        .unwrap_or(100.0)
        .clamp(60.0, 160.0)
}

/// PQ (SMPTE ST 2084) signal 0..1 to nits.
fn pq_to_nits(v: f64) -> f64 {
    const M1: f64 = 0.1593017578125;
    const M2: f64 = 78.84375;
    const C1: f64 = 0.8359375;
    const C2: f64 = 18.8515625;
    const C3: f64 = 18.6875;
    let p = v.clamp(0.0, 1.0).powf(1.0 / M2);
    10000.0 * ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// One stored colour (R'G'B', 0..1) to the SDR colour it should have been.
fn to_sdr(rgb: [f64; 3], white: f64) -> [f64; 3] {
    let n = rgb.map(|v| pq_to_nits(v) / white);
    // BT.2020 to BT.709
    let mut x = [
        1.660491 * n[0] - 0.587641 * n[1] - 0.072850 * n[2],
        -0.124550 * n[0] + 1.132900 * n[1] - 0.008349 * n[2],
        -0.018151 * n[0] - 0.100579 * n[1] + 1.118730 * n[2],
    ];
    // a colour BT.709 can't show is pulled towards its own grey, which keeps its hue
    let y = (0.2126 * x[0] + 0.7152 * x[1] + 0.0722 * x[2]).max(0.0);
    let low = x[0].min(x[1]).min(x[2]);
    if low < 0.0 {
        let k = y / (y - low).max(1e-9);
        x = x.map(|v| y + (v - y) * k);
    }
    x = x.map(|v| v.max(0.0));
    // roll off the highlights by the brightest channel, so bright colours keep their hue
    let m = x[0].max(x[1]).max(x[2]);
    if m > KNEE {
        let (a, b) = (1.0 - KNEE, PEAK / white - KNEE);
        let t = m - KNEE;
        let rolled = KNEE + t / (1.0 + (b - a) / (a * b) * t);
        x = x.map(|v| v * rolled / m);
    }
    x.map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    })
}

/// The conversion as a colour table ffmpeg can use.
fn write_lut(brightness: f64) -> Result<PathBuf, String> {
    use std::fmt::Write;
    let white = WHITE * 100.0 / brightness;
    let top = (LUT_SIZE - 1) as f64;
    let mut t = format!("LUT_3D_SIZE {LUT_SIZE}\n");
    for b in 0..LUT_SIZE {
        for g in 0..LUT_SIZE {
            for r in 0..LUT_SIZE {
                let c = to_sdr([r as f64 / top, g as f64 / top, b as f64 / top], white);
                let _ = writeln!(t, "{:.6} {:.6} {:.6}", c[0], c[1], c[2]);
            }
        }
    }
    let file = paths()
        .work_dir
        .join(format!("hdr-to-sdr-{:.0}.cube", brightness));
    std::fs::write(&file, t).map_err(|e| format!("Can't write the colour table: {e}"))?;
    Ok(file)
}

/// A path as an option value inside an ffmpeg filter (it's unpacked twice there: once as part
/// of the filter list, once as an option).
fn filter_path(p: &str) -> String {
    let esc = |s: &str, special: &str| {
        let mut o = String::new();
        for c in s.chars() {
            if special.contains(c) {
                o.push('\\');
            }
            o.push(c);
        }
        o
    };
    #[cfg(windows)]
    let p = &p.replace('\\', "/");
    esc(&esc(p, "\\':"), "\\'[],;")
}

/// The filters that turn the stored picture into SDR.
fn sdr_filter(v: &VideoInfo, lut: &str) -> String {
    // how the file stores its colours, which is not what's wrong with it
    let (tag, matrix) = match v.matrix.as_str() {
        "smpte170m" | "bt470bg" => ("smpte170m", "bt601"),
        _ => ("bt709", "bt709"),
    };
    let range = if v.range == "pc" { "pc" } else { "tv" };
    let q = "flags=bicubic+accurate_rnd+full_chroma_int:threads=0";
    let out = "range=tv:colorspace=bt709:color_trc=bt709:color_primaries=bt709";
    [
        format!("setparams=range={range}:colorspace={tag}:color_trc=bt709:color_primaries=bt709"),
        "format=yuv420p10le".into(),
        // An 8-bit recording has too few steps for HDR, which shows as blocks in the sky once
        // the contrast is back. These smooth steps that small, mostly in the colour planes.
        "deband=1thr=0.0045:2thr=0.014:3thr=0.014:range=40:blur=1".into(),
        "deband=1thr=0.00003:2thr=0.012:3thr=0.012:range=16:blur=1".into(),
        format!("scale=in_color_matrix={matrix}:in_range={range}:out_range=pc:{q}"),
        "format=gbrp12le".into(),
        format!("lut3d=file={}:interp=tetrahedral", filter_path(lut)),
        format!("scale=out_color_matrix=bt709:out_range=tv:sws_dither=bayer:{q}"),
        "format=yuv420p".into(),
        format!("setparams={out}"),
    ]
    .join(",")
}

/// ffmpeg options that correct the colour labels without touching the picture.
pub fn relabel_args(v: &VideoInfo) -> Result<Vec<String>, String> {
    // The brightness and primaries were wrong; the matrix is how the file was really stored.
    let (matrix, n) = match v.matrix.as_str() {
        "smpte170m" | "bt470bg" => ("smpte170m", 6),
        _ => ("bt709", 1),
    };
    let bsf = match v.codec.as_str() {
        "hevc" | "h264" => format!(
            "{}_metadata=colour_primaries=9:transfer_characteristics=16:matrix_coefficients={n}",
            v.codec
        ),
        "av1" => format!(
            "av1_metadata=color_primaries=9:transfer_characteristics=16:matrix_coefficients={n}"
        ),
        c => {
            return Err(format!(
                "Can't mark {c} video as HDR without re-encoding. Choose Normal SDR instead."
            ))
        }
    };
    Ok(sv(&[
        "-bsf:v",
        &bsf,
        "-color_primaries",
        "bt2020",
        "-color_trc",
        "smpte2084",
        "-colorspace",
        matrix,
    ]))
}

/// Encoders to try, best first: the graphics card's, then the processor's (always works).
fn encoders(hevc: bool) -> Vec<Vec<String>> {
    if hevc {
        vec![
            sv(&[
                "-c:v",
                "hevc_nvenc",
                "-preset",
                "p5",
                "-rc",
                "vbr",
                "-cq",
                "18",
                "-b:v",
                "0",
            ]),
            sv(&[
                "-c:v", "hevc_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", "18", "-qp_p",
                "18",
            ]),
            sv(&[
                "-c:v",
                "hevc_qsv",
                "-preset",
                "slow",
                "-global_quality",
                "18",
            ]),
            sv(&[
                "-c:v",
                "libx265",
                "-preset",
                "superfast",
                "-crf",
                "16",
                "-x265-params",
                "log-level=error",
            ]),
        ]
    } else {
        vec![
            sv(&[
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p5",
                "-rc",
                "vbr",
                "-cq",
                "18",
                "-b:v",
                "0",
            ]),
            sv(&[
                "-c:v", "h264_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", "18", "-qp_p",
                "18", "-qp_b", "20",
            ]),
            sv(&[
                "-c:v",
                "h264_qsv",
                "-preset",
                "slow",
                "-global_quality",
                "18",
            ]),
            sv(&["-c:v", "libx264", "-preset", "faster", "-crf", "16"]),
        ]
    }
}

/// The first encoder that works on this computer, found once with a tiny test video.
fn best_encoder(hevc: bool) -> usize {
    static FOUND: [OnceLock<usize>; 2] = [OnceLock::new(), OnceLock::new()];
    *FOUND[hevc as usize].get_or_init(|| {
        let all = encoders(hevc);
        let Ok(ff) = ffmpeg() else {
            return all.len() - 1;
        };
        all.iter()
            .position(|enc| {
                let mut a = sv(&[
                    "-hide_banner",
                    "-nostdin",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=1280x720:rate=60",
                    "-frames:v",
                    "10",
                    "-pix_fmt",
                    "yuv420p",
                ]);
                a.extend(enc.iter().cloned());
                a.extend(sv(&["-f", "null", "-"]));
                matches!(run_tool(&ff, &a, None, None), Ok(r) if r.code == 0)
            })
            .unwrap_or(all.len() - 1)
    })
}

/// Encodes the SDR version of `src` (a joined clip) as an MP4. Audio is copied.
#[allow(clippy::too_many_arguments)]
pub fn convert(
    jr: &JobRef,
    fl: &Flags,
    src: &str,
    dest: &str,
    v: &VideoInfo,
    brightness: f64,
    total: f64,
    from: f64,
    span: f64,
) -> Result<(), String> {
    set(jr, "Converting the colours to SDR", Some(from));
    let lut = write_lut(brightness)?;
    let filter = sdr_filter(v, &lut.display().to_string());
    let hevc = v.codec != "h264";
    let all = encoders(hevc);
    let first = best_encoder(hevc);
    // if the graphics card gives up part way, the processor does it
    let mut tries = vec![first];
    if first != all.len() - 1 {
        tries.push(all.len() - 1);
    }
    let mut err = String::new();
    for i in tries {
        go(fl)?;
        let mut a = sv(&[
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
            "-progress",
            "pipe:1",
            "-nostats",
            "-i",
            src,
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-vf",
            &filter,
            "-fps_mode",
            "passthrough",
            "-c:a",
            "copy",
        ]);
        a.extend(all[i].iter().cloned());
        a.extend(sv(&[
            "-g",
            "120",
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_primaries",
            "bt709",
        ]));
        if hevc {
            a.extend(sv(&["-tag:v", "hvc1"]));
        }
        a.extend(sv(&["-movflags", "+faststart", "-f", "mp4", dest]));
        let r = job_ffmpeg(jr, &a, total, from, span)?;
        go(fl)?;
        if r.code == 0 {
            return Ok(());
        }
        err = r.err;
    }
    Err(format!("Converting the colours failed: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f64; 3], b: [f64; 3]) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() < 0.0005, "{a:?} is not {b:?}");
        }
    }

    #[test]
    fn pq_reference_points() {
        assert_eq!(pq_to_nits(0.0), 0.0);
        assert!((pq_to_nits(1.0) - 10000.0).abs() < 0.01);
        // 100 nits is 0.5081 in PQ
        assert!((pq_to_nits(0.508078) - 100.0).abs() < 0.05);
    }

    /// The approved look, worked out separately by the script it was first tried with.
    #[test]
    fn matches_the_approved_look() {
        SAMPLES
            .iter()
            .for_each(|(i, o)| near(to_sdr(*i, WHITE), *o));
    }

    #[test]
    fn black_grey_and_peak() {
        near(to_sdr([0.0; 3], WHITE), [0.0; 3]);
        // the game's brightest white is SDR white, and nothing goes past it
        let p = to_sdr([0.7518; 3], WHITE);
        assert!(p.iter().all(|v| *v > 0.998 && *v <= 1.0), "{p:?}");
        // greys stay grey
        let g = to_sdr([0.4; 3], WHITE);
        assert!((g[0] - g[1]).abs() < 0.001 && (g[1] - g[2]).abs() < 0.001);
    }

    #[test]
    fn brightness_and_mode_are_checked() {
        assert_eq!(clean_brightness(None), 100.0);
        assert_eq!(clean_brightness(Some(f64::NAN)), 100.0);
        assert_eq!(clean_brightness(Some(900.0)), 160.0);
        assert_eq!(clean_mode("both"), "both");
        assert_eq!(clean_mode("x"), "");
    }

    #[test]
    fn paths_survive_the_filter_syntax() {
        assert_eq!(filter_path("/tmp/a b.cube"), "/tmp/a b.cube");
        assert_eq!(filter_path("C:/x.cube"), "C\\\\:/x.cube");
        assert_eq!(
            filter_path("/O'Brien,[1].cube"),
            "/O\\\\\\'Brien\\,\\[1\\].cube"
        );
    }

    const SAMPLES: [([f64; 3], [f64; 3]); 8] = [
        ([0.1, 0.13, 0.1], [0.01015, 0.05525, 0.02346]),
        ([0.3, 0.35, 0.32], [0.19182, 0.38416, 0.30810]),
        ([0.55, 0.45, 0.3], [0.94278, 0.45682, 0.11060]),
        ([0.65, 0.4, 0.2], [0.98998, 0.00000, 0.07440]),
        ([0.46, 0.48, 0.45], [0.61411, 0.72410, 0.61197]),
        ([0.58, 0.58, 0.58], [0.93603, 0.93603, 0.93603]),
        ([0.2, 0.4, 0.6], [0.00000, 0.46093, 0.91045]),
        ([0.7, 0.72, 0.68], [0.86444, 0.99570, 0.81888]),
    ];
}

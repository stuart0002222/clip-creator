//! Suggested moments: peaks where a track (the microphone and Discord, if they're known) suddenly gets
//! much louder than it usually is, such as shouting or laughing. They come straight from the waveforms
//! the editor already makes, so nothing extra is read. Loudness is all this knows: it can't tell a
//! laugh from a cough, so they're only suggestions until they're kept.

/// Waveform values per second, and how many decibels one step of a value is (see `compute_wave`).
const RATE: usize = 20;
const STEP_DB: f64 = 60.0 / 255.0;

/// The level is averaged over this many values (0.4 s).
const SMOOTH: usize = 8;
/// "Usual" is the middle level of the speech up to this far either side (90 s)...
const AROUND: usize = 90 * RATE;
/// ...if there's this much of it (15 s). Otherwise it's that of the whole recording.
const ENOUGH: u32 = 15 * RATE as u32;
/// How far over usual counts as loud: this many decibels, or `SPREAD` times how far the louder tenth
/// of the speech normally is over the middle, whichever is more.
const OVER_DB: f64 = 6.0;
const SPREAD: f64 = 1.25;
/// Loud for at least this long in total (0.25 s, so a click or a knock doesn't count), with gaps
/// of up to 1.5 s.
const SUSTAINED: usize = 5;
const GAP: usize = 3 * RATE / 2;
/// Moments closer than this many seconds are one moment.
const TOGETHER: f64 = 4.0;

/// The sensitivity setting: how far over usual counts as loud (times the above), and at most one
/// moment for every how many seconds.
fn sensitivity(name: &str) -> (f64, usize) {
    match name {
        "few" => (1.35, 240),
        "many" => (0.7, 60),
        _ => (1.0, 120),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    /// Seconds from the start of the recording to where it gets loud, and to where that ends.
    pub start: f64,
    pub end: f64,
    /// Higher = stands out more.
    pub score: f64,
    /// Which of the tracks it was heard on.
    pub tracks: Vec<usize>,
}

fn quantile(hist: &[u32; 256], from: usize, q: f64) -> usize {
    let total: u32 = hist[from..].iter().sum();
    let need = total as f64 * q;
    let mut seen = 0.0;
    for (v, n) in hist.iter().enumerate().skip(from) {
        seen += *n as f64;
        if seen > need {
            return v;
        }
    }
    255
}

/// Where the quiet parts end and the speech begins: the split that sets the two furthest apart
/// (Otsu's method), so it works with a noise gate, with a noisy room and with little or much talking.
fn split(hist: &[u32; 256]) -> usize {
    // everything down here is silence, however far down
    const SILENT: usize = (12.0 / STEP_DB) as usize;
    let count = |v: usize| hist[v] as f64;
    let total: f64 = hist.iter().map(|n| *n as f64).sum();
    let sum: f64 = (0..256).map(|v| v.max(SILENT) as f64 * count(v)).sum();
    let (mut below, mut below_sum, mut best) = (0.0, 0.0, (0.0, SILENT));
    for v in 0..255 {
        below += count(v);
        below_sum += v.max(SILENT) as f64 * count(v);
        if v < SILENT || below == 0.0 || below == total {
            continue;
        }
        let apart = (sum - below_sum) / (total - below) - below_sum / below;
        let score = below * (total - below) * apart * apart;
        if score > best.0 {
            best = (score, v + 1);
        }
    }
    // a track that's never quiet has its peaks split off instead, and those aren't the usual level
    let above: f64 = (best.1..256).map(count).sum();
    if above < total * 0.05 { SILENT } else { best.1 }
}

/// The waveform averaged over `SMOOTH` values (as power, so it's the real loudness), on the same scale.
fn smooth(wave: &[u8]) -> Vec<u8> {
    let power: Vec<f64> = (0..256).map(|v| if v == 0 { 0.0 } else { 10f64.powf(v as f64 * STEP_DB / 10.0) }).collect();
    let mut sums = vec![0.0; wave.len() + 1];
    for (i, v) in wave.iter().enumerate() {
        sums[i + 1] = sums[i] + power[*v as usize];
    }
    (0..wave.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(SMOOTH / 2), (i + SMOOTH / 2).min(wave.len()));
            let mean = (sums[b] - sums[a]) / (b - a) as f64;
            if mean <= 1.0 { 0 } else { (10.0 * mean.log10() / STEP_DB).round().min(255.0) as u8 }
        })
        .collect()
}

/// The loud moments on one track.
fn loud(wave: &[u8], track: usize, factor: f64) -> Vec<Moment> {
    let level = smooth(wave);
    let mut all = [0u32; 256];
    level.iter().for_each(|v| all[*v as usize] += 1);
    let speech = split(&all);
    if all[speech..].iter().sum::<u32>() < SUSTAINED as u32 {
        return vec![];
    }
    let usual = quantile(&all, speech, 0.5);
    let spread = (quantile(&all, speech, 0.9) - usual) as f64 * STEP_DB;
    let over = OVER_DB.max(spread * SPREAD) * factor;

    let mut near = [0u32; 256];
    level.iter().take(AROUND).for_each(|v| near[*v as usize] += 1);
    let mut out: Vec<Moment> = vec![];
    // the loud stretch being followed: first and last loud value, how many, and the most over usual
    let mut now: Option<(usize, usize, usize, f64)> = None;
    let mut close = |s: Option<(usize, usize, usize, f64)>| {
        if let Some((a, b, n, most)) = s.filter(|s| s.2 >= SUSTAINED) {
            let secs = n as f64 / RATE as f64;
            out.push(Moment {
                start: a as f64 / RATE as f64,
                end: (b + 1) as f64 / RATE as f64,
                score: most / over + secs.min(4.0) / 4.0,
                tracks: vec![track],
            });
        }
    };
    let mut usual_here = usual;
    for (i, v) in level.iter().enumerate() {
        if let Some(v) = level.get(i + AROUND) {
            near[*v as usize] += 1;
        }
        if i > AROUND {
            near[level[i - AROUND - 1] as usize] -= 1;
        }
        if i % RATE == 0 {
            let enough = near[speech..].iter().sum::<u32>() >= ENOUGH;
            usual_here = if enough { quantile(&near, speech, 0.5) } else { usual };
        }
        let by = (*v as f64 - usual_here as f64) * STEP_DB;
        if by < over {
            continue;
        }
        let itself = usize::from((wave[i] as f64 - usual_here as f64) * STEP_DB >= over);
        now = match now {
            Some((a, b, n, most)) if i - b <= GAP => Some((a, i, n + itself, most.max(by))),
            other => {
                close(other);
                Some((i, i, itself, by))
            }
        };
    }
    close(now);
    out
}

/// The moments that stand out most, in order of time. `how_many`: few, normal or many. When several people get loud at once, that's
/// one moment, and it counts for more.
pub fn moments(tracks: &[&[u8]], how_many: &str) -> Vec<Moment> {
    let (factor, every) = sensitivity(how_many);
    let mut all: Vec<Moment> = tracks.iter().enumerate().flat_map(|(i, w)| loud(w, i, factor)).collect();
    all.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out: Vec<Moment> = vec![];
    for m in all {
        match out.last_mut() {
            Some(last) if m.start - last.end <= TOGETHER => {
                last.end = last.end.max(m.end);
                let another = !last.tracks.contains(&m.tracks[0]);
                last.score = last.score.max(m.score) + if another { 0.5 } else { 0.0 };
                if another {
                    last.tracks.extend(m.tracks);
                }
            }
            _ => out.push(m),
        }
    }
    // there's always room for 5
    let secs = tracks.iter().map(|w| w.len()).max().unwrap_or(0) / RATE;
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out.truncate((secs / every).max(5));
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Talking with pauses for `secs`, then `spikes` (start, seconds, value) on top.
    fn talk(secs: usize, spikes: &[(f64, f64, u8)]) -> Vec<u8> {
        let mut w: Vec<u8> = (0..secs * RATE)
            .map(|i| if i % 100 < 65 { [120, 128, 124, 116][i % 4] } else { 10 })
            .collect();
        for (at, len, v) in spikes {
            let a = (at * RATE as f64) as usize;
            w[a..a + (len * RATE as f64) as usize].fill(*v);
        }
        w
    }

    #[test]
    fn finds_what_is_much_louder_than_usual() {
        assert!(moments(&[&talk(300, &[])], "normal").is_empty());
        let m = moments(&[&talk(300, &[(100.0, 2.0, 190)])], "normal");
        assert_eq!(m.len(), 1);
        assert!((m[0].start - 100.0).abs() < 0.3 && (m[0].end - 102.0).abs() < 0.3, "{m:?}");
        // a knock is too short, and a slightly raised voice isn't loud enough
        assert!(moments(&[&talk(300, &[(100.0, 0.05, 190), (200.0, 2.0, 135)])], "normal").is_empty());
    }

    #[test]
    fn everyone_at_once_is_one_moment() {
        let (a, b) = (talk(300, &[(100.0, 2.0, 190)]), talk(300, &[(101.0, 3.0, 190), (200.0, 1.0, 190)]));
        let m = moments(&[&a, &b], "normal");
        assert_eq!(m.iter().map(|m| m.tracks.len()).collect::<Vec<_>>(), [2, 1]);
        assert!(m[0].score > m[1].score);
    }

    #[test]
    fn silence_and_too_many() {
        assert!(moments(&[], "normal").is_empty() && moments(&[&[]], "normal").is_empty() && moments(&[&[0; 4000]], "normal").is_empty());
        let spikes: Vec<_> = (0..12).map(|i| (20.0 + 20.0 * i as f64, 1.0, 170 + 5 * i as u8)).collect();
        let m = moments(&[&talk(300, &spikes)], "normal");
        // the five loudest, in order
        assert_eq!(m.len(), 5);
        assert!(m[0].start > 150.0 && m.windows(2).all(|p| p[0].start < p[1].start), "{m:?}");
    }

    #[test]
    fn sensitivity_changes_what_counts() {
        // 7.5 dB over usual, then 14.5
        let w = talk(300, &[(100.0, 2.0, 156), (200.0, 2.0, 186)]);
        let n = |s| moments(&[&w], s).len();
        assert_eq!([n("few"), n("normal"), n("many")], [1, 2, 2]);
        let w = talk(300, &[(100.0, 2.0, 145)]);
        let n = |s| moments(&[&w], s).len();
        assert_eq!([n("few"), n("normal"), n("many")], [0, 0, 1]);
    }

    #[test]
    fn works_with_a_noise_gate_and_with_a_noisy_mic() {
        let spike = [(100.0, 2.0, 190)];
        for background in [0, 60, 85] {
            for talking in [8, 50, 97] {
                let mut w: Vec<u8> = talk(300, &spike);
                for (i, v) in w.iter_mut().enumerate() {
                    if *v < 100 || (i % 100 >= talking && *v < 150) {
                        *v = background;
                    }
                    if i % 100 < talking && *v < 100 {
                        *v = 122;
                    }
                }
                let m = moments(&[&w], "normal");
                assert_eq!(m.len(), 1, "background {background}, talking {talking}%: {m:?}");
            }
        }
    }
}

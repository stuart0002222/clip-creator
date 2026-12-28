//! Who said what: the reasoning, without files or programs.
//!
//! The voice program (clip-voices) says when each voice speaks and makes voiceprints. Here words
//! are given to voices, lines are cut where the voice changes, and a voiceprint is compared with
//! the people who are known. When in doubt there's no name: a wrong one is worse than none.

use std::ops::Range;

pub const UNSURE: &str = "unsure";

/// A stretch where one voice speaks. Voices are only numbers here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub start: f64,
    pub end: f64,
    pub voice: usize,
}

/// Part of a line, said by one voice.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The line it's in, and which of its words.
    pub line: usize,
    pub words: Range<usize>,
    /// None = the voice program heard nobody there.
    pub voice: Option<usize>,
    pub overlap: bool,
    /// Where this voice can be heard on its own: what the voiceprint is made from.
    pub clean: Vec<(f64, f64)>,
}

impl Piece {
    /// Seconds of clean sound.
    pub fn secs(&self) -> f64 {
        length(&self.clean)
    }
}

pub fn length(spans: &[(f64, f64)]) -> f64 {
    spans.iter().map(|s| s.1 - s.0).sum()
}

/// A voice this close to a word still said it, though the voice program put it just beside it.
const NEAR: f64 = 0.4;
/// Two people talk over each other when that lasts this long in total, and for this much of the words.
const OVERLAP_SECS: f64 = 0.25;
const OVERLAP_PART: f64 = 0.25;
/// One word that seems to be somebody else's, with less than this of their voice, isn't a reason to cut a line.
const BLIP: f64 = 0.2;

fn shared(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0.0)
}

/// Which voice said a word: the one heard most during it, or else the nearest.
fn voice_of(word: (f64, f64), turns: &[Turn]) -> (Option<usize>, f64) {
    let mut heard: Vec<(usize, f64)> = vec![];
    for t in turns {
        let s = shared(word, (t.start, t.end));
        if s > 0.0 {
            match heard.iter_mut().find(|h| h.0 == t.voice) {
                Some(h) => h.1 += s,
                None => heard.push((t.voice, s)),
            }
        }
    }
    if let Some(h) = heard.iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
        return (Some(h.0), h.1);
    }
    let gap = |t: &Turn| (t.start - word.1).max(word.0 - t.end);
    let near = turns.iter().filter(|t| gap(t) <= NEAR).min_by(|a, b| gap(a).total_cmp(&gap(b)));
    (near.map(|t| t.voice), 0.0)
}

/// Cuts lines where the voice changes. `lines` has the times of each line's words.
pub fn cut(lines: &[Vec<(f64, f64)>], turns: &[Turn]) -> Vec<Piece> {
    let mut out = vec![];
    for (line, words) in lines.iter().enumerate() {
        let mut runs: Vec<(Option<usize>, Range<usize>, f64)> = vec![];
        for (i, w) in words.iter().enumerate() {
            let (voice, secs) = voice_of(*w, turns);
            match runs.last_mut() {
                Some(r) if r.0 == voice || voice.is_none() => {
                    r.1.end = i + 1;
                    r.2 += secs;
                }
                // words before anybody was heard go with the first voice
                Some(r) if r.0.is_none() => *r = (voice, r.1.start..i + 1, secs),
                _ => runs.push((voice, i..i + 1, secs)),
            }
        }
        // blips go with the voice around them
        let mut k = 0;
        while k < runs.len() {
            if runs.len() > 1 && runs[k].1.len() == 1 && runs[k].2 < BLIP {
                let (_, words, _) = runs.remove(k);
                if k > 0 {
                    runs[k - 1].1.end = words.end;
                    if k < runs.len() && runs[k].0 == runs[k - 1].0 {
                        let next = runs.remove(k);
                        runs[k - 1].1.end = next.1.end;
                        runs[k - 1].2 += next.2;
                    }
                } else {
                    runs[0].1.start = words.start;
                }
            } else {
                k += 1;
            }
        }
        out.extend(runs.into_iter().map(|(voice, range, _)| piece(line, range, voice, words, turns)));
    }
    out
}

fn piece(line: usize, range: Range<usize>, voice: Option<usize>, words: &[(f64, f64)], turns: &[Turn]) -> Piece {
    let span = (words[range.start].0, words[range.end - 1].1);
    // where each voice speaks during the piece, and where only this one does
    let inside: Vec<(usize, f64, f64)> = turns
        .iter()
        .map(|t| (t.voice, t.start.max(span.0), t.end.min(span.1)))
        .filter(|t| t.2 > t.1)
        .collect();
    let mut edges: Vec<f64> = inside.iter().flat_map(|t| [t.1, t.2]).collect();
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let (mut clean, mut both): (Vec<(f64, f64)>, f64) = (vec![], 0.0);
    for e in edges.windows(2) {
        let mid = (e[0] + e[1]) / 2.0;
        let mut there: Vec<usize> = inside.iter().filter(|t| t.1 < mid && t.2 > mid).map(|t| t.0).collect();
        there.sort();
        there.dedup();
        if there.len() > 1 {
            // only counts where something is being said
            both += words[range.clone()].iter().map(|w| shared(*w, (e[0], e[1]))).sum::<f64>();
        } else if there.first().copied() == voice && voice.is_some() {
            match clean.last_mut() {
                Some(c) if e[0] - c.1 < 1e-6 => c.1 = e[1],
                _ => clean.push((e[0], e[1])),
            }
        }
    }
    let said: f64 = words[range.clone()].iter().map(|w| w.1 - w.0).sum();
    Piece { line, words: range, voice, overlap: both >= OVERLAP_SECS && both >= said * OVERLAP_PART, clean }
}

/// Puts pieces of the same line together again that turned out to be the same voice. `same` has a
/// number for each voice; equal numbers are one person.
pub fn join(turns: &[Turn], same: &[usize]) -> Vec<Turn> {
    let mut out: Vec<Turn> = vec![];
    let mut all: Vec<Turn> = turns.iter().map(|t| Turn { voice: same[t.voice], ..*t }).collect();
    all.sort_by(|a, b| (a.voice, a.start).partial_cmp(&(b.voice, b.start)).unwrap());
    for t in all {
        match out.last_mut() {
            Some(l) if l.voice == t.voice && t.start <= l.end => l.end = l.end.max(t.end),
            _ => out.push(t),
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

// ---------------------------------------------------------------------------------------------
// Voiceprints
// ---------------------------------------------------------------------------------------------

pub type Print = Vec<f32>;

pub fn alike(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x * y) as f64).sum()
}

/// The middle of several voiceprints, each with a weight.
pub fn middle<'a>(prints: impl Iterator<Item = (&'a Print, f64)>) -> Option<Print> {
    let mut sum: Vec<f64> = vec![];
    for (p, w) in prints {
        sum.resize(p.len().max(sum.len()), 0.0);
        sum.iter_mut().zip(p).for_each(|(s, x)| *s += *x as f64 * w);
    }
    let n = sum.iter().map(|x| x * x).sum::<f64>().sqrt();
    (n > 1e-9).then(|| sum.iter().map(|x| (x / n) as f32).collect())
}

/// Somebody who's known, with the voiceprints of their samples.
#[derive(Clone, Debug)]
pub struct Known {
    pub id: String,
    /// Waits for a name. Nobody is recognised as this one, but what sounds more like it isn't
    /// somebody else either.
    pub unnamed: bool,
    middle: Print,
    prints: Vec<Print>,
}

impl Known {
    pub fn new(id: &str, prints: Vec<Print>) -> Option<Known> {
        Some(Known { id: id.into(), unnamed: false, middle: middle(prints.iter().map(|p| (p, 1.0)))?, prints })
    }
    /// How alike: to all samples together, or to a single one that's much closer (a shout is
    /// nearer to the sample of a shout than to the middle).
    pub fn alike(&self, p: &[f32]) -> f64 {
        let one = self.prints.iter().map(|x| alike(x, p)).fold(-1.0, f64::max);
        alike(&self.middle, p).max(one - 0.05)
    }
}

/// How well a voiceprint fits the person it's most like.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub id: String,
    /// The chance that it's right, 0 to 1.
    pub sure: f64,
}

/// What a likeness is worth, measured for each model (see voices::MODELS): the weights of the
/// likeness, of the distance to the runner-up and of the length, and a constant.
pub type Weights = [f64; 4];

/// The likeness of a complete stranger, for when there's no runner-up to compare with.
const STRANGER: f64 = 0.2;

pub fn chance(w: &Weights, best: f64, second: f64, secs: f64) -> f64 {
    let x = w[0] * best + w[1] * (best - second.max(STRANGER)) + w[2] * secs.clamp(0.3, 5.0).ln() + w[3];
    1.0 / (1.0 + (-x).exp())
}

/// The person a voiceprint is most like. None if it's more like a voice without a name.
pub fn best(p: &[f32], secs: f64, known: &[Known], w: &Weights) -> Option<Match> {
    let (others, people): (Vec<&Known>, Vec<&Known>) = known.iter().partition(|k| k.unnamed);
    let mut all: Vec<(f64, &Known)> = people.iter().map(|k| (k.alike(p), *k)).collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (s, k) = all.first()?;
    if others.iter().any(|o| o.alike(p) > *s) {
        return None;
    }
    let second = all.get(1).map_or(STRANGER, |x| x.0);
    Some(Match { id: k.id.clone(), sure: chance(w, *s, second, secs) })
}

/// Less clean sound than this says nothing about who it is.
pub const TOO_SHORT: f64 = 0.4;

/// Who said a piece, if that's sure enough. `own` is the match of the piece's voiceprint, `voice`
/// the match of everything that voice said in the clip.
///
/// The piece itself has to point at the person. The rest of what the voice said can back that up,
/// but can't overrule it.
pub fn decide(own: Option<&Match>, voice: Option<&Match>, secs: f64, overlap: bool, sure: f64) -> Option<Match> {
    let own = own?;
    if overlap || secs < TOO_SHORT {
        return None;
    }
    let found = match voice {
        Some(v) if v.id == own.id => Match { id: own.id.clone(), sure: together(own.sure, v.sure) },
        // the voice is clearly somebody else, or it isn't known at all
        _ => Match { id: own.id.clone(), sure: own.sure * 0.9 },
    };
    (found.sure >= sure).then_some(found)
}

/// Two signs that point at the same person. They aren't independent: when a line was given to the
/// wrong voice, that voice backs up the wrong name. So the second one only counts for a quarter,
/// and it's never put down as certain.
fn together(own: f64, voice: f64) -> f64 {
    if voice <= 0.5 {
        return own;
    }
    let odds = |p: f64| (p.clamp(1e-6, 1.0 - 1e-6) / (1.0 - p.clamp(1e-6, 1.0 - 1e-6))).ln();
    let x = odds(own) + 0.25 * odds(voice);
    (1.0 / (1.0 + (-x).exp())).min(0.99)
}

/// Voices that are the same person by the sound of them get the same number.
pub fn same_voices(prints: &[Option<Print>], secs: &[f64], w: &Weights) -> Vec<usize> {
    let mut group: Vec<usize> = (0..prints.len()).collect();
    let mut left: Vec<(usize, Print, f64)> = prints.iter().enumerate().filter_map(|(i, p)| Some((i, p.clone()?, secs[i]))).collect();
    loop {
        // the two that are most alike
        let mut top: Option<(f64, usize, usize)> = None;
        for a in 0..left.len() {
            for b in a + 1..left.len() {
                let s = alike(&left[a].1, &left[b].1);
                if chance(w, s, STRANGER, left[a].2.min(left[b].2)) >= 0.8 && top.is_none_or(|t| s > t.0) {
                    top = Some((s, a, b));
                }
            }
        }
        let Some((_, a, b)) = top else { return group };
        let (from, p, n) = left.remove(b);
        let to = left[a].0;
        let Some(m) = middle([(&left[a].1, left[a].2), (&p, n)].into_iter()) else { return group };
        left[a] = (to, m, left[a].2 + n);
        group.iter_mut().filter(|g| **g == from).for_each(|g| *g = to);
    }
}

/// Picks up to `n` different-sounding items for a person's samples: the longest, the loudest, and
/// then each time the one least like those already picked. `items`: voiceprint, seconds, loudness.
pub fn varied(items: &[(Print, f64, f64)], n: usize) -> Vec<usize> {
    let Some(mid) = middle(items.iter().map(|x| (&x.0, x.1.min(5.0)))) else { return vec![] };
    // something that hardly sounds like the rest is probably somebody else
    let ok: Vec<usize> = (0..items.len()).filter(|i| alike(&items[*i].0, &mid) >= 0.35).collect();
    let by = |f: &dyn Fn(usize) -> f64, not: &[usize]| ok.iter().copied().filter(|i| !not.contains(i)).max_by(|a, b| f(*a).total_cmp(&f(*b)));
    let mut out = vec![];
    out.extend(by(&|i| items[i].1.min(6.0) + alike(&items[i].0, &mid), &out));
    out.extend(by(&|i| items[i].2, &out));
    while out.len() < n {
        let new = by(&|i| -out.iter().map(|o| alike(&items[i].0, &items[*o].0)).fold(-1.0, f64::max), &out);
        let Some(i) = new else { break };
        out.push(i);
    }
    out.truncate(n);
    out
}

// ---------------------------------------------------------------------------------------------
// The readable report
// ---------------------------------------------------------------------------------------------

/// "[00:06.2] Josh (93%): text"
pub fn report_line(start: f64, speaker: &str, sure: Option<f64>, text: &str) -> String {
    let tenths = (start.max(0.0) * 10.0).round() as u64;
    let (s, h) = (tenths / 10, tenths / 36000);
    let hours = if h > 0 { format!("{h}:") } else { String::new() };
    let who = if speaker.is_empty() { UNSURE } else { speaker };
    let how = sure.map(|c| format!(" ({:.0}%)", c * 100.0)).unwrap_or_default();
    format!("[{hours}{:02}:{:02}.{}] {who}{how}: {text}", s / 60 % 60, s % 60, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(voice: usize, start: f64, end: f64) -> Turn {
        Turn { start, end, voice }
    }
    /// Words of half a second, one after another from `at` on.
    fn words(at: f64, n: usize) -> Vec<(f64, f64)> {
        (0..n).map(|i| (at + i as f64 * 0.5, at + i as f64 * 0.5 + 0.5)).collect()
    }
    fn runs(p: &[Piece]) -> Vec<(usize, Range<usize>, Option<usize>)> {
        p.iter().map(|p| (p.line, p.words.clone(), p.voice)).collect()
    }

    #[test]
    fn a_line_is_cut_where_the_voice_changes() {
        let p = cut(&[words(0.0, 4), words(5.0, 2)], &[t(0, 0.0, 1.1), t(1, 1.1, 2.0), t(0, 5.0, 6.0)]);
        assert_eq!(runs(&p), [(0, 0..2, Some(0)), (0, 2..4, Some(1)), (1, 0..2, Some(0))]);
        assert!(p.iter().all(|p| !p.overlap));
        assert!((p[0].secs() - 1.0).abs() < 1e-9 && (p[1].secs() - 0.9).abs() < 1e-9);
    }

    #[test]
    fn a_blip_or_a_silent_word_doesnt_cut() {
        // 0.1 s of somebody else under the third word
        let p = cut(&[words(0.0, 5)], &[t(0, 0.0, 1.0), t(1, 1.1, 1.2), t(0, 1.5, 2.5)]);
        assert_eq!(runs(&p), [(0, 0..5, Some(0))]);
        // nobody heard under the first and the last word
        let p = cut(&[words(0.0, 4)], &[t(3, 0.95, 1.5)]);
        assert_eq!(runs(&p), [(0, 0..4, Some(3))]);
        // nobody at all
        let p = cut(&[words(0.0, 2)], &[t(0, 9.0, 10.0)]);
        assert_eq!((runs(&p), p[0].secs()), (vec![(0, 0..2, None)], 0.0));
        assert!(cut(&[vec![]], &[t(0, 0.0, 1.0)]).is_empty());
    }

    #[test]
    fn talking_over_each_other_is_seen() {
        let p = cut(&[words(0.0, 4)], &[t(0, 0.0, 2.0), t(1, 0.5, 1.5)]);
        assert!(p.iter().any(|p| p.overlap));
        // only a moment at the end
        let p = cut(&[words(0.0, 4)], &[t(0, 0.0, 2.0), t(1, 1.9, 3.0)]);
        assert_eq!((p.len(), p[0].overlap), (1, false));
        assert_eq!(p[0].clean, [(0.0, 1.9)]);
    }

    const W: Weights = [13.0, 4.3, -1.6, -5.0];
    fn known() -> Vec<Known> {
        vec![Known::new("josh", vec![vec![1.0, 0.0, 0.0]]).unwrap(), Known::new("ali", vec![vec![0.0, 1.0, 0.0]]).unwrap()]
    }

    #[test]
    fn never_forces_a_guess() {
        let at = |p: &[f32], secs| best(p, secs, &known(), &W).unwrap();
        let m = at(&[0.8, 0.1, 0.59], 3.0);
        assert!(m.id == "josh" && m.sure > 0.95, "{m:?}");
        // a stranger, and somebody halfway between two people
        assert!(at(&[0.2, 0.1, 0.97], 3.0).sure < 0.1);
        assert!(at(&[0.45, 0.42, 0.79], 3.0).sure < 0.6);
        assert!(best(&[1.0, 0.0, 0.0], 3.0, &[], &W).is_none());
        // two people who sound alike, and only Josh has a name: the other one isn't called Josh
        let james = [0.8, 0.0, 0.6];
        assert!(at(&james, 3.0).sure > 0.95);
        let mut both = known();
        both.push(Known { unnamed: true, ..Known::new("v-1", vec![james.to_vec()]).unwrap() });
        assert!(best(&james, 3.0, &both, &W).is_none());
        assert_eq!(best(&[0.99, 0.0, 0.14], 3.0, &both, &W).unwrap().id, "josh");

        let is = |id: &str, sure| Match { id: id.into(), sure };
        let josh = is("josh", 0.9);
        assert!(decide(Some(&josh), Some(&josh), 2.0, false, 0.8).unwrap().sure > 0.9);
        assert!(decide(Some(&josh), Some(&josh), 2.0, true, 0.8).is_none()); // talking over each other
        assert!(decide(Some(&josh), Some(&josh), 0.3, false, 0.8).is_none()); // too short
        assert!(decide(None, Some(&josh), 2.0, false, 0.1).is_none());
        // backed up by the rest of the voice, but never named by it alone
        let maybe = is("josh", 0.7);
        assert!(decide(Some(&maybe), None, 2.0, false, 0.8).is_none());
        assert!(decide(Some(&maybe), Some(&is("josh", 0.99)), 2.0, false, 0.8).is_some());
        assert!(decide(Some(&is("ali", 0.7)), Some(&is("josh", 0.99)), 2.0, false, 0.8).is_none());
    }

    #[test]
    fn one_person_heard_as_two_voices_is_put_together() {
        let p = |x: f32, y: f32| Some(middle([(&vec![x, y, 0.1], 1.0)].into_iter()).unwrap());
        assert_eq!(same_voices(&[p(1.0, 0.0), p(0.0, 1.0), p(1.0, 0.2), None], &[4.0, 4.0, 4.0, 0.0], &W), [0, 1, 0, 3]);
        let j = join(&[t(0, 0.0, 1.0), t(1, 1.0, 2.0), t(2, 0.5, 3.0)], &[0, 1, 0]);
        assert_eq!(j, [t(0, 0.0, 3.0), t(1, 1.0, 2.0)]);
    }

    #[test]
    fn samples_are_varied() {
        let x = |a: f32, b: f32, secs, loud| (middle([(&vec![a, b, 0.0], 1.0)].into_iter()).unwrap(), secs, loud);
        // the longest, the loudest, and the most different one; not the one that's somebody else
        let all = [x(1.0, 0.1, 6.0, -20.0), x(1.0, 0.1, 2.0, -20.0), x(1.0, 0.5, 2.0, -22.0), x(1.0, 0.2, 2.0, -8.0), x(-1.0, 0.3, 2.0, -20.0)];
        assert_eq!(varied(&all, 3), [0, 3, 2]);
        assert_eq!(varied(&all, 9).len(), 4);
        assert!(varied(&[], 3).is_empty());
    }

    #[test]
    fn report_lines() {
        assert_eq!(report_line(6.21, "Josh", Some(0.93), "text"), "[00:06.2] Josh (93%): text");
        assert_eq!(report_line(3725.96, UNSURE, None, "eh?"), "[1:02:06.0] unsure: eh?");
        assert_eq!(report_line(59.97, "Stuart", None, "a"), "[01:00.0] Stuart: a");
    }
}

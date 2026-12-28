//! Which of a video's audio tracks have voices on them.
//!
//! There are two kinds: your microphone, and the voice chat (everybody else). Recorders give
//! tracks names, so those say which is which. Many videos have only one track, or tracks without
//! names. Then everybody is on the first one, the one every player plays, and it's read as the
//! voice chat: who says what is worked out from the voices.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::app::*;
use crate::media::probe;

/// [microphone, voice chat], counted from 1. 0 = there is none.
pub type Pair = [i64; 2];

const CHAT: [&str; 21] = [
    "discord", "chat", "voicechat", "voice", "voices", "friend", "friends", "comms", "vc", "voip", "teamspeak", "ts3", "mumble", "party",
    "team", "teams", "squad", "skype", "zoom", "guest", "guests",
];
/// Everything the PC plays: the friends are on it, between the sounds of the game.
const PLAYED: [&str; 3] = ["desktop", "speakers", "headphones"];

fn words(title: &str) -> Vec<String> {
    title.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

fn is_mic(title: &str) -> bool {
    // "Mic/Aux", "Mic2", "Microphone", "Mikrofon", "My voice". Not "Microsoft Teams"
    words(title).iter().any(|w| {
        matches!(w.as_str(), "my" | "me") || w.starts_with("microph") || w.starts_with("mikro") || w.trim_end_matches(|c: char| c.is_ascii_digit()) == "mic"
    })
}

fn has(title: &str, any: &[&str]) -> bool {
    words(title).iter().any(|w| any.contains(&w.as_str()))
}

/// The tracks whose names say that they only have voices.
pub fn named(titles: &[String]) -> Pair {
    let nth = |ok: &dyn Fn(&str) -> bool| titles.iter().position(|t| ok(t)).map_or(0, |i| i as i64 + 1);
    // "Mic + Discord": everybody on one track
    let both = nth(&|t| is_mic(t) && has(t, &CHAT) && !words(t).contains(&"my".into()));
    let my = nth(&|t| is_mic(t) && (!has(t, &CHAT) || words(t).contains(&"my".into())));
    let chat = nth(&|t| has(t, &CHAT) && !is_mic(t));
    if chat == 0 && both > 0 {
        return [0, both];
    }
    [my, chat]
}

/// The tracks to transcribe.
pub fn guess(titles: &[String]) -> Pair {
    match named(titles) {
        [0, 0] => [0, i64::from(!titles.is_empty())],
        [my, 0] => [my, titles.iter().position(|t| has(t, &PLAYED) && !is_mic(t)).map_or(0, |i| i as i64 + 1)],
        found => found,
    }
}

/// The tracks that were chosen in Settings. None = they're looked for in each video.
pub fn chosen() -> Option<Pair> {
    let c = lock(&st().cfg);
    (!c.tr_find).then_some([c.tr_mic, c.tr_discord])
}

/// ffmpeg doesn't put the names of tracks into an .mp4, except this one, so exports get theirs
/// that way. Arguments for ffmpeg.
pub fn keep_names(audio: &[(String, String)]) -> Vec<String> {
    let named = audio.iter().enumerate().filter(|(_, a)| !a.1.is_empty());
    named.flat_map(|(i, a)| [format!("-metadata:s:a:{i}"), format!("handler_name={}", a.1)]).collect()
}

/// Is that a name somebody gave the track? Programs that write .mp4 files fill in their own.
pub fn real_name(handler: &str) -> bool {
    let h = handler.to_lowercase();
    !h.trim().is_empty() && !["handler", "hdlr", "media", "mainconcept", "apple", "soun"].iter().any(|w| h.contains(w))
}

/// The names of a video's audio tracks. Remembered, because a whole folder can be asked about.
pub fn titles(clip: &str) -> Result<Vec<String>, String> {
    type Known = HashMap<String, ((u64, i64), Vec<String>)>;
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let stamp = crate::shelf::stamp(clip);
    if let (Some(s), Some((was, t))) = (stamp, lock(&KNOWN).as_ref().and_then(|k| k.get(clip)).cloned()) {
        if s == was {
            return Ok(t);
        }
    }
    let t: Vec<String> = probe(clip)?.audio.into_iter().map(|a| a.1).collect();
    if let Some(s) = stamp {
        lock(&KNOWN).get_or_insert_with(HashMap::new).insert(clip.into(), (s, t.clone()));
    }
    Ok(t)
}

/// Finds the tracks of each of these videos. [0, 0] = no sound, or it can't be read.
pub fn find(clips: &[String]) -> Vec<Pair> {
    let found = Mutex::new(vec![[0, 0]; clips.len()]);
    let at = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..clips.len().min(6) {
            s.spawn(|| loop {
                let i = at.fetch_add(1, Ordering::SeqCst);
                let Some(c) = clips.get(i).filter(|_| !stopping()) else { return };
                let pair = titles(c).map(|t| guess(&t)).unwrap_or_default();
                lock(&found)[i] = pair;
            });
        }
    });
    found.into_inner().unwrap_or_else(|e| e.into_inner())
}

/// The tracks for one video: the chosen ones, or what's found in it.
pub fn of(clip: &str) -> Pair {
    chosen().unwrap_or_else(|| titles(clip).map(|t| guess(&t)).unwrap_or_default())
}

/// The ones of those with nothing but voices on them, for listening without the game.
pub fn voices_only(clip: &str) -> Pair {
    chosen().unwrap_or_else(|| {
        let t = titles(clip).unwrap_or_default();
        let n = named(&t);
        if n == guess(&t) { n } else { [0, 0] }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_into_an_mp4() {
        let a = |t: &str| ("aac".to_string(), t.to_string());
        assert_eq!(keep_names(&[a("Mix"), a(""), a("Mic")]), ["-metadata:s:a:0", "handler_name=Mix", "-metadata:s:a:2", "handler_name=Mic"]);
        assert!(real_name("Voice chat") && real_name("Mic/Aux"));
        assert!(!["", "SoundHandler", "Core Media Audio", "ISO Media file produced by Google Inc.", "#Mainconcept MP4 Sound Media Handler"].iter().any(|h| real_name(h)));
    }

    #[test]
    fn voices_are_found_by_name() {
        let g = |t: &[&str]| guess(&t.iter().map(|t| t.to_string()).collect::<Vec<_>>());
        assert_eq!(g(&["Mix", "Mic", "Game", "Discord"]), [2, 4]);
        assert_eq!(g(&["Voice chat", "Mic/Aux"]), [2, 1]);
        assert_eq!(g(&["Game", "Microsoft Teams", "Mikrofon"]), [3, 2]);
        assert_eq!(g(&["All", "My voice", "Friends"]), [2, 3]);
        assert_eq!(g(&["All", "MIC1", "TeamSpeak 3"]), [2, 3]);
        // everybody on one track
        assert_eq!(g(&["Game", "Mic + Discord"]), [0, 2]);
        assert_eq!(g(&["Mic", "Discord", "Mic + Discord"]), [1, 2]);
        assert_eq!(g(&[""]), [0, 1]);
        assert_eq!(g(&["Stereo"]), [0, 1]);
        assert_eq!(g(&["Track1", "Track2", "Track3"]), [0, 1]);
        assert_eq!(g(&["Mix", "Game"]), [0, 1]);
        // the friends are in what the PC plays
        assert_eq!(g(&["Desktop Audio", "Mic/Aux"]), [2, 1]);
        assert_eq!(g(&["Mix", "Mic"]), [2, 0]);
        assert_eq!(g(&["Mic"]), [1, 0]);
        assert_eq!(g(&[]), [0, 0]);
        // those aren't only voices
        assert_eq!(named(&["Desktop Audio".into(), "Mic/Aux".into()]), [2, 0]);
        assert_eq!(named(&["Game".into()]), [0, 0]);
    }
}

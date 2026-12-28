"""Clip Creator's transcription worker.

The app starts this with its own Python (in the Whisper folder), sends one job per line on
standard input and reads one answer per line from standard output, both as JSON. It keeps the
models loaded between jobs and ends when the app closes its input, which frees the graphics
memory. It never sees the videos, only an audio file the app made from one track.

    worker.py --root DIR                 wait for jobs
    worker.py --root DIR --check         say whether the graphics card can be used
    worker.py --root DIR --fetch MODEL   download a model (the only time it uses the internet)
    worker.py --root DIR --count MODEL   measure a word list (sent on standard input)

A job:     {"id": "...", "audio": "track.pcm", "model": "large-v3", "words": "Ana, Valorant",
            "language": "en", "use": "balanced"}
           The audio is 16 kHz mono, 16-bit. "words" is the word list, "" for none. "language" is
           "auto" to let Whisper find out. "use" is how hard the graphics card works (see USE).
           With "model" set to Parakeet's name it's the second opinion: "words" isn't used, and
           "whisper" has the segments Whisper found, to compare with.
Answers:   {"id": "...", "event": "progress", "value": 0.4, "phase": "..."}
           {"id": "...", "event": "result", "language": "en", "segments": [...]}
           A second opinion on "whisper" adds "whisper": those segments with the doubtful words
           that Parakeet heard as well put right.
           {"id": "...", "event": "error", "message": "..."}
"""

import argparse
import ctypes
import faulthandler
import glob
import json
import math
import os
import sys
import threading
import time

RATE = 16000
MODELS = {
    "large-v3": "Systran/faster-whisper-large-v3",
    "large-v3-turbo": "mobiuslabsgmbh/faster-whisper-large-v3-turbo",
}
# The second opinion: NVIDIA's Parakeet (English), run on the processor by onnx-asr, which is in
# the "parakeet" folder. This is always the same version of the model.
PARAKEET = "parakeet-tdt-0.6b-v2"
PARAKEET_FROM = ("istupakov/parakeet-tdt-0.6b-v2-onnx", "13288b36e8b7a7e90d46f10cae60d9c5ec7b1d45")
# The longest word list, in Whisper's own tokens (pieces of words). faster-whisper keeps half of
# the model's 448 tokens for it and silently cuts off the rest, so longer lists are refused.
WORDS_LIMIT = 448 // 2 - 1
# Graphics card use: how long to rest after each stretch of sound, as a multiple of the time it
# took. Only the pace changes: the model and its settings are the same.
USE = {"full": 0.0, "balanced": 1.0, "light": 3.0}
# How sure the voice detector must be of a voice (0 to 1) for a word not to be marked as misplaced.
FAINT_VOICE = 0.1
# A voice that begins this soon after a word ends (in seconds) is still that word.
BESIDE = 0.15
# "Almost no sound" under a word, in dB: this far below how loud the words of the track usually
# are, and in any case below SILENT.
SILENT_BELOW = 45.0
SILENT = -65.0
# A word moves to a voice that begins within it. It moves out of its own time by up to this many
# seconds. It only moves further when that puts it directly before the next word (closer than this)
# and there's clear speech at the new time.
FAR = 0.3
CLEAR_VOICE = 0.5
# A whole line is doubtful when its loudest sound is this many dB below the track's usual words,
# more than half of it is silent, and there's a voice in less than a quarter of it. Somebody who
# just talks quietly has a voice under most of their words.
FAINT_LINE = 12.0

# Answers go to the real standard output. Anything the libraries print goes to standard error.
_out = os.fdopen(os.dup(sys.stdout.fileno()), "w", encoding="utf-8", newline="\n")
os.dup2(sys.stderr.fileno(), sys.stdout.fileno())
sys.stdout = sys.stderr


def say(**kw):
    _out.write(json.dumps(kw, ensure_ascii=False) + "\n")
    _out.flush()


def set_environment(root, online):
    models = os.path.join(root, "models")
    os.makedirs(models, exist_ok=True)
    os.environ["HF_HOME"] = os.path.join(models, "hf")
    # nothing is reported to anyone, and transcribing works without a connection
    os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"
    os.environ["DO_NOT_TRACK"] = "1"
    os.environ["TOKENIZERS_PARALLELISM"] = "false"
    if not online:
        os.environ["HF_HUB_OFFLINE"] = "1"
    return models


def load_gpu_libraries():
    """Loads NVIDIA's libraries from this Python's own packages, so CTranslate2 finds them."""
    if os.name != "nt":
        return
    import site

    for package in site.getsitepackages():
        for folder in glob.glob(os.path.join(package, "nvidia", "*", "bin")):
            os.add_dll_directory(folder)
            os.environ["PATH"] = folder + os.pathsep + os.environ.get("PATH", "")
            for library in sorted(glob.glob(os.path.join(folder, "*.dll"))):
                if not os.path.basename(library).startswith("nvblas"):
                    ctypes.CDLL(library)


def read_words(found):
    """Whisper's own words and times, in order. "confidence" is its probability for the word."""
    words, at = [], found.start
    for w in found.words or []:
        text = w.word.strip()
        if text:
            start = max(w.start, at)
            at = max(w.end, start + 0.01)
            words.append(
                {
                    "word": text,
                    "start": round(start, 3),
                    "end": round(at, 3),
                    "confidence": round(min(max(w.probability, 0.0), 1.0), 3),
                    "written": w.word,  # with its space, for the text of a segment
                }
            )
            if words[-1]["start"] != round(w.start, 3):
                words[-1]["start_raw"] = round(w.start, 3)
    return words


class Sound:
    """How loud a track is, and where somebody speaks on it."""

    def __init__(self, audio, words):
        import numpy as np
        from faster_whisper.vad import get_vad_model

        step = 512  # samples the voice detector looks at in one go
        self.length = len(audio) / RATE
        self.seconds = step / RATE
        self.sure = get_vad_model()(np.pad(audio, (0, -len(audio) % step))).reshape(-1)
        self.voice = self.sure >= 0.3
        # how loud each 20 ms is, in dB
        x = audio[: len(audio) // 320 * 320].reshape(-1, 320)
        self.level = 10 * np.log10((x**2).mean(axis=1) + 1e-10)
        talking = [
            self.loudest(w["start"], w["end"])
            for w in words
            if self.voice[self.frame(w["start"]) : self.frame(w["end"]) + 1].any()
        ]
        # how loud the words of this track usually are
        self.usual = float(np.median(talking)) if talking else None
        self.silence = max(self.usual - SILENT_BELOW, SILENT) if talking else SILENT

    def frame(self, t):
        return min(max(int(t / self.seconds), 0), len(self.voice))

    def loudness(self, start, end):
        return self.level[max(int(start * 50), 0) : int(end * 50) + 1]

    def loudest(self, start, end):
        part = self.loudness(start, end)
        return float(part.max()) if len(part) else -100.0


def check_against_sound(words, audio):
    """Compares the words with the sound under them, and corrects start times. Nothing is deleted.

    A word that starts in the pause before it gets its start moved to where the voice begins. A word
    left behind before a pause moves to the voice right before the next word. FAR says when a longer
    move is allowed. Whisper's own time stays in "start_raw". The rest is only marked:
    timing_suspect      nobody speaks where the word is, or the voice begins too far away to be sure
    possibly_invented   there's almost no sound there
    """
    import numpy as np

    sound = Sound(audio, words)
    sure, voice, seconds, frame, usual = sound.sure, sound.voice, sound.seconds, sound.frame, sound.usual

    def move(w, start, end, following):
        """Moves the word, or marks it if that's too far to be sure."""
        start, end = round(max(w["start"], start), 3), round(end, 3)
        if start == w["start"]:
            return
        if start - w["start"] > FAR and start >= w["end"]:
            # the detector takes a moment to be sure, longer than a word like "I"
            heard = sure[frame(start) : frame(end + 0.1) + 1]
            if following is None or following - end >= FAR or not (heard >= CLEAR_VOICE).any():
                w["timing_suspect"] = True
                return
        w.setdefault("start_raw", w["start"])
        w["start"], w["end"] = start, end

    # from the last word to the first, so the word after each one is already in its place
    for i in range(len(words) - 1, -1, -1):
        w = words[i]
        first, last = frame(w["start"]), min(frame(w["end"]) + 1, len(voice))
        begins, quiet = None, 0
        for k in range(first, last):
            if not voice[k]:
                quiet += 1
                continue
            # silence at the start of the word, or a longer one after the end of the word before
            if quiet * seconds >= (0.1 if quiet == k - first else 0.25):
                begins = k * seconds
            quiet = 0
        heard = sum(voice[first:last]) * seconds
        # the voice that begins right at the end of the word, if any
        beside = next((k * seconds for k in range(last, frame(w["end"] + BESIDE) + 1) if k < len(voice) and voice[k]), None)
        following = words[i + 1]["start"] if i + 1 < len(words) else None
        until = sound.length if following is None else following
        if begins is not None:
            # the detector is a touch late
            move(w, min(begins - 0.03, w["end"] - 0.05), w["end"], following)
        elif quiet * seconds >= 0.1 and beside is not None and until > beside + 0.03:
            # Whisper ended the word just as it began
            start = max(w["start"], beside - 0.03)
            move(w, start, max(w["end"], min(until, start + 0.3)), following)
        elif not (sure[max(first - 3, 0) : last + 3] >= FAINT_VOICE).any() or (
            # or it starts under the end of the word before, then runs on into a pause
            quiet * seconds >= 0.4 and heard <= 0.35 and beside is None
        ):
            # where the voice that leads into the next word begins, if there's room for a word
            k = frame(following) if following is not None else 0
            while k > last and voice[k - 1]:
                k -= 1
            start = k * seconds - 0.03
            if following is not None and k > last and 0.08 <= following - start <= 0.6:
                move(w, start, following, following)
            else:
                w["timing_suspect"] = True

    for w in words:
        if sound.loudest(w["start"] - 0.1, w["end"] + 0.1) < sound.silence:
            w["possibly_invented"] = True
    for line in split_at_pauses(words):
        under = np.concatenate([sound.loudness(w["start"], w["end"]) for w in line])
        voiced = np.concatenate([voice[frame(w["start"]) : frame(w["end"]) + 1] for w in line])
        if usual is None or not len(under) or not len(voiced):
            continue
        if under.max() < usual - FAINT_LINE and (under < SILENT).mean() > 0.5 and voiced.mean() < 0.25:
            for w in line:
                w["possibly_invented"] = True


def split_at_pauses(words):
    """The words in lines, with a new line wherever there's more than a second between two words."""
    out = []
    for w in words:
        if not out or w["start"] - out[-1][-1]["end"] > 1.0:
            out.append([])
        out[-1].append(w)
    return out


def make_segments(parts):
    """The segments, from the words of each of Whisper's own segments."""
    parts = [list(part) for part in parts if part]
    # a last word that was moved up to the first word of the next segment belongs there
    for part, after in zip(parts, parts[1:]):
        w = part[-1]
        if w["start"] - w.get("start_raw", w["start"]) > FAR and after[0]["start"] - w["end"] < FAR:
            after.insert(0, part.pop())
    return [
        {
            "start": line[0]["start"],
            "end": line[-1]["end"],
            "text": "".join(w["written"] for w in line).strip(),
            "words": [{k: v for k, v in w.items() if k != "written"} for w in line],
        }
        for part in parts
        for line in split_at_pauses(part)
    ]


def parakeet_words(heard, start, end):
    """Puts Parakeet's pieces of words together. "confidence" is that of its least sure piece."""
    words = []
    pieces = zip(heard.tokens or [], heard.timestamps or [], heard.end_timestamps or [], heard.logprobs or [])
    for text, begins, ends, sure in pieces:
        begins, ends, sure = start + float(begins), min(start + float(ends), end), min(math.exp(float(sure)), 1.0)
        if text.startswith(" ") or not words:
            words.append({"word": "", "start": round(begins, 3), "end": 0.0, "confidence": 1.0, "written": ""})
        w = words[-1]
        w["written"] += text
        w["word"] = w["written"].strip()
        w["end"] = round(max(ends, w["start"] + 0.01), 3)
        w["confidence"] = round(min(w["confidence"], sure), 3)
    return [w for w in words if w["word"]]


def count_tokens(tokenizer, words):
    """Counted the way faster-whisper does it."""
    return len(tokenizer.encode(" " + words.strip(), add_special_tokens=False).ids) if words.strip() else 0


def plain(word):
    """A word without capitals and punctuation, to compare it."""
    return "".join(c for c in word.lower() if c.isalnum() or c == "'")


def with_spaces(segment):
    """The segment's words, each with "written": how it's written in the text, with its space."""
    words, text, at = [dict(w) for w in segment["words"]], segment["text"], 0
    for w in words:
        found = text.find(w["word"], at)
        until = found + len(w["word"]) if found >= 0 else at
        w["written"] = text[at:until] if found > 0 else " " + w["word"]
        at = until
    return words


def confirm(segments, heard, audio):
    """Whisper's segments, with the doubtful words that Parakeet heard in the same place put right.

    Such a word was said, so "possibly_invented" goes and "heard_by_parakeet" says why. It moves to
    Parakeet's time if it was in silence or "timing_suspect", but only if there's sound at that
    time: Parakeet's times can be a little early.
    """
    parts = [with_spaces(s) for s in segments]
    words = [w for part in parts for w in part]
    doubtful = [w for w in words if w.get("timing_suspect") or w.get("possibly_invented")]
    if not doubtful:
        return segments
    sound = Sound(audio, words)
    other = [w for s in heard for w in s["words"] if w["confidence"] >= 0.5]
    # what Parakeet heard as a word that isn't in doubt can't be another one too
    used = {
        i
        for i, p in enumerate(other)
        for w in words
        if plain(w["word"]) == plain(p["word"]) and abs(w["start"] - p["start"]) < 0.25 and not any(w is d for d in doubtful)
    }
    for i in range(len(words) - 1, -1, -1):
        w = words[i]
        if not any(w is d for d in doubtful):
            continue
        after = words[i - 1]["end"] if i else 0.0
        before = words[i + 1]["start"] if i + 1 < len(words) else sound.length
        same = [
            k
            for k, p in enumerate(other)
            if k not in used and plain(p["word"]) == plain(w["word"]) and after - FAR <= p["start"] <= before + FAR
        ]
        if not same or not plain(w["word"]):
            continue
        k = min(same, key=lambda k: abs(other[k]["start"] - w["start"]))
        used.add(k)
        start = round(max(other[k]["start"], after), 3)
        audible = lambda t: sound.loudest(t, t + 0.1) >= sound.silence
        cleared = w.pop("possibly_invented", False)
        if abs(start - w["start"]) <= BESIDE and audible(w["start"]):
            cleared = w.pop("timing_suspect", False) or cleared
        elif (w.get("timing_suspect") or not audible(w["start"])) and audible(start) and before - start >= 0.05:
            cleared = w.pop("timing_suspect", False) or cleared
            w.setdefault("start_raw", w["start"])
            if not start + 0.05 <= w["end"] <= before:
                w["end"] = round(min(before, max(other[k]["end"], start + 0.05)), 3)
            w["start"] = start
        if cleared:
            w["heard_by_parakeet"] = True
    return make_segments(parts)


class Pace:
    """Rests between pieces of work, so other programs get their turn on the graphics card."""

    def __init__(self, rest):
        self.rest = rest
        self.since = time.monotonic()

    def breathe(self):
        if self.rest:
            time.sleep(min((time.monotonic() - self.since) * self.rest, 10.0))
        self.since = time.monotonic()


class Worker:
    def __init__(self, models, device):
        self.models = models
        self.device = device
        self.model = None
        self.name = None
        self.parakeet = None

    def load(self, name):
        from faster_whisper import WhisperModel

        self.model = self.name = None  # frees the one before
        folder = os.path.join(self.models, name)
        if not os.path.isfile(os.path.join(folder, "model.bin")):
            raise RuntimeError(f"The {name} model isn't downloaded. Download it in Settings > Transcripts.")
        self.model = WhisperModel(
            folder,
            device=self.device,
            compute_type="float16" if self.device == "cuda" else "int8",
            local_files_only=True,
        )
        self.name = name

    def load_parakeet(self):
        import onnxruntime

        sys.path.append(os.path.join(os.path.dirname(self.models), "parakeet"))
        import onnx_asr

        options = onnxruntime.SessionOptions()
        # a few of the processor's cores, so exports and other programs keep the rest
        options.intra_op_num_threads = min(4, max(1, (os.cpu_count() or 2) // 4))
        options.inter_op_num_threads = 1
        self.parakeet = onnx_asr.load_model(
            "nemo-parakeet-tdt-0.6b-v2",
            path=os.path.join(self.models, PARAKEET),
            quantization="int8",
            sess_options=options,
            providers=["CPUExecutionProvider"],
        ).with_timestamps()

    def second_opinion(self, audio, progress, pace):
        """What Parakeet hears, in the same form as Whisper's segments."""
        from faster_whisper.vad import VadOptions, get_speech_timestamps

        spoken = get_speech_timestamps(
            audio, VadOptions(min_silence_duration_ms=1000, speech_pad_ms=300, max_speech_duration_s=30)
        )
        out = []
        for part in spoken:
            heard = self.parakeet.recognize(audio[part["start"] : part["end"]])
            words = parakeet_words(heard, part["start"] / RATE, part["end"] / RATE)
            out += make_segments([words])
            progress(0.02 + 0.97 * part["end"] / len(audio), "Second opinion")
            pace.breathe()
        return out

    def run(self, job):
        import numpy as np

        progress = lambda v, phase: say(id=job["id"], event="progress", value=round(v, 3), phase=phase)
        audio = np.fromfile(job["audio"], dtype="<i2").astype(np.float32) / 32768.0
        # "" = not known yet
        spoken = job.get("language", "en").replace("auto", "")
        # a track with nothing on it (voice chat closed, mic muted) has no words to find
        if audio.size < RATE // 10 or float(np.abs(audio).max()) < 0.001:
            return {"segments": [], "language": spoken}
        if job["model"] == PARAKEET:
            if self.parakeet is None:
                progress(0.0, "Loading Parakeet")
                self.load_parakeet()
            progress(0.02, "Second opinion")
            heard = self.second_opinion(audio, progress, Pace(USE.get(job.get("use"), USE["balanced"])))
            return {"segments": heard, "whisper": confirm(job.get("whisper") or [], heard, audio)}
        if self.name != job["model"]:
            progress(0.0, "Loading Whisper")
            # if it gets stuck, the log says where (the app gives up after 5 minutes)
            faulthandler.dump_traceback_later(120, file=sys.stderr)
            try:
                self.load(job["model"])
            finally:
                faulthandler.cancel_dump_traceback_later()
        words = job.get("words", "").strip()
        n = count_tokens(self.model.hf_tokenizer, words)
        if n > WORDS_LIMIT:
            raise RuntimeError(f"The word list is too long for Whisper ({n} of {WORDS_LIMIT}). Shorten it in Settings > Transcripts, then retry.")

        progress(0.02, "Listening")
        pace = Pace(USE.get(job.get("use"), USE["balanced"]))
        found, info = self.model.transcribe(
            audio,
            language=spoken or None,
            language_detection_segments=4,  # up to two minutes of speech, only used without a language
            vad_filter=True,
            word_timestamps=True,
            condition_on_previous_text=False,
            hotwords=words or None,
        )
        out = []
        for s in found:  # each one is worked out as it's asked for
            out.append(read_words(s))
            progress(0.02 + 0.97 * min(s.end / info.duration, 1.0), "Listening")
            pace.breathe()
        words = [w for part in out for w in part]
        if not words:
            return {"segments": [], "language": spoken}
        check_against_sound(words, audio)
        return {"segments": make_segments(out), "language": info.language}


def plain_error(e):
    text = " ".join(str(e).split()) or type(e).__name__
    if "out of memory" in text.lower():
        return "The graphics card ran out of memory. Close other programs that use it, then retry."
    return text[:400]


def job_lines():
    """The lines on standard input, until the app closes it.

    On Windows this looks for input before reading it, and never sits in a read. While one thread
    waits in a read on a pipe, Windows makes everything else that touches standard input wait too,
    and that includes loading some libraries: Whisper would hang while it loads.
    """
    if os.name != "nt":
        yield from sys.stdin.buffer
        return
    import _winapi
    import msvcrt

    fd = sys.stdin.fileno()
    pipe = msvcrt.get_osfhandle(fd)
    rest = b""
    while True:
        try:
            waiting = _winapi.PeekNamedPipe(pipe, 0)[0]
            data = os.read(fd, waiting) if waiting else b""
        except OSError:  # closed by the app
            return
        if not data:
            time.sleep(0.1)
            continue
        *lines, rest = (rest + data).split(b"\n")
        yield from lines


def serve(models, device):
    worker = Worker(models, device)
    jobs, ready = [], threading.Semaphore(0)

    def read():
        # reading on its own thread, so closing the app ends the worker even mid-job
        for line in job_lines():
            if line.strip():
                jobs.append(json.loads(line))
                ready.release()
        os._exit(0)

    threading.Thread(target=read, daemon=True).start()
    say(event="ready")
    while True:
        ready.acquire()
        job = jobs.pop(0)
        try:
            say(id=job["id"], event="result", **worker.run(job))
        except Exception as e:
            import traceback

            traceback.print_exc()
            say(id=job["id"], event="error", message=plain_error(e))


def check():
    load_gpu_libraries()
    import ctranslate2
    import faster_whisper  # noqa: F401  (proves the packages load)

    say(event="check", cuda=ctranslate2.get_cuda_device_count() > 0)


def fetch(models, name):
    import huggingface_hub

    if name == PARAKEET:
        repo, revision = PARAKEET_FROM
        huggingface_hub.snapshot_download(
            repo,
            revision=revision,
            local_dir=os.path.join(models, name),
            allow_patterns=["config.json", "vocab.txt", "encoder-model.int8.onnx", "decoder_joint-model.int8.onnx"],
        )
        return say(event="fetched", model=name)
    huggingface_hub.snapshot_download(
        MODELS[name],
        local_dir=os.path.join(models, name),
        allow_patterns=["config.json", "preprocessor_config.json", "model.bin", "tokenizer.json", "vocabulary.*"],
    )
    say(event="fetched", model=name)


def count(models, name):
    from tokenizers import Tokenizer

    tokenizer = Tokenizer.from_file(os.path.join(models, name, "tokenizer.json"))
    words = sys.stdin.buffer.read().decode("utf-8")
    say(event="count", count=count_tokens(tokenizer, words), limit=WORDS_LIMIT)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--root", required=True)
    p.add_argument("--check", action="store_true")
    p.add_argument("--fetch", choices=[*MODELS, PARAKEET])
    p.add_argument("--count", choices=list(MODELS))
    a = p.parse_args()
    models = set_environment(a.root, online=bool(a.fetch))
    try:
        if a.check:
            return check()
        if a.fetch:
            return fetch(models, a.fetch)
        if a.count:
            return count(models, a.count)
        device = os.environ.get("CLIPCREATOR_WHISPER_DEVICE", "cuda")  # "cpu" is for testing
        if device == "cuda":
            load_gpu_libraries()
            import ctranslate2

            if ctranslate2.get_cuda_device_count() == 0:
                raise RuntimeError("No NVIDIA graphics card that Whisper can use was found. Update the NVIDIA driver, then retry.")
        import faster_whisper  # noqa: F401  (all libraries are loaded before listening for jobs)
    except Exception as e:
        import traceback

        traceback.print_exc()
        say(event="fatal", message=plain_error(e))
        sys.exit(1)
    serve(models, device)


if __name__ == "__main__":
    main()

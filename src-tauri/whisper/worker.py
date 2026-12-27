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
            "use": "balanced"}
           The audio is 16 kHz mono, 16-bit. "words" is the word list, "" for none. "use" is how
           hard the graphics card works (see USE).
Answers:   {"id": "...", "event": "progress", "value": 0.4, "phase": "..."}
           {"id": "...", "event": "result", "segments": [...]}
           {"id": "...", "event": "error", "message": "..."}
"""

import argparse
import ctypes
import faulthandler
import glob
import json
import os
import sys
import threading
import time

RATE = 16000
MODELS = {
    "large-v3": "Systran/faster-whisper-large-v3",
    "large-v3-turbo": "mobiuslabsgmbh/faster-whisper-large-v3-turbo",
}
# The longest word list, in Whisper's own tokens (pieces of words). faster-whisper keeps half of
# the model's 448 tokens for it and silently cuts off the rest, so longer lists are refused.
WORDS_LIMIT = 448 // 2 - 1
# Graphics card use: how long to rest after each stretch of sound, as a multiple of the time it
# took. Only the pace changes: the model and its settings are the same.
USE = {"full": 0.0, "balanced": 1.0, "light": 3.0}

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


def make_segment(found):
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
                }
            )
    if not words:
        return None
    return {"start": words[0]["start"], "end": words[-1]["end"], "text": found.text.strip(), "words": words}


def start_with_the_voice(segments, audio):
    """After a pause, Whisper often starts a word in the silence, sometimes seconds early. This moves
    the start to where the voice detector hears speech begin. A start only ever moves later, and
    the wording is left alone. An end moves only for a word placed entirely in the silence."""
    import numpy as np
    from faster_whisper.vad import get_vad_model

    step = 512  # samples the voice detector looks at in one go
    voice = get_vad_model()(np.pad(audio, (0, -len(audio) % step))).reshape(-1) >= 0.3
    frame = lambda t: min(max(int(t * RATE / step), 0), len(voice))

    def loudness(start, end):
        """Of the loudest 20 ms, in dB."""
        x = audio[int(start * RATE) : int(end * RATE)]
        x = x[: len(x) // 320 * 320].reshape(-1, 320)
        return 10 * np.log10((x**2).mean(axis=1).max() + 1e-10) if len(x) else -100.0

    words = [w for s in segments for w in s["words"]]
    for i, w in enumerate(words):
        first, last = frame(w["start"]), frame(w["end"]) + 1
        begins, quiet = None, 0
        for k in range(first, min(last, len(voice))):
            if not voice[k]:
                quiet += 1
                continue
            # silence at the start of the word, or a longer one after the end of the word before
            if quiet * step / RATE >= (0.1 if quiet == k - first else 0.25):
                begins = k * step / RATE
            quiet = 0
        silent = quiet == min(last, len(voice)) - first
        if silent or (quiet * step / RATE >= 0.4 and i + 1 < len(words)):
            # it ends in silence, so it may belong to the speech that comes next
            until = words[i + 1]["start"] if i + 1 < len(words) else w["end"]
            k = next((k for k in range(last, frame(until + 0.15)) if voice[k]), None)
            at = k * step / RATE if k is not None else None
            # With some speech in it (mostly the end of the word before), only if the next word
            # leaves the start of that speech unclaimed: Whisper never starts a real first word late.
            if at is not None and (silent or until > at + 0.03):
                # and not if something was said here too softly for the detector
                hush = max(w["start"], w["end"] - quiet * step / RATE)
                if loudness(hush, min(w["end"], at - 0.1)) < loudness(at, at + 0.3) - 12:
                    begins = at
                    w["end"] = max(w["end"], until)
        if begins is not None:
            # the detector is a touch late
            w["start"] = round(max(w["start"], min(begins - 0.03, w["end"] - 0.05)), 3)
    for s in segments:
        s["start"], s["end"] = s["words"][0]["start"], s["words"][-1]["end"]


def count_tokens(tokenizer, words):
    """Counted the way faster-whisper does it."""
    return len(tokenizer.encode(" " + words.strip(), add_special_tokens=False).ids) if words.strip() else 0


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

    def run(self, job):
        import numpy as np

        progress = lambda v, phase: say(id=job["id"], event="progress", value=round(v, 3), phase=phase)
        audio = np.fromfile(job["audio"], dtype="<i2").astype(np.float32) / 32768.0
        # a track with nothing on it (Discord closed, mic muted) has no words to find
        if audio.size < RATE // 10 or float(np.abs(audio).max()) < 0.001:
            return []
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
            language="en",
            vad_filter=True,
            word_timestamps=True,
            condition_on_previous_text=False,
            hotwords=words or None,
        )
        out = []
        for s in found:  # each one is worked out as it's asked for
            segment = make_segment(s)
            if segment:
                out.append(segment)
            progress(0.02 + 0.97 * min(s.end / info.duration, 1.0), "Listening")
            pace.breathe()
        if out:
            start_with_the_voice(out, audio)
        return out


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
            say(id=job["id"], event="result", segments=worker.run(job))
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
    p.add_argument("--fetch", choices=list(MODELS))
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

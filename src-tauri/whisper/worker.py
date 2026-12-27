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
import json
import math
import os
import re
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
# Graphics card use: how many stretches of speech are done at once (more needs more memory), and
# how long to rest after each go, as a multiple of the time it took. Only the pace changes: the
# model and its precision are the same.
USE = {"full": (8, 0.0), "balanced": (4, 1.0), "light": (1, 3.0)}
ALIGN_FILE = "wav2vec2_fairseq_base_ls960_asr_ls960.pth"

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
    os.environ["TORCH_HOME"] = os.path.join(models, "torch")
    os.environ["MPLCONFIGDIR"] = os.path.join(models, "matplotlib")
    # nothing is reported to anyone, and transcribing works without a connection
    os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"
    os.environ["PYANNOTE_METRICS_ENABLED"] = "0"
    os.environ["DO_NOT_TRACK"] = "1"
    os.environ["TOKENIZERS_PARALLELISM"] = "false"
    if not online:
        os.environ["HF_HUB_OFFLINE"] = "1"
        os.environ["TRANSFORMERS_OFFLINE"] = "1"
    return models


# ---------------------------------------------------------------------------------------------
# Turning WhisperX's answer into words that all have a time
# ---------------------------------------------------------------------------------------------


def number(x):
    try:
        x = float(x)
    except (TypeError, ValueError):
        return None
    return x if math.isfinite(x) else None


def spread(words, start, end):
    """Shares start..end out between words by their length (for words with no time of their own)."""
    total = sum(len(w["word"]) + 1 for w in words) or 1
    at = start
    for w in words:
        w["start"] = at
        at += (end - start) * (len(w["word"]) + 1) / total
        w["end"] = at


def tidy_words(words, start, end):
    """Every word gets a start, an end and a confidence, in order and without overlaps."""
    out = []
    for w in words:
        text = str(w.get("word", "")).strip()
        if text:
            out.append(
                {
                    "word": text,
                    "start": number(w.get("start")),
                    "end": number(w.get("end")),
                    # how sure Whisper was of the wording (0 if it can't be worked out, so a
                    # word nobody vouches for is never mistaken for a certain one)
                    "confidence": number(w.get("confidence")) or 0.0,
                }
            )
    i = 0
    while i < len(out):
        if out[i]["start"] is not None and out[i]["end"] is not None:
            i += 1
            continue
        j = i
        while j < len(out) and (out[j]["start"] is None or out[j]["end"] is None):
            j += 1
        a = out[i - 1]["end"] if i else start
        b = out[j]["start"] if j < len(out) else end
        spread(out[i:j], a, max(a, b))
        i = j
    at = start
    for w in out:
        w["start"] = max(w["start"], at)
        w["end"] = max(w["end"], w["start"] + 0.01)
        at = w["end"]
    return out


def make_segments(aligned):
    out = []
    for s in aligned:
        text = str(s.get("text", "")).strip()
        if not text:
            continue
        start = number(s.get("start")) or 0.0
        end = max(number(s.get("end")) or start, start)
        words = s.get("words") or [{"word": w} for w in text.split()]
        words = tidy_words(words, start, end)
        if not words:
            continue
        out.append(
            {
                "start": round(words[0]["start"], 3),
                "end": round(words[-1]["end"], 3),
                "text": text,
                "words": [
                    {
                        "word": w["word"],
                        "start": round(w["start"], 3),
                        "end": round(w["end"], 3),
                        "confidence": round(min(max(w["confidence"], 0.0), 1.0), 3),
                    }
                    for w in words
                ],
            }
        )
    out.sort(key=lambda s: s["start"])
    return out


def add_confidence(words, text, pieces):
    """Gives each word how sure Whisper was of it. WhisperX's own score is something else: how
    well the sound fits the word's timing. `pieces` are (text, probability) in spoken order."""
    chars = [(c, p) for piece, p in pieces for c in piece]
    sure, at = [], 0
    for word in text.split():
        ps = []
        for c in word:
            while at < len(chars) and chars[at][0] != c:
                at += 1
            if at < len(chars):
                if c.isalnum():
                    ps.append(chars[at][1])
                at += 1
        sure.append((word, sum(ps) / len(ps) if ps else None))
    i = 0
    for w in words:
        for j in range(i, len(sure)):
            if sure[j][0] == str(w.get("word", "")).strip():
                w["confidence"] = sure[j][1]
                i = j + 1
                break


def count_tokens(tokenizer, words):
    """Counted the way faster-whisper does it."""
    return len(tokenizer.encode(" " + words.strip(), add_special_tokens=False).ids) if words.strip() else 0


class Sentences:
    """Splits a stretch of speech into lines after . ? or ! (WhisperX would otherwise download
    a language file for this)."""

    def span_tokenize(self, text):
        at = 0
        for m in re.finditer(r"[.?!…]+[\"'”’)]*\s+", text):
            yield at, m.start() + len(m.group().rstrip())
            at = m.end()
        if at < len(text):
            yield at, len(text)


# ---------------------------------------------------------------------------------------------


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
    def __init__(self, root, models, device):
        self.root = root
        self.models = models
        self.device = device
        self.asr = None
        self.asr_name = None
        self.align = None

    def load(self, name):
        from dataclasses import replace

        import whisperx

        if self.asr_name != name:
            self.asr = None
            self.free()
            folder = os.path.join(self.models, name)
            if not os.path.isfile(os.path.join(folder, "model.bin")):
                raise RuntimeError(f"The {name} model isn't downloaded. Download it in Settings > Transcripts.")
            asr = whisperx.load_model(
                folder,
                self.device,
                compute_type="float16" if self.device == "cuda" else "int8",
                language="en",
                vad_method="pyannote",
                local_files_only=True,
            )
            # Write what was said: Whisper can't answer with asterisks (as in "f***").
            stars = [i for t, i in asr.tokenizer.tokenizer.get_vocab().items() if "*" in t]
            asr.options = replace(asr.options, suppress_tokens=list(asr.options.suppress_tokens) + stars)
            self.asr, self.asr_name = asr, name
        if self.align is None:
            import whisperx.alignment

            whisperx.alignment.nltk_load = lambda _: Sentences()
            folder = os.path.join(self.models, "align")
            if not os.path.isfile(os.path.join(folder, ALIGN_FILE)):
                raise RuntimeError("The word timing model is missing. Repair the install in Settings > Transcripts.")
            self.align = whisperx.load_align_model("en", self.device, model_dir=folder)

    def free(self):
        import gc

        gc.collect()
        if self.device == "cuda":
            import torch

            torch.cuda.empty_cache()

    def pieces(self, audio, text):
        """Whisper's probability for each piece of the text it wrote for this stretch."""
        from whisperx.audio import N_SAMPLES, log_mel_spectrogram

        model, tokenizer = self.asr.model, self.asr.tokenizer
        audio = audio[:N_SAMPLES]
        mel = log_mel_spectrogram(
            audio, n_mels=model.feat_kwargs.get("feature_size") or 80, padding=N_SAMPLES - audio.shape[0]
        )
        tokens = tokenizer.encode(text)
        found = model.find_alignment(tokenizer, [tokens], model.encode(mel), max(audio.shape[0] // 160, 2))
        return [(w["word"], float(w["probability"])) for w in found[0]]

    def time_words(self, audio, heard):
        """One stretch of speech: when each word was said, and how sure Whisper was of it."""
        import whisperx

        model, meta = self.align
        done = whisperx.align([heard], model, meta, audio, self.device)["segments"]
        for s in done:
            s["words"] = s.get("words") or [{"word": w} for w in str(s.get("text", "")).split()]
        a, b = int(heard["start"] * RATE), int(heard["end"] * RATE)
        add_confidence([w for s in done for w in s["words"]], heard["text"], self.pieces(audio[a:b], heard["text"]))
        return done

    def run(self, job):
        from dataclasses import replace

        import numpy as np

        progress = lambda v, phase: say(id=job["id"], event="progress", value=round(v, 3), phase=phase)
        audio = np.fromfile(job["audio"], dtype="<i2").astype(np.float32) / 32768.0
        # a track with nothing on it (Discord closed, mic muted) has no words to find
        if audio.size < RATE // 10 or float(np.abs(audio).max()) < 0.001:
            return []
        if self.asr_name != job["model"] or self.align is None:
            progress(0.0, "Loading Whisper")
            self.load(job["model"])
        words = job.get("words", "").strip()
        n = count_tokens(self.asr.tokenizer.tokenizer, words)
        if n > WORDS_LIMIT:
            raise RuntimeError(f"The word list is too long for Whisper ({n} of {WORDS_LIMIT}). Shorten it in Settings > Transcripts, then retry.")
        self.asr.options = replace(self.asr.options, hotwords=words or None)

        progress(0.02, "Listening")
        batch, rest = USE.get(job.get("use"), USE["balanced"])
        pace = Pace(rest)

        def heard_some(percent):
            progress(0.02 + 0.68 * percent / 100, "Listening")
            pace.breathe()

        while True:
            try:
                found = self.asr.transcribe(
                    audio,
                    batch_size=batch,
                    language="en",
                    progress_callback=heard_some,
                )
                break
            except RuntimeError as e:
                if "out of memory" not in str(e).lower() or batch == 1:
                    raise
                batch = 1
                self.free()
        heard = [s for s in found["segments"] if s["text"].strip()]
        if not heard:
            return []
        done = []
        for i, s in enumerate(heard):
            progress(0.7 + 0.29 * i / len(heard), "Timing the words")
            done += self.time_words(audio, s)
            pace.breathe()
        return make_segments(done)


def plain_error(e):
    text = " ".join(str(e).split()) or type(e).__name__
    if "out of memory" in text.lower():
        return "The graphics card ran out of memory. Close other programs that use it, then retry."
    return text[:400]


def serve(root, models, device):
    worker = Worker(root, models, device)
    jobs, ready = [], threading.Semaphore(0)

    def read():
        # reading on its own thread, so closing the app ends the worker even mid-job
        for line in sys.stdin.buffer:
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
            worker.free()
            say(id=job["id"], event="error", message=plain_error(e))


def check():
    import torch
    import whisperx.alignment  # noqa: F401  (proves the packages load)
    import whisperx.asr  # noqa: F401

    cuda = torch.cuda.is_available()
    say(event="check", cuda=cuda, gpu=torch.cuda.get_device_name(0) if cuda else "", torch=torch.__version__)


def fetch(models, name):
    import huggingface_hub
    import torchaudio

    folder = os.path.join(models, "align")
    os.makedirs(folder, exist_ok=True)
    if not os.path.isfile(os.path.join(folder, ALIGN_FILE)):
        torchaudio.pipelines.WAV2VEC2_ASR_BASE_960H.get_model(dl_kwargs={"model_dir": folder, "progress": False})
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
            import torch

            if not torch.cuda.is_available():
                raise RuntimeError("No NVIDIA graphics card that Whisper can use was found. Update the NVIDIA driver, then retry.")
    except Exception as e:
        import traceback

        traceback.print_exc()
        say(event="fatal", message=plain_error(e))
        sys.exit(1)
    serve(a.root, models, device)


if __name__ == "__main__":
    main()

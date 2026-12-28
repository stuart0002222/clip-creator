"""Clip Creator for DaVinci Resolve Studio: puts clips on a timeline and turns their transcripts
into captions.

Install it with install.cmd, then in Resolve: Workspace > Scripts > Clip Creator.

It only reads Clip Creator's files (the history, the list of transcribed videos and the
transcripts), so Clip Creator doesn't have to be running. In Resolve it only adds things: a new
timeline, or new tracks on the one that's open.

Imported .srt files are never put on a timeline by this script. On Resolve 21 that call can close
Resolve on the spot (samuelgursky/davinci-resolve-mcp issue 335), so they go into the Media Pool
and are dragged onto the timeline by hand.
"""

import builtins
import json
import os
import re
import sys
import zipfile
from datetime import datetime

ROLES = (("mic", "Me"), ("discord", "Voice chat"))
TRACK = "Captions"
TEMPLATES = ("caption", "text+")  # names of the Text+ in the Media Pool, best first
UNSURE = "unsure"

GAP = 0.6  # a pause this long starts a new caption
LONGEST = 4.0  # seconds
SHORTEST = 0.6  # when there's room for it
HOLD = 0.25  # stays this long after the last word, when there's room for it
TRIM = 0.3  # captions that overlap by less than this are cut short instead of getting another track
ROW = 0.09  # how much higher each further track's captions are, as part of the picture's height


# ---------------------------------------------------------------------------------------------
# Clip Creator's files
# ---------------------------------------------------------------------------------------------

def data_dir():
    return os.environ.get("CLIPCREATOR_DATA") or os.path.join(os.environ.get("APPDATA", ""), "ClipCreator")


def cache_dir():
    return os.environ.get("CLIPCREATOR_CACHE") or os.path.join(os.environ.get("LOCALAPPDATA", ""), "ClipCreator")


def key(path):
    return os.path.normcase(os.path.normpath(path))


def read_text(path):
    with open(path, encoding="utf-8-sig", errors="replace") as f:
        return f.read()


def exported():
    """Every video Clip Creator exported."""
    found = []
    try:
        lines = read_text(os.path.join(data_dir(), "ClipCreator.history.jsonl")).splitlines()
    except OSError:
        return found
    for line in lines:
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if isinstance(e, dict) and e.get("action") in ("clip", "whole") and e.get("output"):
            found.append(e["output"])
    return found


def transcribed():
    """Every video that was transcribed: (video, its size then, where its transcripts are)."""
    try:
        v = json.loads(read_text(os.path.join(data_dir(), "ClipCreator.transcribed.json")))
    except (OSError, ValueError):
        return []
    return [(x["Clip"], x.get("Size"), x["Out"]) for x in v.get("videos", []) if x.get("Clip") and x.get("Out")]


def read_transcripts(out):
    """The transcripts at a place, by role. They're in <out>.zip, or loose as <out>.mic.json."""
    found = {}
    name = os.path.basename(out)
    for role, _ in ROLES:
        data = None
        try:
            with zipfile.ZipFile(out + ".zip") as z:
                data = z.read("%s.%s.json" % (name, role))
        except (OSError, KeyError, zipfile.BadZipFile):
            try:
                with open("%s.%s.json" % (out, role), "rb") as f:
                    data = f.read()
            except OSError:
                continue
        try:
            v = json.loads(data.decode("utf-8-sig"))
        except ValueError:
            continue
        if isinstance(v, dict) and isinstance(v.get("segments"), list):
            found[role] = v
    return found


class Library:
    """What Clip Creator has, read once each time it's refreshed."""

    def __init__(self):
        self.done = transcribed()
        self.cache = {}

    def transcripts(self, video):
        k = key(video)
        if k not in self.cache:
            self.cache[k] = self._find(video)
        return self.cache[k]

    def _find(self, video):
        for clip, _, out in self.done:
            if key(clip) == key(video):
                t = read_transcripts(out)
                if t:
                    return t
        # moved to another folder since
        try:
            size = os.path.getsize(video)
        except OSError:
            return {}
        name = os.path.basename(video).lower()
        for clip, was, out in self.done:
            if was == size and re.split(r"[\\/]", clip)[-1].lower() == name:
                t = read_transcripts(out)
                if t:
                    return t
        # beside the video, from older versions
        t = read_transcripts(os.path.splitext(video)[0])
        return {r: v for r, v in t.items() if str(v.get("clip", "")).lower() == name}

    def videos(self):
        """The videos that are on this PC, newest first, and how many aren't."""
        seen, here, gone = set(), [], 0
        # clips here only wait for their upload, and are deleted after it
        waiting = key(cache_dir())
        for video in exported() + [d[0] for d in self.done]:
            k = key(video)
            if k in seen:
                continue
            seen.add(k)
            if k.startswith(waiting + os.sep) or not os.path.isfile(video):
                gone += 1
                continue
            here.append((os.path.getmtime(video), video))
        here.sort(reverse=True)
        return here, gone


# ---------------------------------------------------------------------------------------------
# From words to captions
# ---------------------------------------------------------------------------------------------

def words_of(transcript, skip_invented=True):
    """The words of a transcript: (start, end, word, speaker, line)."""
    words = []
    for n, s in enumerate(transcript["segments"]):
        who = s.get("speaker") or ""
        who = "" if who == UNSURE else who
        parts = s.get("words") or [{"word": s.get("text", ""), "start": s.get("start"), "end": s.get("end")}]
        for w in parts:
            if skip_invented and w.get("possibly_invented") and not w.get("fine"):
                continue
            text, a, b = str(w.get("word", "")).strip(), w.get("start"), w.get("end")
            if text and isinstance(a, (int, float)) and isinstance(b, (int, float)):
                words.append((float(a), max(float(a), float(b)), text, who, n))
    words.sort(key=lambda w: w[0])
    return words


def make_captions(words, longest=32, names=False):
    """Groups words into short captions: dicts with start and end (seconds) and text."""
    groups = []
    for w in words:
        g = groups[-1] if groups else None
        if (
            g is None
            or w[4] != g[-1][4]
            or w[3] != g[-1][3]
            or w[0] - g[-1][1] > GAP
            or w[1] - g[0][0] > LONGEST
            or len(" ".join(x[2] for x in g)) + 1 + len(w[2]) > longest
            or g[-1][2][-1] in ".?!"
        ):
            groups.append([w])
        else:
            g.append(w)
    captions, last = [], None
    for i, g in enumerate(groups):
        start, end = g[0][0], max(x[1] for x in g)
        text = " ".join(x[2] for x in g)
        if names and g[0][3] and g[0][3] != last:
            text = "%s: %s" % (g[0][3], text)
        last = g[0][3]
        wanted = max(end + HOLD, start + SHORTEST)
        if i + 1 < len(groups):
            wanted = min(wanted, max(end, groups[i + 1][0][0]))
        captions.append({"start": start, "end": wanted, "text": text})
    return captions


def exact_rate(x):
    """29.97 is really 30000/1001, and so on. Resolve can also say "29.97 DF"."""
    m = re.match(r"\s*(\d+(?:\.\d+)?)", str(x))
    f = float(m.group(1)) if m else 0.0
    if f <= 0:
        return 0.0
    whole = round(f * 1.001)
    return whole * 1000 / 1001 if abs(f - whole * 1000 / 1001) < 0.01 else f


def rows_of(captions, trim):
    """Spreads captions (in frames) over as few tracks as possible, so none overlap on a track."""
    rows = []
    for c in sorted(captions, key=lambda c: (c["start"], c["end"])):
        c = dict(c, end=max(c["end"], c["start"] + 1))
        for row in rows:
            last = row[-1]
            if last["end"] <= c["start"] or (last["end"] - c["start"] <= trim and last["start"] < c["start"]):
                last["end"] = min(last["end"], c["start"])
                row.append(c)
                break
        else:
            rows.append([c])
    return rows


def srt(captions, rate, origin):
    def at(frame):
        ms = round((frame - origin) * 1000 / rate)
        return "%02d:%02d:%02d,%03d" % (ms // 3600000, ms // 60000 % 60, ms // 1000 % 60, ms % 1000)

    return "".join(
        "%d\n%s --> %s\n%s\n\n" % (i, at(c["start"]), at(c["end"]), c["text"]) for i, c in enumerate(captions, 1)
    )


# ---------------------------------------------------------------------------------------------
# Resolve
# ---------------------------------------------------------------------------------------------

class Problem(Exception):
    """Something to tell the user."""


def project_of(resolve):
    p = resolve.GetProjectManager().GetCurrentProject()
    if not p:
        raise Problem("Open a project first.")
    return p


def pool_items(folder):
    for c in folder.GetClipList() or []:
        yield c
    for f in folder.GetSubFolderList() or []:
        for c in pool_items(f):
            yield c


def rate_of(timeline):
    return exact_rate(timeline.GetSetting("timelineFrameRate"))


def find_template(project):
    names = {}
    for c in pool_items(project.GetMediaPool().GetRootFolder()):
        n = (c.GetName() or "").strip().lower()
        # not a video or timeline that happens to be called that
        if n in TEMPLATES and not c.GetClipProperty("File Path") and c.GetClipProperty("Type") != "Timeline":
            names.setdefault(n, c)
    return next((names[n] for n in TEMPLATES if n in names), None)


def new_timeline(resolve, videos):
    """Puts videos one after another on a new timeline, oldest first. Returns notes for the user."""
    project = project_of(resolve)
    pool = project.GetMediaPool()
    have = {}
    for c in pool_items(pool.GetRootFolder()):
        path = c.GetClipProperty("File Path")
        if path:
            have[key(path)] = c
    clips, failed = [], []
    for v in videos:
        c = have.get(key(v)) or next(iter(pool.ImportMedia([v]) or []), None)
        if c:
            clips.append(c)
        else:
            failed.append(os.path.basename(v))
    if not clips:
        raise Problem("Resolve couldn't import: " + ", ".join(failed))

    base = "Clip Creator " + datetime.now().strftime("%Y-%m-%d %H.%M")
    timeline, n = pool.CreateEmptyTimeline(base), 2
    while not timeline and n < 20:
        timeline, n = pool.CreateEmptyTimeline("%s (%d)" % (base, n)), n + 1
    if not timeline:
        raise Problem("Resolve couldn't make a new timeline.")
    project.SetCurrentTimeline(timeline)

    notes = []
    if failed:
        notes.append("Resolve couldn't import: " + ", ".join(failed) + ".")
    # the clip's own frame rate, which only an empty timeline can still get
    want = exact_rate(clips[0].GetClipProperty("FPS"))
    if want and abs(rate_of(timeline) - want) > 0.01:
        timeline.SetSetting("useCustomSettings", "1")
        timeline.SetSetting("timelineFrameRate", "%g" % round(want, 3))
        if abs(rate_of(timeline) - want) > 0.01:
            notes.append(
                "The clips are %g fps but the timeline is %g fps. To change it, set the project's frame rate "
                "before it has any timelines." % (round(want, 3), round(rate_of(timeline), 3))
            )
    pool.AppendToTimeline(clips)
    placed = len(timeline.GetItemListInTrack("video", 1) or [])
    if placed < len(clips):
        notes.append("Only %d of %d clips got onto the timeline." % (placed, len(clips)))
    return notes


def source_span(item, media_rate, rate):
    """Which part of its video a timeline item shows: start and end in seconds. None = backwards."""
    a, b = item.GetSourceStartFrame() or 0, item.GetSourceEndFrame() or 0
    length = (item.GetEnd() - item.GetStart()) / rate
    if b < a:
        return None
    if a == b == 0:  # Resolve doesn't know
        start = (item.GetLeftOffset() or 0) / rate
        return start, start + length
    start, shown = a / media_rate, (b - a) / media_rate
    # a frame or two of difference is rounding, not a speed change
    if abs(shown - length) <= max(0.02 * length, 3 / min(media_rate, rate)):
        shown = length
    return start, start + shown


def captions_for(timeline, library, options):
    """The captions for everything on a timeline, in its frames: {role: [caption]}, and notes."""
    rate = rate_of(timeline)
    if not rate:
        raise Problem("Resolve didn't say what the timeline's frame rate is.")
    found, without, backwards, used = {}, set(), 0, False
    for track in range(1, (timeline.GetTrackCount("video") or 0) + 1):
        for item in timeline.GetItemListInTrack("video", track) or []:
            media = item.GetMediaPoolItem()
            path = media.GetClipProperty("File Path") if media else ""
            if not path or item.GetClipEnabled() is False:
                continue
            transcripts = library.transcripts(path)
            if not transcripts:
                without.add(os.path.basename(path))
                continue
            used = True
            span = source_span(item, exact_rate(media.GetClipProperty("FPS")) or rate, rate)
            if not span:
                backwards += 1
                continue
            first, last = item.GetStart(), item.GetEnd()
            scale = (last - first) / max(span[1] - span[0], 1e-6)
            for role, _ in ROLES:
                if role not in transcripts or role not in options["roles"]:
                    continue
                words = words_of(transcripts[role], options["skip_invented"])
                # only what can still be heard after trimming
                words = [w for w in words if span[0] <= (w[0] + w[1]) / 2 < span[1]]
                for c in make_captions(words, options["longest"], options["names"]):
                    a = max(first, first + round((c["start"] - span[0]) * scale))
                    b = min(last, first + round((c["end"] - span[0]) * scale))
                    if a < last:
                        found.setdefault(role, []).append({"start": a, "end": max(b, a + 1), "text": c["text"]})
    notes = []
    if without:
        some = sorted(without)
        more = " and %d more" % (len(some) - 3) if len(some) > 3 else ""
        notes.append("No transcript for: " + ", ".join(some[:3]) + more + ".")
    if backwards:
        notes.append("%d clips play backwards and got no captions." % backwards)
    if not found:
        if used:
            notes.insert(0, "Nobody says anything in the parts that are on the timeline.")
        raise Problem(" ".join(notes) or "There are no videos on this timeline.")
    return found, notes


def alive(item):
    """Resolve gives back empty items for clips it couldn't place."""
    try:
        return item is not None and item.GetStart() is not None
    except Exception:
        return False


def text_tool(item):
    comp = item.GetFusionCompByIndex(1) if item.GetFusionCompCount() else None
    tools = list((comp.GetToolList(False, "TextPlus") or {}).values()) if comp else []
    return tools[0] if tools else None


def place_text(project, timeline, tracks, template):
    """Adds each list of captions as Text+ clips on a new track of its own. Returns how many failed."""
    rate = rate_of(timeline)
    template_rate = exact_rate(template.GetClipProperty("FPS")) or rate
    # captions from an earlier run would show through
    for i in range(1, timeline.GetTrackCount("video") + 1):
        if (timeline.GetTrackName("video", i) or "").startswith(TRACK + " "):
            timeline.SetTrackEnable("video", i, False)
    failed = 0
    for row, (name, captions) in enumerate(tracks):
        if not timeline.AddTrack("video"):
            raise Problem("Resolve couldn't add a track for the captions.")
        track = timeline.GetTrackCount("video")
        timeline.SetTrackName("video", track, "%s %s" % (TRACK, name))
        placed = project.GetMediaPool().AppendToTimeline([
            {
                "mediaPoolItem": template,
                "mediaType": 1,
                "startFrame": 0,
                # in the template's own frames, and without the last one
                "endFrame": max(1, int((c["end"] - c["start"]) * template_rate / rate + 1e-6)),
                "recordFrame": c["start"],
                "trackIndex": track,
            }
            for c in captions
        ])
        at = {i.GetStart(): i for i in placed or [] if alive(i)}
        for c in captions:
            tool = text_tool(at[c["start"]]) if c["start"] in at else None
            if not tool:
                failed += 1
                continue
            tool.SetInput("StyledText", c["text"])
            if row:
                now = tool.GetInput("Center") or {}
                tool.SetInput("Center", {1: now.get(1, 0.5), 2: now.get(2, 0.5) + ROW * row})
    return failed


def save_srt(project, timeline, tracks):
    """Writes an .srt for each list of captions and puts them in the Media Pool."""
    folder = os.path.join(data_dir(), "Resolve captions")
    os.makedirs(folder, exist_ok=True)
    stamp = datetime.now().strftime("%Y-%m-%d %H.%M.%S")
    files = []
    for name, captions in tracks:
        title = re.sub(r'[<>:"/\\|?*]', "", "%s - %s - %s" % (timeline.GetName(), name, stamp))
        path = os.path.join(folder, title + ".srt")
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(srt(captions, rate_of(timeline), timeline.GetStartFrame()))
        files.append(path)
    imported = project.GetMediaPool().ImportMedia(files) or []
    return files, len(imported)


def add_captions(resolve, library, options):
    """Captions for the open timeline. Returns what to tell the user."""
    project = project_of(resolve)
    timeline = project.GetCurrentTimeline()
    if not timeline:
        raise Problem("Open a timeline first.")
    template = None
    if options["style"] == "text":
        template = find_template(project)
        if not template:
            raise Problem(
                "First put a Text+ in the Media Pool: drag Text+ from Effects > Titles onto a timeline, style it, "
                "drag it into the Media Pool and delete it from the timeline. Every caption becomes a copy of it."
            )
    found, notes = captions_for(timeline, library, options)
    tracks = []
    for role, label in ROLES:
        rows = rows_of(found.get(role, []), round(TRIM * rate_of(timeline)))
        for n, row in enumerate(rows, 1):
            tracks.append((label if n == 1 else "%s %d" % (label, n), row))
    count = sum(len(t[1]) for t in tracks)
    if template:
        failed = place_text(project, timeline, tracks, template)
        if failed:
            notes.append("%d captions couldn't be placed." % failed)
        head = "Added %d captions on %d new tracks." % (count - failed, len(tracks))
    else:
        files, imported = save_srt(project, timeline, tracks)
        if imported == len(files):
            head = (
                "%d captions are in the Media Pool as %d subtitle files. Drag each one to the very start of the "
                "timeline, onto its own subtitle track." % (count, len(files))
            )
        else:
            head = "Resolve couldn't import the subtitle files. They're in " + os.path.dirname(files[0]) + "."
    return " ".join([head] + notes)


def add_clips(resolve, library, videos, options):
    """A new timeline with these videos, and captions if any of them has a transcript."""
    if not videos:
        raise Problem("Select one or more clips first.")
    notes = new_timeline(resolve, videos)
    head = "Made a timeline with the clips."
    if options["roles"]:
        try:
            notes.append(add_captions(resolve, library, options))
        except Problem as e:
            notes.append("No captions: %s" % e)
    return " ".join([head] + notes)


# ---------------------------------------------------------------------------------------------
# The window
# ---------------------------------------------------------------------------------------------

WHO = (("Everyone", ("mic", "discord")), ("Only me", ("mic",)), ("Only voice chat", ("discord",)), ("No captions", ()))
STYLES = (("Text+ titles (styled, straight on the timeline)", "text"), ("Subtitle files (drag on by hand)", "srt"))


def show_window(resolve, fusion, bmd):
    ui = fusion.UIManager
    disp = bmd.UIDispatcher(ui)
    win = disp.AddWindow(
        {"ID": "ClipCreator", "WindowTitle": "Clip Creator", "Geometry": [300, 200, 760, 560]},
        [
            ui.VGroup({"Spacing": 8}, [
                ui.Tree({"ID": "Clips", "SelectionMode": "ExtendedSelection", "RootIsDecorated": False, "Weight": 1}),
                ui.HGroup({"Weight": 0}, [
                    ui.Label({"Text": "Captions for", "Weight": 0}),
                    ui.ComboBox({"ID": "Who", "Weight": 1}),
                    ui.Label({"Text": "as", "Weight": 0}),
                    ui.ComboBox({"ID": "Style", "Weight": 2}),
                ]),
                ui.HGroup({"Weight": 0}, [
                    ui.Label({"Text": "Longest caption (characters)", "Weight": 0}),
                    ui.SpinBox({"ID": "Longest", "Minimum": 10, "Maximum": 80, "Value": 32, "Weight": 0}),
                    ui.CheckBox({"ID": "Names", "Text": "Show who's talking", "Checked": False}),
                    ui.CheckBox({"ID": "Invented", "Text": "Leave out words that were probably invented", "Checked": True}),
                ]),
                ui.Label({"ID": "Status", "Text": "", "WordWrap": True, "Weight": 0, "MinimumSize": [100, 70]}),
                ui.HGroup({"Weight": 0}, [
                    ui.Button({"ID": "Refresh", "Text": "Refresh"}),
                    ui.Button({"ID": "Caption", "Text": "Caption the open timeline"}),
                    ui.Button({"ID": "Add", "Text": "New timeline from selected clips"}),
                ]),
            ])
        ],
    )
    items = win.GetItems()
    now = {"library": None, "videos": []}

    def fill():
        now["library"] = Library()
        here, gone = now["library"].videos()
        now["videos"] = [v for _, v in here]
        tree = items["Clips"]
        tree.Clear()
        head = tree.NewItem()
        for i, title in enumerate(("#", "Clip", "Recorded", "Transcript")):
            head.Text[i] = title
        tree.SetHeaderItem(head)
        tree.ColumnCount = 4
        for i, width in enumerate((45, 400, 130, 120)):
            tree.ColumnWidth[i] = width
        for n, (at, video) in enumerate(here, 1):
            row = tree.NewItem()
            row.Text[0] = str(n)
            row.Text[1] = os.path.basename(video)
            row.Text[2] = datetime.fromtimestamp(at).strftime("%Y-%m-%d %H:%M")
            roles = now["library"].transcripts(video)
            row.Text[3] = ", ".join(label for role, label in ROLES if role in roles) or "None"
            tree.AddTopLevelItem(row)
        text = "%d clips on this PC." % len(here)
        if gone:
            text += " %d more were moved, deleted, or are only in Immich." % gone
        return text

    def options():
        return {
            "roles": WHO[items["Who"].CurrentIndex][1],
            "style": STYLES[items["Style"].CurrentIndex][1],
            "longest": int(items["Longest"].Value),
            "names": bool(items["Names"].Checked),
            "skip_invented": bool(items["Invented"].Checked),
        }

    def selected():
        rows = items["Clips"].SelectedItems() or {}
        rows = rows.values() if isinstance(rows, dict) else rows
        numbers = sorted((int(r.Text[0]) for r in rows), reverse=True)  # oldest first
        return [now["videos"][n - 1] for n in numbers]

    def run(work):
        def handler(ev):
            items["Status"].Text = "Working..."
            try:
                items["Status"].Text = work()
            except Problem as e:
                items["Status"].Text = str(e)
            except Exception as e:  # the window has to stay usable
                items["Status"].Text = "Something went wrong: %s: %s" % (type(e).__name__, e)
                raise
        return handler

    def caption():
        if not options()["roles"]:
            raise Problem("Choose who gets captions first.")
        now["library"] = Library()  # corrections made since
        return add_captions(resolve, now["library"], options())

    def add():
        return add_clips(resolve, Library(), selected(), options())

    items["Who"].AddItems([w[0] for w in WHO])
    items["Style"].AddItems([s[0] for s in STYLES])
    win.On.ClipCreator.Close = lambda ev: disp.ExitLoop()
    win.On.Refresh.Clicked = run(fill)
    win.On.Caption.Clicked = run(caption)
    win.On.Add.Clicked = run(add)
    run(fill)(None)
    win.Show()
    disp.RunLoop()
    win.Hide()


def main():
    # Resolve hands these to scripts that are started from its menu
    fusion, bmd = (globals().get(n) or getattr(builtins, n, None) for n in ("fusion", "bmd"))
    resolve = globals().get("resolve") or (bmd and bmd.scriptapp("Resolve"))
    if not (resolve and fusion and bmd):
        sys.exit("Start this from DaVinci Resolve Studio: Workspace > Scripts > Clip Creator.")
    show_window(resolve, fusion, bmd)


if __name__ == "__main__":
    main()

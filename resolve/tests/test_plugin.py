"""Tests the script against a stand-in for Resolve: python resolve/tests/test_plugin.py

The stand-in follows the scripting documentation and what others have measured. It can't show that
the real Resolve behaves the same.
"""

import importlib.util
import json
import os
import tempfile
import unittest
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("plugin", os.path.join(HERE, "..", "Clip Creator.py"))
cc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cc)


class Tool:
    def __init__(self):
        self.inputs = {"Center": {1: 0.5, 2: 0.2}}

    def SetInput(self, k, v):
        self.inputs[k] = v

    def GetInput(self, k):
        return self.inputs.get(k)


class Media:
    def __init__(self, name, path="", fps=60.0, frames=0, kind="Video + Audio"):
        self.name, self.frames = name, frames
        self.props = {"File Path": path, "FPS": fps, "Type": kind}

    def GetName(self):
        return self.name

    def GetClipProperty(self, k):
        return self.props.get(k, "")


class Item:
    def __init__(self, media, start, length, src=(0, 0), enabled=True):
        self.media, self.start, self.length, self.src, self.enabled = media, start, length, src, enabled
        self.tool = Tool() if media and media.props["Type"] == "Fusion Title" else None

    def GetStart(self): return self.start
    def GetEnd(self): return None if self.start is None else self.start + self.length
    def GetSourceStartFrame(self): return self.src[0]
    def GetSourceEndFrame(self): return self.src[1]
    def GetLeftOffset(self): return 0
    def GetMediaPoolItem(self): return None if self.tool else self.media
    def GetClipEnabled(self): return self.enabled
    def GetFusionCompCount(self): return 1 if self.tool else 0
    def GetFusionCompByIndex(self, _): return self
    def GetToolList(self, _, kind): return {1: self.tool} if kind == "TextPlus" and self.tool else {}


class Timeline:
    def __init__(self, name, fps):
        self.name, self.fps, self.tracks, self.names, self.on, self.custom = name, fps, [[]], ["Video 1"], [True], False

    def GetName(self): return self.name
    def GetStartFrame(self): return round(3600 * float(self.fps))
    def GetSetting(self, k): return self.fps if k == "timelineFrameRate" else ""

    def SetSetting(self, k, v):
        if k == "useCustomSettings":
            self.custom = True
        elif self.custom and not any(self.tracks):
            self.fps = v
        else:
            return False
        return True

    def GetTrackCount(self, kind): return len(self.tracks) if kind == "video" else 0
    def GetItemListInTrack(self, _, i): return self.tracks[i - 1]
    def GetTrackName(self, _, i): return self.names[i - 1]
    def SetTrackEnable(self, _, i, on): self.on[i - 1] = on

    def SetTrackName(self, _, i, n):
        self.names[i - 1] = n

    def AddTrack(self, _):
        self.tracks.append([]); self.names.append("Video"); self.on.append(True)
        return True


class Pool:
    def __init__(self, project):
        self.project, self.items = project, []

    def GetRootFolder(self): return self
    def GetSubFolderList(self): return []
    def GetClipList(self): return list(self.items)

    def ImportMedia(self, paths):
        new = []
        for p in paths:
            assert os.path.isfile(p)
            new.append(Media(os.path.basename(p), p, 60.0, 600, "Subtitle" if p.endswith(".srt") else "Video + Audio"))
        self.items += new
        return new

    def CreateEmptyTimeline(self, name):
        if name in [t.name for t in self.project.timelines]:
            return None
        self.project.timelines.append(Timeline(name, self.project.fps))
        return self.project.timelines[-1]

    def AppendToTimeline(self, what):
        t, done = self.project.current, []
        rate = cc.exact_rate(t.fps)
        for w in what:
            info = w if isinstance(w, dict) else None
            m = info["mediaPoolItem"] if info else w
            assert m.props["Type"] != "Subtitle", "this would close Resolve"
            fps = cc.exact_rate(m.props["FPS"])
            if not info:
                track = t.tracks[0]
                at = max([i.GetEnd() for i in track] + [t.GetStartFrame()])
                i = Item(m, at, int(m.frames * rate / fps), (0, m.frames))
            else:
                assert all(type(info[k]) is int for k in ("startFrame", "endFrame", "recordFrame", "trackIndex"))
                track, at = t.tracks[info["trackIndex"] - 1], info["recordFrame"]
                i = Item(m, at, max(1, int((info["endFrame"] - info["startFrame"]) * rate / fps)))
                assert at >= t.GetStartFrame()
                if any(o.start < i.GetEnd() and at < o.GetEnd() for o in track):
                    done.append(Item(m, None, 0))  # what Resolve gives back for a blocked one
                    continue
            track.append(i)
            done.append(i)
        return done


class Project:
    def __init__(self, fps="24"):
        self.fps, self.timelines, self.current = fps, [], None
        self.pool = Pool(self)

    # the project manager and Resolve itself as well
    def GetProjectManager(self): return self
    def GetCurrentProject(self): return self
    def GetMediaPool(self): return self.pool
    def GetCurrentTimeline(self): return self.current

    def SetCurrentTimeline(self, t):
        self.current = t


def line(start, text, speaker=None, **mark):
    """A line where each word takes 0.3 seconds."""
    words = [dict({"word": w, "start": start + i * 0.3, "end": start + i * 0.3 + 0.25, "confidence": 0.9}, **mark)
             for i, w in enumerate(text.split())]
    s = {"start": start, "end": words[-1]["end"], "text": text, "words": words}
    return dict(s, speaker=speaker) if speaker else s


OPTIONS = {"roles": ("mic", "discord"), "style": "text", "longest": 32, "names": False, "skip_invented": True}


class Tests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        d = self.dir = self.tmp.name
        os.environ["CLIPCREATOR_DATA"], os.environ["CLIPCREATOR_CACHE"] = d, os.path.join(d, "cache")
        os.makedirs(os.path.join(d, "cache", "waiting-for-immich"))
        self.a, self.b = self.video("Game a.mp4", 100), self.video("Game b.mp4", 200)
        history = [{"action": "clip", "output": self.a}, {"action": "whole", "output": self.b},
                   {"action": "upload", "output": "other"}, {"action": "clip", "output": os.path.join(d, "gone.mp4")},
                   {"action": "clip", "output": self.video(os.path.join("cache", "waiting-for-immich", "c.mp4"), 300)}]
        with open(os.path.join(d, "ClipCreator.history.jsonl"), "w", encoding="utf-8-sig") as f:
            f.write("\n".join(json.dumps(h) for h in history) + "\nbroken\n")
        self.done = []

    def video(self, name, at):
        p = os.path.join(self.dir, name)
        with open(p, "wb") as f:
            f.write(name.encode())
        os.utime(p, (at, at))
        return p

    def transcript(self, video, zipped=True, **roles):
        out = os.path.join(self.dir, "T " + os.path.splitext(os.path.basename(video))[0])
        files = {"%s.%s.json" % (os.path.basename(out), r): json.dumps(
            {"clip": os.path.basename(video), "track": r, "duration": 10.0, "segments": s}) for r, s in roles.items()}
        if zipped:
            with zipfile.ZipFile(out + ".zip", "w") as z:
                for n, t in files.items():
                    z.writestr(n, t)
        else:
            for n, t in files.items():
                with open(os.path.join(self.dir, n), "w") as f:
                    f.write(t)
        self.done.append({"Clip": video, "Size": os.path.getsize(video), "Modified": 1, "Out": out})
        with open(os.path.join(self.dir, "ClipCreator.transcribed.json"), "w") as f:
            json.dump({"videos": self.done}, f)

    def texts(self, t, track):
        return [(i.start - t.GetStartFrame(), i.length, i.tool.inputs["StyledText"]) for i in t.tracks[track]]

    def test_library(self):
        self.transcript(self.a, mic=[line(0, "hi")])
        self.transcript(self.b, zipped=False, discord=[line(0, "yo")])
        lib = cc.Library()
        here, gone = lib.videos()
        self.assertEqual(([v for _, v in here], gone), ([self.b, self.a], 2))
        self.assertEqual((set(lib.transcripts(self.a)), set(lib.transcripts(self.b))), ({"mic"}, {"discord"}))
        # still found when it was moved
        os.mkdir(os.path.join(self.dir, "new"))
        moved = os.path.join(self.dir, "new", "Game a.mp4")
        os.rename(self.a, moved)
        self.assertEqual(set(cc.Library().transcripts(moved)), {"mic"})

    def test_captions(self):
        words = cc.words_of({"segments": [
            line(0, "one two three. four", "James"), line(5, "ghost", possibly_invented=True),
            line(6, "real", possibly_invented=True, fine=True), line(8, "a" * 20 + " " + "b" * 20, "unsure")]})
        c = cc.make_captions(words, 32, True)
        self.assertEqual([x["text"] for x in c], ["James: one two three.", "four", "real", "a" * 20, "b" * 20])
        self.assertEqual(c[0]["end"], c[1]["start"])
        self.assertTrue(all(x["end"] <= y["start"] for x, y in zip(c, c[1:])))

    def test_rates(self):
        self.assertAlmostEqual(cc.exact_rate("29.97 DF"), 30000 / 1001)
        self.assertAlmostEqual(cc.exact_rate(59.94), 60000 / 1001)
        self.assertEqual((cc.exact_rate("60"), cc.exact_rate(24.0), cc.exact_rate(None)), (60, 24, 0))

    def test_new_timeline_with_text(self):
        self.transcript(self.a, mic=[line(1, "hello there")], discord=[line(1.1, "over here")])
        self.transcript(self.b, mic=[line(2, "second clip")])
        p = Project("24")
        p.pool.items.append(Media("Text+", fps=24.0, kind="Fusion Title"))
        said = cc.add_clips(p, cc.Library(), [self.a, self.b], OPTIONS)
        t = p.current
        self.assertEqual((float(t.fps), len(t.tracks)), (60, 3))  # the clips' frame rate, not the project's
        self.assertEqual([x[::2] for x in self.texts(t, 1)], [(60, "hello there"), (600 + 120, "second clip")])
        self.assertEqual([x[::2] for x in self.texts(t, 2)], [(66, "over here")])
        self.assertAlmostEqual(t.tracks[2][0].tool.inputs["Center"][2], 0.29)  # above the other track's
        self.assertIn("Added 3 captions on 2 new tracks.", said)
        # again: the old captions are switched off, not deleted
        cc.add_captions(p, cc.Library(), OPTIONS)
        self.assertEqual(t.on, [True, False, False, True, True])

    def test_trimmed_slowed_and_disabled(self):
        self.transcript(self.a, mic=[line(1, "early"), line(4, "middle"), line(9, "late")])
        p = Project("60")
        p.pool.items.append(Media("Caption", fps=60.0, kind="Fusion Title"))
        t = p.current = p.pool.CreateEmptyTimeline("x")
        m, s = Media("a", self.a, 60.0, 600), t.GetStartFrame()
        t.tracks[0] = [
            Item(m, s, 180, (180, 360)),  # 3 to 6 seconds
            Item(m, s + 1000, 360, (180, 360)),  # the same at half speed
            Item(m, s + 2000, 180, (180, 360), enabled=False),
            Item(m, s + 3000, 180, (360, 180)),  # backwards
        ]
        said = cc.add_captions(p, cc.Library(), OPTIONS)
        self.assertEqual([x[::2] for x in self.texts(t, 1)], [(60, "middle"), (1120, "middle")])
        self.assertEqual(self.texts(t, 1)[1][1], 2 * self.texts(t, 1)[0][1])
        self.assertIn("backwards", said)

    def test_people_talking_over_each_other_get_tracks(self):
        c = [{"start": a, "end": b, "text": ""} for a, b in ((0, 100), (50, 80), (90, 120), (95, 130))]
        rows = cc.rows_of(c, 18)
        self.assertEqual([[(x["start"], x["end"]) for x in r] for r in rows], [[(0, 90), (90, 120)], [(50, 80), (95, 130)]])

    def test_srt_never_goes_on_the_timeline(self):
        self.transcript(self.a, mic=[line(1, "hello there")])
        p = Project("60")
        said = cc.add_clips(p, cc.Library(), [self.a], dict(OPTIONS, style="srt"))
        f = [m for m in p.pool.items if m.props["Type"] == "Subtitle"]
        self.assertEqual((len(f), len(p.current.tracks)), (1, 1))
        with open(f[0].props["File Path"]) as x:
            self.assertEqual(x.read(), "1\n00:00:01,000 --> 00:00:01,800\nhello there\n\n")
        self.assertIn("Drag", said)

    def test_problems_are_said(self):
        p = Project()
        for work in (lambda: cc.add_captions(p, cc.Library(), OPTIONS), lambda: cc.add_clips(p, cc.Library(), [], OPTIONS)):
            self.assertRaises(cc.Problem, work)
        said = cc.add_clips(p, cc.Library(), [self.a], OPTIONS)
        self.assertIn("No captions: First put a Text+", said)
        said = cc.add_clips(p, cc.Library(), [self.a], dict(OPTIONS, style="srt"))
        self.assertIn("No transcript for: Game a.mp4", said)
        self.assertEqual(len([m for m in p.pool.items if m.name == "Game a.mp4"]), 1)  # imported once


if __name__ == "__main__":
    unittest.main()

# Clip Creator for DaVinci Resolve

A script that runs inside DaVinci Resolve Studio. It lists the clips Clip Creator saved on this PC, puts the ones you
pick on a new timeline, and turns their transcripts into captions.

**This is a draft.** It's tested against a stand-in for Resolve, not in Resolve itself. Try it in a new, empty project first.

## Installing it

1. Double-click `install.cmd`.
2. In Resolve, open a project and choose **Workspace > Scripts > Clip Creator**. Restart Resolve if it isn't there.

It needs Resolve **Studio**: since version 21.1 the free one doesn't run Python scripts.

## Using it

**Once per project, for styled captions:** drag **Text+** from Effects > Titles onto a timeline and give it the font,
colour and position you want. Drag it from the timeline into the Media Pool, then delete it from the timeline. Every
caption becomes a copy of it. If you have several, name the right one `Caption`.

- **New timeline from selected clips** puts the clips one after another, oldest first, with captions if they have a
  transcript. The timeline gets the frame rate of the first clip.
- **Caption the open timeline** finds Clip Creator's clips on the timeline you're editing and captions what's left of
  them after trimming. Use this one after you've finished cutting: captions don't move along with later cuts.
- **Captions for:** everyone, only you, or only the voice chat. Each gets a track, and people who talk at the same time
  are put above each other.
- Running it again adds new tracks and switches the old caption tracks off. It never deletes anything.

**Subtitle files** is the other way: it makes `.srt` files and puts them in the Media Pool. Drag each one to the very
start of the timeline, onto a subtitle track. The script doesn't do that last step because placing an `.srt` from a
script [has been reported to crash Resolve 21](https://github.com/samuelgursky/davinci-resolve-mcp/issues/335). The files are
kept in `%APPDATA%\ClipCreator\Resolve captions`.

## Limits

- Clips that are only in Immich aren't on this PC, so they can't be added. Neither can clips you moved since exporting them.
- Transcripts that Clip Creator cleared after 30 days are gone, so those clips get no captions.
- A constant speed change is followed. Speed ramps aren't, and clips that play backwards are skipped.
- Words with almost no sound under them, which Whisper probably invented, are left out unless you untick that.

## How it works

`Clip Creator.py` reads `ClipCreator.history.jsonl` (what was exported), `ClipCreator.transcribed.json` (where each
video's transcripts are) and the transcripts themselves, zipped or loose. It never changes those files, and Clip
Creator doesn't have to be running. Your corrections and names are used, because they're in the same files.

Run the tests with `python resolve/tests/test_plugin.py`.

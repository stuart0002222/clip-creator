# Clip Creator (Rust + Tauri)

A Windows app for game recordings: browse them with thumbnails, cut clips without
re-encoding, rename them by recording date, and upload them to Immich, with a background
queue.

## Screenshots

**Library**

![The library: recordings grouped by day, with thumbnails](docs/screenshots/1.3.0/library.png)

**Editor**

![The editor: the timeline with frame thumbnails and the waveform, and export options on the right](docs/screenshots/1.3.0/editor.png)

**Queue**

![The queue: finished exports, saved and uploaded to Immich](docs/screenshots/1.3.0/queue.png)

**Settings**

![Settings: the shortcut keys tab](docs/screenshots/1.3.0/settings.png)

## What it does

**Library**
- Your recordings as a grid or list with thumbnails, grouped by day when sorted by date.
  Move the mouse across one to preview it.
- Filters: Has sections, Not prepared (still waiting for background preparation) and Needs
  date check.
- Sort and filter, select with a drag box or the keyboard, and drop videos onto the window.
- Right-click to play, show in folder, copy the path or delete to the Recycle Bin, with Undo.
- Select recordings and an export tray appears along the bottom. Export whole recordings: renamed by recording date, optionally converted from MKV to MP4
  without re-encoding, optionally uploaded to Immich.
- The recording date comes from the file name, the date stored inside the file, or the
  file's Modified or Created date, in the order you choose (Settings > Names & dates). Dates
  from the file system are marked Check, and any date can be changed before export. The name
  template and time zone (default Europe/London) are set there too.

**Editor**
- Mark sections and drag them on the timeline, with frame thumbnails and the audio waveform.
- Nothing is re-encoded (unless you convert a washed-out HDR clip to SDR): sections snap to keyframes and join seamlessly.
- **Fix washed-out HDR:** for HDR games that OBS recorded as if they were SDR. Convert the clip
  to normal SDR (re-encoded, with a live preview and a brightness slider), keep it as HDR by
  only correcting its colour labels (lossless), or keep both. The original is always kept
  when only an SDR version is made.
- Markers are also saved beside the recording as `<name>.moments.json` (seconds from its start). An exported clip
  gets its own, with the times inside that clip. Immich-only clips: in the transcripts folder.
- **Suggested moments:** faint flags where the microphone or Discord track suddenly peaks above its usual level,
  placed 8 seconds earlier (5 to 10, in Settings > Markers) to catch what led up to it.
  Keep one to make it a marker, or dismiss it, and choose how many you get. It only goes by loudness, so expect
  wrong ones and missed quiet laughs.
- Markers, J/K/L speed, undo/redo, volume, separate audio tracks, full screen and auto-next.
- Every shortcut key can be changed. Press F1 or ? to see them all.

**Background preparation**
- When it's switched on in Settings, the app works out keyframes, timeline thumbnails and the
  waveform for every recording while nothing else is running. Recordings that are ready get
  a green dot next to their length and open in the editor straight away.

**Queue**
- Exports and Immich uploads run in two separate lanes in the background while you keep
  working, with a Windows notification if they finish while the window is in the background. The queue carries on next time
  if you close the app.
- **Immich only:** switch off "Save to a folder" and exports go straight to Immich. Each one
  is kept in a temporary file until Immich confirms the upload, then deleted, and "Replace
  the original" only recycles the original after that.
- **In Immich** tab: browse the videos in your album (or your whole library), and play them
  in the app. Uploaded queue items show their Immich thumbnail, with Play and Open in Immich.
- **Immich permissions:** Settings > Immich lists every permission the API key needs and what
  each is for (`asset.upload`; `asset.read` and `asset.view` for the In Immich tab;
  `album.read`, `album.create` and `albumAsset.create` if an album is set; `stack.create` to keep both versions of a fixed
  clip together). Test connection
  checks the ones it can without uploading anything.

**Transcripts**
- After a clip is saved, your microphone and Discord tracks can be transcribed separately with
  Whisper (large-v3-turbo, or large-v3), on your own PC. Nothing is uploaded. Each word gets a start, an end and a
  confidence, in `<clip>.mic.json` and `<clip>.discord.json`. Optional `.srt` files have one word per subtitle.
- Transcripts go into the `Transcripts` folder next to the app (you can change it): clips into `Clips`, whole
  recordings into `Recordings`. Each video gets one zip with everything written about it, never the video itself.
  Switch zipping off in Settings to get the same files loose, for example for a program that reads the `.json`
  files. Videos with the same name get `-1`, `-2` and so on. Transcripts that are beside videos from older
  versions stay there and still open.
- Transcripts in that folder that are over 30 days old go to the Recycle Bin (you can switch that off). Ones you've
  corrected stay, and so does every file Clip Creator didn't write. Nothing is cleared on network drives and memory
  sticks. A video whose transcript was cleared isn't transcribed again by itself.
- A line is split wherever there's more than a second between two words. A word where nobody speaks gets
  `"timing_suspect": true`, and one with almost no sound under it `"possibly_invented": true`. Both are
  only there when they're true.
- A word that Whisper starts too early, in the silence before it, is moved to where the voice begins within it.
  A word that's completely in a pause is only moved when the voice begins within 0.3 seconds after it. Otherwise it
  keeps its time and gets `"timing_suspect": true`. A moved word has Whisper's own start in `"start_raw"`.
- Install it with one button in Settings > Transcripts (NVIDIA graphics card needed). Choose the
  tracks there (you can listen to each one), the model, how hard the graphics card works, and a
  short word list of names and slang.
- It runs in its own lane, one clip at a time, next to exports and uploads. It waits while a game is
  running, unless you press **Transcribe now**, and frees the graphics memory when it's done.
- Transcribe existing clips from the Queue's Transcripts tab, or right-click recordings in the Library.
- Optional second opinion, off by default: NVIDIA's Parakeet (`parakeet-tdt-0.6b-v2`, CC BY 4.0, a 0.65 GB
  download) also listens to each track, on the processor. Its text goes into `<clip>.mic.parakeet.json` and
  `<clip>.discord.parakeet.json`, in the same layout, so the two can be compared. It works on one video while
  Whisper does the next. A possibly invented word that Parakeet hears too gets `"heard_by_parakeet": true` instead
  of that mark, and its time is put right if there's sound where Parakeet heard it.
- **Check and correct:** press **View transcript** in the queue or the right-click menu, or switch the editor's side
  panel to **Transcript**. Click a line to hear it, edit its words, take it out, and pick who said each Discord
  line from your list of names. Doubtful words are highlighted: Whisper was unsure (below 50%), the time may be
  wrong, possibly made up, or Parakeet heard something else. Right-click those last ones to use Parakeet's words.
- **Who's talking:** after a clip is transcribed, its Discord lines get a name (`"speaker"`, with
  `"speaker_confidence"` and `"overlap"`), and both files list everybody in `"speakers"`. The microphone is always you.
  New voices wait in the Queue's **Voices** tab and above the lines in the editor: listen to a few samples and type
  a name, and the lines of earlier clips get it too. It says `unsure` when the match is weak, there's under 0.4
  seconds of a voice, or people talk over each other. A line with two people in it is cut at the word where the
  voice changes. A readable `<clip>.transcript.txt` with both tracks goes with it.
- In the Voices tab you can play, rename, merge, re-record and delete people, and move a sample to somebody else.
  Names you gave by hand and words you corrected are never changed. A transcript you've corrected isn't cut into new
  lines any more.
- It needs one download (32 MB), runs on the processor after everything else, and never uses the internet after that.
  Voices are in the `Voices` folder next to the app: short samples, and the voiceprints (numbers) of the lines of
  each clip, so names can be worked out again later. Clips transcribed by an older version have none until you add
  them again. Switch it off, or change how sure it must be, in Settings > Transcripts.
- **Test it on your own clips** (Voices tab) counts right, wrong and unsure names for each person, with the lines you
  named by hand as the answers and voices learned only from other clips.
- Right-click a clip or a finished transcript to save its transcript files as a zip.
- Corrections go into the same `.json` (and `.srt`). Untouched words keep their times, and a retyped word takes the time of the one it
  replaces. The file as it was before is kept as `<clip>.mic.original.json`, so every line can go back, and a
  redo asks before it replaces corrections. New fields, only there when used: `"speaker"` and `"checked"` on a
  segment, `"corrected"` (typed by hand, confidence 1.0) and `"timing_estimated"` (its start was worked out, not
  heard) on a word, and `"corrections"` for the app itself.
- Optional, off by default: when the app opens, transcribe every video in a folder you pick, the newest first.
  Videos that already have a transcript are skipped. It says how many there are before it starts.
- **Immich only** clips have their sound copied out before the upload.

**Look and feel**
- A dark "Cinema" design: floating panels, one violet accent, and short fades for screens,
  menus, dialogs and toasts. Animations switch off when Windows' "Animation effects" setting
  is off.
- Messages and Undo appear at the top of the window, so they never cover the timeline.

## One-time setup

Run these in PowerShell or Windows Terminal.

1. Microsoft C++ build tools (Rust needs them on Windows):

   ```
   winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
   ```

2. Rust:

   ```
   winget install --id Rustlang.Rustup
   ```

3. Close and reopen the terminal, then install Tauri's build command (takes a few minutes):

   ```
   cargo install tauri-cli --version "^2" --locked
   ```

4. Copy `ffmpeg.exe` and `ffprobe.exe` into the `tools` folder of this project.

## Working on it in Zed

Open this folder in Zed (File > Open Folder). Open Zed's terminal with Ctrl+` .

Run the app while developing (opens the window; the first build takes a few minutes):

```
cargo tauri dev
```

Make the portable version to use and share (`dist\Clip Creator` and `dist\Clip Creator.zip`):

```
.\build-portable.cmd
```

## Bringing over your settings from the PowerShell version

Before the first start, copy `ClipCreator.settings.json` and `ClipCreator.history.jsonl` from
your old Clip Creator folder next to `Clip Creator.exe` (or into
`%APPDATA%\ClipCreator`). Game names, folders, shortcut keys and the Immich key come across.
Thumbnails and keyframe lists are already shared (`%LOCALAPPDATA%\ClipCreator\thumbs`).

## Where things are

**Interface** (`ui/`, built into the exe; the scripts load in this order and share one scope)

| File | What it does |
|---|---|
| `ui/index.html` | The page layout: library, editor, queue, settings |
| `ui/css/app.css` | All the styling (dark theme) |
| `ui/js/core.js` | Shared helpers, keyframe maths, the timeline view |
| `ui/js/toasts.js` | Toasts (with Undo), quick tooltips, the shortcut key list (F1 / ?), keys that work everywhere |
| `ui/js/timeline.js` | Drawing the timeline and sections, playback, dragging on the timeline |
| `ui/js/keys.js` | Buttons, configurable shortcut keys, undo/redo, markers, J/K/L |
| `ui/js/suggest.js` | Suggested moments: the list and faint flags, keep and dismiss |
| `ui/js/screens.js` | Saved sections, timeline thumbnails and waveform, status messages, screens |
| `ui/js/library.js` | The library: grid/list, sort and filter, hover previews, selection |
| `ui/js/select.js` | Library selection: drag a box, keyboard, the selection bar, files dropped onto the window |
| `ui/js/editor.js` | Opening a recording and playing it |
| `ui/js/export.js` | The export panel: game name, output folder, add to queue |
| `ui/js/hdrfix.js` | Fix washed-out HDR: the options and the live preview |
| `ui/js/queue.js` | The queue screen |
| `ui/js/transcripts.js` | Transcripts: the Queue's tab, adding clips, the settings |
| `ui/js/checker.js` | The transcript checker beside the video in the editor |
| `ui/js/voices.js` | The Voices tab, naming new voices |
| `ui/js/settings.js` | The settings window |
| `ui/js/player.js` | Auto-next, volume and audio tracks, full screen |
| `ui/js/menus.js` | Deleting (with Undo), right-click menus, window behaviour |
| `ui/js/main.js` | Start-up |

A new file in `ui/` also needs a line in `UI_FILES` in `src-tauri/src/server.rs`.

**App** (`src-tauri/src/`)

| File | What it does |
|---|---|
| `main.rs` | The window, single instance, starting up and closing cleanly |
| `server.rs` | Local web server the window talks to, the interface files, video/audio streaming |
| `api.rs` | Every request the window makes (`/api/...`) and what it does |
| `app.rs` | Shared app state |
| `settings.rs` | Loading and saving settings |
| `editor.rs` | Opening a recording, the lossless working copy, preview copies, saved sections |
| `extras.rs` | Timeline thumbnails, waveform, separate audio tracks |
| `library.rs` | Listing recordings, library thumbnails, history |
| `bgprep.rs` | Getting recordings ready for the editor in the background (keyframes, timeline thumbnails, waveform) |
| `queue.rs` | The export / upload queue and its two lanes |
| `export.rs` | Lossless clip cutting and joining, whole-recording exports |
| `hdrfix.rs` | Fix washed-out HDR: converting to SDR, or correcting the colour labels |
| `immich.rs` | Immich uploads and albums |
| `transcribe.rs` | Transcripts: their queue, the Whisper and Parakeet lanes, reading one track |
| `store.rs` | A video's transcript files, in one zip or loose |
| `shelf.rs` | The Transcripts folder: where each video's go, which videos are done, clearing out old ones |
| `checker.rs` | The transcript checker: saving corrections, times for corrected words, comparing with Parakeet |
| `voices.rs` | Speaker recognition: the voice program, the people, labelling clips |
| `speakers.rs` | Who said what: cutting lines and comparing voiceprints, without files |
| `voicetest.rs` | Testing speaker recognition on the user's own clips |
| `suggest.rs` | Finds the suggested moments in the waveforms |
| `moments.rs` | Editor markers saved beside clips for other programs |
| `whisper.rs` | Installing Whisper into the app's folder, and running it |
| `games.rs` | Is a game running? (transcribing waits for it) |
| `media.rs` | Reading video details: length, tracks, keyframes, frame grabs |
| `tools.rs` | Running ffmpeg / ffprobe |
| `naming.rs` | Recording dates (file name, inside the file, Modified, Created), time zone, name template |
| `util.rs` | Folders, JSON files, file ids, moving files, history |
| `platform.rs` | Windows bits: API key encryption, Recycle Bin, Explorer, shortcuts, notifications |

`vendor/tiny_http/` is the web server library tiny_http 0.12.0 (MIT or Apache-2.0) with one fix, so the window can't
hang when it opens several connections at once.

`voices/` is `clip-voices`, a small program of its own that uses [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx).
The app starts it for each batch of clips, so trouble in it never touches the app. While developing, build it with
`cargo build -p clip-voices`.

`src-tauri/whisper/` has the Python script that runs Whisper (`worker.py`) and the exact packages it's
installed with (`requirements.txt`). Both are built into the exe.

Settings, history and the queues: `%APPDATA%\ClipCreator`. Whisper and its models: `Whisper`, and
transcripts: `Transcripts`, and the voices: `Voices`, all next to `Clip Creator.exe` (or in
`%LOCALAPPDATA%\ClipCreator` if that folder can't be written to). `build-portable.cmd` keeps them. Temporary working copies:
`%TEMP%\ClipCreatorApp` (cleared on start and exit).

## How the lossless cut works

Sections start on a keyframe and end just before the next one, so every frame is copied
as it is. Each section is cut into its own file, then the sections are joined with exact
start points and lengths, so joins are seamless (no gaps or repeated frame times). MKV
recordings are first copied to MP4 (also lossless), because cutting MP4 is exact.

## Licence

Clip Creator is released under the [MIT licence](LICENSE).

Whisper isn't part of the download. If you install it from Settings, it comes from python.org's
package, PyPI and Hugging Face, each under its own licence (faster-whisper and the Whisper models
are MIT, the graphics card libraries are NVIDIA's).

Speaker recognition uses sherpa-onnx (Apache 2.0) and ONNX Runtime (MIT), which are in the portable zip, and
downloads pyannote segmentation 3.0 (MIT) and a voice model: WeSpeaker ResNet34-LM, WeSpeaker ResNet293-LM or
NVIDIA TitaNet Large (all CC BY 4.0). See [`licenses/voices NOTICE.txt`](<licenses/voices NOTICE.txt>).

The portable zip also contains `ffmpeg.exe` and `ffprobe.exe` from
[gyan.dev](https://www.gyan.dev/ffmpeg/builds/). They are separate programs licensed under the
GNU GPL version 3, not part of Clip Creator. `build-portable.cmd` puts the GPL text
([`licenses/GPL-3.0.txt`](licenses/GPL-3.0.txt)) and a notice with the exact ffmpeg version,
build options and where to get its source into the zip's `licenses` folder.

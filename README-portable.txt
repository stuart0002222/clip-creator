Clip Creator

Double-click "Clip Creator.exe". Keep the other .exe and .dll files in the same folder.

Library  - your recordings with thumbnails (move the mouse across one to preview it).
           Click a recording to open it, or drop a video onto the window.
           Right-click a recording to play it, show it in its folder, copy its path
           or delete it (to the Recycle Bin). Delete key deletes the selection,
           and Undo on the message brings it back.
           Tick recordings to export them whole: renamed by recording date,
           optionally converted .mkv -> .mp4 losslessly, optionally uploaded to Immich.
Editor   - mark sections, drag them on the timeline, add the clip to the queue.
           Nothing is re-encoded: sections snap to keyframes and join seamlessly.
           The one exception is "Fix washed-out HDR", for HDR games that recorded grey
           and flat: Normal SDR re-encodes the clip (slow in 4K), Keep HDR stays lossless,
           and Both saves one of each.
           M drops a marker, J/K/L change speed, Ctrl+Z undoes, Up/Down volume,
           V mutes.
           Change any key under Settings > Shortcut keys. F1 or ? lists them all.
Ready    - turn on "Get recordings ready for the editor in the background" in Settings
           and recordings with a green dot by their length open in the editor straight away.
Queue    - exports and Immich uploads run in the background while you keep working.
           Closing the window closes Clip Creator; the queue carries on next time.
           Switch off "Save to a folder" to send exports straight to Immich; the
           Queue's "In Immich" tab shows and plays what's already there.

Transcripts - turn your microphone and voice chat tracks into text with a time for every word,
           on this PC only. Install Whisper under Settings > Transcripts (needs an NVIDIA
           graphics card, about 3 GB to download). It finds the tracks with voices by their
           names, or you choose them there. Then switch on automatic transcripts, or
           right-click a recording and choose Transcribe. The transcripts go into the
           Transcripts folder here, one zip file per video. Switch zipping off in Settings
           if another program has to read the .json files. After 30 days they go to the
           Recycle Bin, except ones you corrected. The Transcripts tab
           shows how they're doing. They wait while a game is running. Don't want any of
           this? Switch Transcripts off in Settings and it's gone from the app.

Voices   - says who's talking in the transcripts, on this PC only. Press Download in
           Transcripts > Voices once (32 MB). After the next clip, new voices wait there:
           listen to a few samples and type a name. From then on their lines get that name,
           or "unsure" when it isn't clear. Wrong names can be changed in the transcript, and
           a readable .txt with both tracks is saved with it. The voices are in the "Voices"
           folder here. They never leave this PC. Switch it off in Settings > Transcripts.

Updating - unzip the new version over this folder. Settings, history and the queue are saved
           in %APPDATA%\ClipCreator, and Whisper and your transcripts stay in this folder in
           "Whisper", "Transcripts" and "Voices". Don't delete those folders with the old version.
Thumbnails are cached in
%LOCALAPPDATA%\ClipCreator\thumbs.

Licences are in the "licenses" folder: Clip Creator is MIT. ffmpeg.exe and ffprobe.exe are
separate programs under the GNU GPL version 3, and "voices NOTICE.txt" is about speaker recognition; "ffmpeg NOTICE.txt" says which version they
are and where to get their source code.

Windows may say "Windows protected your PC" the first time (the app isn't signed):
click "More info", then "Run anyway".

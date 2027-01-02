# AGENTS.md: Clip Creator

Standing guidance for AI coding agents. "The owner" is the person who runs this project.
**[Unsure]** means not confirmed. **[May be dated]** means it was true once, so check before relying on it.
If this file and the code disagree, trust the code and tell the owner. This repo is public, so keep personal details out.

## What the app is for
- A portable Windows desktop app that turns long game recordings into short, well-named clips without re-encoding. It can upload them to Immich (a self-hosted photo and video library) and make local transcripts for captions.
- Clip transcripts can optionally be stored in a Postgres 19 database on the user's own server, with local transcript files kept as mirrors. Whole-recording transcripts stay local.
- Built first for the owner (Windows, NVIDIA card, 4K screen), then shared publicly. Features should work with anyone's recordings, not only the owner's track layout.

## The owner's workflow
1. OBS records games to MKV (usually HEVC, 4K60) with separate audio tracks for microphone, game and voice chat. A replay buffer makes shorter files. New recordings keep these tracks separate, but some older ones have unnamed or mixed tracks, so both must work.
2. Open a recording from the Library, mark the good sections in the Editor, and merge them into one clip.
3. Export. The clip is named by game and recording date, and exports queue up while the next recording is edited.
4. Upload to Immich, sometimes as "Immich only" with no permanent local copy. The original can then go to the Recycle Bin.
5. Whisper transcribes the microphone and voice chat separately on the PC, and speaker recognition names the voices.
6. Check words and names for the exported clip only. Whole-recording transcripts are mainly for searching, not correcting.
7. Caption in DaVinci Resolve Studio. The owner has a separate script, not in this repo, that turns the transcript JSON into styled word-by-word captions. The app also writes a caption SRT to import by hand.
   The owner wants transcript zipping left as it is for now and may change it later. Ask before changing the transcript format, file names or zip default.

## Must not be removed or broken
Ask before removing any feature. Adapting one to fit a redesign is fine.

**Recordings and exports**
- Cutting is lossless (`-c copy`). Sections snap to keyframes, so a few extra seconds are accepted. Joins stay seamless, and every audio track and track name is kept. Only HDR to SDR conversion re-encodes video.
- Never touch an original until the output is verified and, if uploading, Immich has confirmed every upload it depends on. Then use the Recycle Bin, never permanent deletion.
- An Immich-only clip keeps its temporary file until the upload is confirmed.
- Default name: `{game} YYYY.MM.DD - HH.MM.SS`, with `-1`, `-2` for clashes. Created and Modified are set to the recording time.
- Default date order: file name, date inside the file, Modified, Created. Dates from the file system show a Check badge, and any date can be edited. The time zone is a setting (default Europe/London).
- Exports, uploads and transcription run in separate lanes. The queue survives closing and crashes. Closing the window stops all work.
- HDR fix offers Normal SDR (the approved look), Keep HDR, or both stacked in Immich with SDR on top.

**Library and Editor**
- Local, Immich and Downloaded sources, hover previews, drag-select with a visible box, Ctrl+A, right-click menus, Delete with Undo, and background preparation.
- Immich downloads are resumable, show progress per video, and stay until the user removes them.
- `Ctrl+K` opens a read-only search everywhere: recordings, exported clips, downloaded and Immich videos, named people, and transcript lines. It is an overlay, not a sixth tab.
- Markers, suggested moments (8 seconds before the peak by default, adjustable from 5 to 10), undo and redo, Auto-next, and configurable shortcuts with the F1 or ? list. Esc steps back one level at a time.
- The transcript beside the video (W) has an on/off toggle. "Check this clip" can be off, a window or a side panel, and must never cover the export button.

**Transcripts and voices**
- One master switch turns transcripts off and hides them but keeps existing data.
- A failed or slow transcript or speaker step must never delay or break saving and uploading.
- Microphone and voice chat are transcribed separately, never as a mix. Single-track recordings are the exception.
- Keep swearing and the spoken words as they are. Mark doubtful words instead of deleting them.
- Transcription waits while a game runs, with a "Transcribe now" override, and frees graphics memory afterwards.
- Hand corrections and hand-set names are never overwritten by automatic work. Redo asks first, and the original is kept as `.original.json`.
- JSON changes are additive: keep existing fields and file names, and keep loading old files. The owner's Resolve script depends on them.
- The 30-day clear-out (on by default, can be switched off) uses the Recycle Bin and spares corrected or checked transcripts and whole recordings. When clip transcripts are stored on the server, the clear-out only removes local clip mirrors and never the database copy.
- Optional transcript server: when switched on, Postgres is the main copy for clip transcripts and local clip files are mirrors. Whole recordings stay local and are never uploaded. If the server is unreachable, cached clip transcripts stay readable and automatic results wait locally, but manual clip edits, checking, speaker naming, deletion and importing are blocked with a clear warning.
- Use "unsure" for weak voice matches. A wrong name is worse than no name. Ask before using a line as a voice sample, and never remove unnamed voice cards automatically.
- Speaker names can be changed quickly: number keys, the unsure filter, and Quick label (Q).
- Recordings, voice samples and voice profiles are never sent to a transcription or voice service. Only chosen clips go to the user's own Immich server.

## Design and layout
- The look is called "Cinema": near-black background, floating rounded panels, one violet accent, pill-shaped navigation, and the video as the main thing on screen. Colours are variables at the top of `ui/css/app.css`.
- Top-level order, Ctrl+1 to 5: Library, Editor, Transcripts, Voices, Queue.
- Transcripts and Voices are list-and-detail "studio" screens. Settings stay out of the main working area.
- Recordings are grouped by day. The export tray appears only when something is selected. Editor controls and timeline share one dock.
- Messages and Undo appear at the top so they never cover the timeline.
- No native browser pop-ups. Prefer inline text or Undo. Keep in-app confirmations for work that would be lost or cannot be undone.
- Show clear progress and status for anything slow, and say why a button is disabled.
- Motion is short and follows the Windows animation setting. No white flash or window resize at launch.
- Put secondary actions in right-click menus instead of stacking buttons. The owner wants the app to feel fast and be something to show off.

## Decisions and reasons
- **Rust and Tauri** replaced a PowerShell and Edge version for speed, stability and easier sharing.
- **Portable zip, no installer.** Settings live in AppData so updates keep them. Whisper, Transcripts and Voices sit beside the app, so the build must never empty that folder.
- **Video is served on its own local port**, because browsers limit connections per address and video could block the interface.
- **`tiny_http` is vendored** with a fix for connections that were never answered. Do not swap it for the crates.io copy.
- **Whisper and the voice program are separate processes**, so a crash or heavy load cannot take the app down.
- **faster-whisper** is used after the owner's own comparison with WhisperX. large-v3-turbo is the default. Voice detection (VAD) and word times are on, conditioning on previous text is off, and there is no noise reduction. Word times about 0.1 seconds out are acceptable.
- **Parakeet** is an optional second opinion that runs on the processor, so it can work beside Whisper.
- **Transcripts have their own folder**, zipped per video by default, because Immich cannot use them. The caption SRT is the exception and sits beside local clips. Automatically removing a recording's transcript after a clip is cut is optional and must stay off by default.
- **Local servers need a fresh token each launch**, check Host and Origin, and send a strict Content Security Policy. Without this, another web page could reach the app or misuse the saved Immich key.

## Rejected or on hold
Do not bring these back without new evidence or a request.
- Re-encoding for frame-accurate cuts, or re-encoding the old catalogue: loses quality and time for little gain.
- Electron, C# and a pure Rust interface: Rust with a web interface was chosen instead.
- "To do" and "Not in Immich" Library filters: not useful when originals are recycled after export.
- Transcripts in Immich descriptions, tags or metadata: they do not help Resolve, and Immich's player does not show external subtitles.
- A hotkey for marking moments while recording: the owner marks them in the app.
- An exact GPU percentage limit: Full, Balanced and Light are used instead.
- Generic contrast and saturation filters for washed-out video: the HDR conversion solved the real problem.
- Automatic re-runs for stuck transcription loops: only flag unusually long repeats.
- A built-in GitHub updater: on hold. PC-specific update scripts stay out of the repo.
- A Resolve plugin in this project: a draft was closed while the owner tries something else. Scripted SRT placement was reported to crash Resolve 21. **[May be dated]**
- ES modules or a bundler: judged high churn for little gain. Still listed as an idea, so ask first.
- Clipper, the status avatar and local AI assistant: tried and parked on draft PR #36. It is not in `main` or the portable build. Do not bring it back without a request and a fresh design.

## Parked ideas for later
Not current work. Do not start these without a request.
- **DaVinci Resolve handoff:** the Resolve plugin itself remains parked, but the next features section below prepares its data. Eventually a Resolve plugin or script could pull a clip from Immich and build captions from the transcript server. Keep the data tool-agnostic: stable clip ids, transcript revisions, output variants with Immich asset ids, exact frame rate as a ratio, audio track roles, cut ranges, markers, caption SRT and the unchanged transcript JSON. A future caption package should come from a versioned owner-scoped read-only API or view, not the shared database login. No plugin in this project for now.
- **Local AI clip summaries:** small clips could be summarised locally on the PC (for example a local vision model plus the transcript) and the descriptions stored in Postgres for search later. No AI code, tables, embeddings or model choices now. If added, summaries must be a separate derived layer: clip id, transcript revision, start/end, model and prompt version, status, stale on change. They must never overwrite hand corrections, and nothing is sent to a remote service.

## Transcript server (optional)
- Setup lives in `docker/clipcreator-db/` and its README. It is Postgres 19 in its own container, volume and database, never Immich's database. Postgres 18 and later mount the volume at `/var/lib/postgresql`; do not change a major image version without a dump and restore. Keep server addresses, passwords and real clip names out of the repo.
- Schema migrations are numbered files in `src-tauri/sql/` (`000N_name.sql`). Never edit an applied migration. Add a new file and bump `LATEST_SCHEMA` in `transcriptdb.rs`. Current schema version: 2. Migrations run under an advisory lock, run at app start in server mode and on Test connection, and refuse a database newer than the app.
- Clips are owned by the Immich user id from `/users/me`. One shared database login is deliberate, so every clip query must filter by owner. Voice data is still local; shared voices on the server are not implemented yet.
- The database password is DPAPI-encrypted, never returned to the window and never logged. A saved password is only used for the exact saved host, port, database and user. Unit tests must never contact a configured real server (`active()` returns None under `cfg(test)`).
- Automatic transcription and speaker work save locally as pending and upload later when the server is down, without blocking saving, uploads or exports. Pending entries store only the changed files as deltas and are merged over the server copy when uploading; never upload a partial local mirror as a whole clip. Reads used for overwrite decisions (`read_result`, `corrected_result`, `existing_result`) must tell an unreachable server apart from missing data. Manual clip edits, checking, speaker naming, deletes and imports are blocked while it is unreachable.
- Imports skip clips already on the server so stale local mirrors cannot overwrite newer server text. A database connection failure is cached briefly so an outage does not add a timeout to every list refresh or export, and background sync retries schema preparation after the server returns.
- Server delete is a soft delete with Undo; files and rows stay until deliberately cleaned. Clear pending uploads on delete. Do not add automatic deletion of whole-recording transcripts.

## Technical rules
- `src-tauri/src` is the app, `voices/` is the speaker program, `src-tauri/whisper/` is the Python worker, and `ui/` is plain HTML, CSS and JavaScript with no build step.
- All primary agents and subagents use `opencode-go/deepseek-v4.1-flash`. Do not add Claude or Anthropic model references to `.opencode/agents/`.
- The interface is built into the exe, so changes to `ui/` only appear after a rebuild.
- UI scripts share one global scope and load in order from `ui/index.html`. A new file also needs an entry in `UI_FILES` in `src-tauri/src/server.rs`. Keep existing element IDs and hooks.
- Put user, file, transcript and Immich text through `esc()` or `textContent`. Never weaken the token, Host, Origin or CSP checks.
- Save on window close with `beacon()` in `ui/js/core.js`. It puts the launch token in the URL because `navigator.sendBeacon` cannot send the `X-CC-Token` header. Any new close-time request must do the same.
- The Immich key is encrypted with Windows DPAPI and never sent to the window. Never log it or send it to an unsaved server address, and never clear it silently.
- Write settings and queue files atomically, and keep old settings loading. Start child processes so they close with the app.
- If an Immich feature needs a new API permission, update the list in Settings and the README.
- Never commit recordings, transcripts, real clip names, voice data, personal paths, server addresses or keys. Use made-up test data.
- The version is in `src-tauri/Cargo.toml`, `voices/Cargo.toml`, `Cargo.lock` and `src-tauri/tauri.conf.json`. Keep them matching.
- Do not run a repo-wide `cargo fmt`. The code was never fully formatted, so it buries real changes. **[May be dated]**

## Build and test
Run from the repo root in PowerShell on Windows. Needs stable Rust. The JavaScript check needs Node.
- Check: `cargo check -p clip-creator`. Tests, also run by CI on Windows: `cargo test -p clip-creator`
- Voice program: `cargo build --locked -p clip-voices`
- JavaScript syntax: `Get-ChildItem ui\js\*.js | ForEach-Object { node --check $_.FullName }`
- Development window: `cargo tauri dev` (needs `tauri-cli`).
- Browser testing: `cargo build -p clip-creator`, then `target\debug\clip-creator.exe --server`. It prints a private address with a token. Set `CLIPCREATOR_DATA` and `CLIPCREATOR_CACHE` to temporary folders first, so tests do not touch real settings.
- Portable build: `.\build-portable.cmd`. Needs `ffmpeg.exe` and `ffprobe.exe` in `tools\`. Output is in `dist\`.
- CI covers only the app's Rust tests. Test the interface, Recycle Bin, GPU work, Immich and Resolve by hand, and say what was not tested.
- Add a test for any change that deletes, overwrites or moves files. Use temporary folders, never real recordings.

## Current state
As of 2027-01-02, `main` includes the Ctrl+K search, safer transcript cleanup and download clearing, the close-time save and queue-message fixes, and the optional Postgres 19 transcript server for clip transcripts (schema version 2). The automated Rust tests and the JavaScript syntax checks pass. Live Postgres behaviour is tested by hand because CI has no database.
- Shared voice data on the transcript server is not implemented yet. Voices stay local; clip transcripts and the shared database connection are in place.
- Clipper and the local assistant are kept on draft PR #36 only. They are not part of `main` or the portable zip.
- `README.md` and its screenshots are behind the code. Update them in a focused pass before a release, as well as `README-portable.txt` if its steps changed.
- This file is the single project context for people and AI agents. Earlier branch notes live in git history.

## Next features to build (handoff)
The transcript server is already on main. Schema version 2 stores clip transcripts and checked state in Postgres. Whole recordings, voice data and clip edit/output details are not covered yet. Read the Transcript server section, `transcriptdb.rs`, `store.rs`, `said.rs`, and the SQL migrations before starting. Live Postgres checks are manual; unit tests must not contact a server. Build these one phase at a time on separate branches.

### 1. Reconcile local transcript edits
When server storage is off, edits stay in local mirrors and Send existing skips clips already on the server. Detect local/server differences by comparing local artifact SHA-256 values with `clip_files.sha256`. When storage is turned back on, show a reconciliation choice: upload the local version or refresh it from the server for each differing clip, and skip identical clips. Never silently overwrite a differing copy. Pending outage deltas must merge first. Opening a server clip must not read an older local mirror unless the user chose to keep local changes. Include keyboard and plain inline UI rather than native popups. Add tests for identical, local-only, server-only and changed copies.

### 2. Clip edit and output records for Resolve handoff
`clip_edits` and `clip_outputs` exist from migration 1 but are never populated. Fill them on export and upload: clip game, recording date and time zone; source recording identity; ordered cut sections with snapped times; markers/moments; technical media facts; audio track roles; every output variant (clip, SDR, HDR, remux, Immich-only); sizes, paths, Immich asset ids and SDR/HDR stack groups. Update Immich ids after upload/link. Backfill existing clips only where history or links prove the data; leave unknown fields blank. Do not build the Resolve plugin yet. Keep stored data tool-agnostic and keep transcript JSON, file names and zip default unchanged. Remember output rows can outlive deleted local files when the clip is Immich-only.

### 3. Shared voice data
Only named people sync to the server, with samples, per-model voiceprints, revisions and ownership. Models, unnamed voices, skipped choices and local seen history stay local. Local Voices files become a cache of the shared book pulled before voice work. Both people can edit with revision conflict prompts; new samples append and never overwrite; no automatic merge by voiceprint. Store per-clip voiceprints in Postgres so shared renames and merges can relabel older clips on each owner's PC while keeping hand corrections protected. Manual voice edits are blocked when the server is unreachable; automatic speaker work continues with pending changes. Existing named voices upload once; duplicates wait for manual merge. Never upload voice models or unnamed voices.

## How the owner likes to work
- Be direct. Lead with the answer, point out weak ideas, separate evidence from judgement, and give a confidence level when it matters.
- For a big or unclear change, give a short plan and at most three questions, then wait for approval. Mock up major redesigns first. For small changes, go ahead and state any assumption.
- Finish and test current work before starting something new. Suggest improvements, but do not add them uninvited.
- The owner is fairly new to GitHub and tests builds on their own PC. Give exact steps in order, with complete copy-ready commands.
- Work on a branch and use a pull request. Do one feature at a time. Small related fixes can be grouped so they are tested in one round. Commit only after the owner has tested or approved. Never push to `main`, merge or force push unless asked.
- After a change, list what to test, with expected results and the riskiest parts first. Never call something tested if it was not.
- Do not bump the version, publish a release or refresh the README for a release until the owner says that version is ready.
- Write public text plainly: no em dashes, filler or sales language.
- The README can lag behind the code between releases. Refresh it and its screenshots before a release when the owner says that version is ready.

# HANDOVER — Clip Creator

_Last updated: 2027-01-01. Branch: `fix/safe-deletes`, based on `main` at `5cd5575` (PR #33 merged; includes `c3db433` security hardening + Review/Voices redesign and `bd0d6a0` Immich hub/downloads/captions). The changes on this branch are committed: `src-tauri/src/api.rs`, `src-tauri/src/transcribe.rs`, `src-tauri/src/util.rs` and this `HANDOVER.md`. The branch is pushed for a pull request (not merged)._

## Goal

Bring Clip Creator to a near-finished state without removing existing features:

1. Harden the local HTTP API, child-process cleanup and crash-safety.
2. Redesign the Transcripts and Voices screens into a consistent "Review Studio" / "Voices Studio" experience.
3. Make Library a hub for local recordings **and** Immich (browse, stream missing videos with transcripts, download/edit, transcribe from Immich), with Queue focused on jobs.
4. Add DaVinci Resolve caption SRT generation (phrase-based, speaker-labelled) and optional auto sidecar files.
5. Tidy settings (Storage, Diagnostics, reorganised Transcripts pane), add progress feedback, transcript cleanup actions and error reporting.

## Key decisions and why

- **Local API security**: per-launch 256-bit token (`X-CC-Token` header for API calls, `?token=` for media/img URLs, token in the index URL), `Host`/`Origin` validation, strict CSP on the index, `nosniff`/`no-referrer`/frame-deny headers, 16 MB body cap. Reason: any page in the browser could otherwise reach `127.0.0.1`; CSP blocks script injection inside the app WebView too.
- **Saved Immich key** only tested against the saved server URL; DPAPI failures become visible errors and are logged instead of silently clearing the key.
- **Windows Job Object** (`KILL_ON_JOB_CLOSE`) on the app process so ffmpeg/ffprobe/Whisper children die if the app crashes or is killed. Falls back to old cleanup if assigning to the job fails.
- **Atomic writes** flush with `sync_all` before rename; settings/queue save failures are logged, queue retries. Panics in request handlers and decryption failures go to `clip-creator.log` (rotated ~2 MB). History log rotates at 5 MB and readers read both files.
- **Review Studio**: Transcripts uses three columns — thumbnail clip rail / player + transcript lines / inspector for title, status and primary action. Transcribe queue strip stays inside Transcripts. Voices is a top-level nav tab and a master–detail studio (Needs a name / People / Skipped, focused naming card, person profile with sample rows, inspector with tips / earlier clips / test). Keeps all IDs/JS hooks.
- **Shortcut order**: `Ctrl+1..5` = Library, Editor, Transcripts, Voices, Queue (matches nav; help overlay updated).
- **Library sources**: `Local | Immich | Downloaded`. Immich moved out of Queue. Queue now has `All / Active / Finished` filters.
- **Immich links**: `ClipCreator.immich-links.json` in the app data folder stores `out:<lower>` → asset id, `name:<lower>` → asset id, `assetout:<assetId>` → transcript out, and `nolink:<lower>` after a manual unlink. Uploads link their asset id automatically; opening a missing-video transcript tries saved link, then exact filename + duration search, auto-links only a single/clear match; manual `Link to Immich…`, `Change Immich link…`, `Unlink from Immich` are in the transcript `⋯` menu.
- **Remote playback**: reuses existing `/immich/video/{id}` byte-range proxy and token query param in the player. Local file always wins; remote hides Voices-only. `Download to edit` fetches `/assets/{id}/original` (needs `asset.download` permission) and opens the Editor.
- **Persistent downloads**: originals downloaded from Immich now go to `%LOCALAPPDATA%\ClipCreator\downloads\<assetId>\<name>` (not cleared on exit), shown in Library → Downloaded with open/play/transcribe/show/remove/clear-all. This answers "where does a downloaded video go when I back out of the editor?"
- **Concurrent downloads**: progress state is per asset id in a map; different assets download at once with individual progress toasts and Cancel. Same asset twice returns "That video is already downloading." Partial `.part` files are kept and resumed with `Range: bytes=<have>-`; 416 restarts cleanly.
- **403 on download** was a missing Immich permission `asset.download` (separate from `asset.view`). `Test connection` now checks it with a one-byte Range request; error messages name it.
- **Caption SRT**: `checker::caption_srt` builds readable phrase cues from saved corrected segments (not applying corrections twice), merges mic + discord by time, prefixes speakers (`You: …`, named speaker), wraps at ~42 chars/line with max ~84 chars, ~6.5s, no overlaps. Manual `Save caption SRT (DaVinci Resolve)…` uses a save dialog; setting `tr_caption` (default on) auto-writes `<clip>.captions.srt` beside local clips on transcription finish, carried transcript export, correction and speaker naming. Skips temp/work copies and non-local clips.
- **Delete transcript**: local Library right-click, Queue clip right-click (`transcriptItems`) and Immich card context menu all call `deleteTranscriptFor` → `/api/said/delete` (Recycle Bin) + unlink from Immich; video untouched.
- **Drop recording transcript**: setting `tr_drop_source` (default off) deletes the source recording's transcript after a successful clip export (clip keeps its own carried copy). Warns that later clips from the same recording won't inherit the recording's words.
- **Settings**: Transcripts pane reorganised into cards (`Whisper`, `When to transcribe`, `Audio tracks & speakers`, `Saving & cleanup`) with an `Advanced` `<details>`; IDs preserved. App pane gained Storage (sizes/counts/Open, Clear temporary files guarded against active editor/queue/transcription) and Diagnostics (Copy diagnostics, Open log folder). Voices gear scrolls to the voices section.
- **Window title**: shows `Clip Creator — Exporting/Uploading/Transcribing N%` via `/api/title`; reset when idle. Taskbar progress bar not implemented.
- **Auto-watch**: Library Local checks `/api/files` signature every 5s while visible and quietly reloads when recordings change. Empty library state has Choose folder / Open file buttons.
- **Immich transcribe with track picker**: checks existing linked transcript first (opens it); otherwise downloads to cache and opens the existing Add videos dialog (`TR.immich` links the job via `/api/tr/link-immich` after Add), so old unnamed tracks can be chosen.
- **Failed approaches kept out**: pushing transcripts into Immich description/tags/metadata was tested and kept as a diagnostic script (`tools/test-immich-transcript.ps1`), but abandoned for captions because Immich metadata does not help DaVinci Resolve and Immich's player doesn't expose external subtitles. A single global Immich download state was replaced by per-asset download states. Temporary work-dir downloads were replaced by the persistent Downloaded folder/tab. Trying to reuse `tr::add` directly from Immich was replaced by the Add videos modal flow.
- **Bugs found and fixed while building**: `renderLibrary()` removed the `hidden` class on `#lib` when returning from Editor in Immich view (caused local grid + Immich grid mixing — "split timeline"); caption SRT applied corrections twice on already-corrected segments; existing transcript could be overwritten by Immich transcribe; global download progress mismatched multiple downloads; menu labels with HTML entities displayed literally in `openMenu`; progress `.bar` fixed 340px overflowed queue cards; filter with zero rows left stale selection; help overlay showed old Ctrl+4/5 order; `Tools/test` Immich upload needed multipart field `assetData` (not `asset`).

## User preferences

- Likes the dark "Cinema" look, floating rounded cards, one violet accent; wants consistency with it.
- Likes master–detail studio layouts (Review Studio, Voices Studio) and clear status/progress feedback.
- Wants no features ripped out; changing/altering to fit is OK.
- Wants thorough double-checking for easy-to-miss bugs, and explicit test lists.
- Has asked to finish current changes only — don't start new features until reviewed.
- Prefers contextual right-click actions (delete transcript on local/Immich, etc.) and keeping downloaded/managed items visible in the Library.
- Immich expected permissions now include `asset.read`, `asset.view`, `asset.download`, `asset.upload`, album permissions, `stack.create`.

## Files changed on `fix/safe-deletes` (committed)

- `src-tauri/src/api.rs`: `/api/downloads/delete` compares paths in one canonical form; `/api/downloads/clear` refuses while any Immich download is active and moves entries to the Recycle Bin via `platform::recycle`.
- `src-tauri/src/transcribe.rs`: `using_path` uses the shared path comparison; `drop_recording_transcript` only drops the recording transcript when the clip has a separate transcript that exists and can be read.
- `src-tauri/src/util.rs`: `path_key` / `same_path` helpers for canonical (`\\?\`) vs normal path comparison.
- `HANDOVER.md` (tracked; updated to current git state).
- Added tests: `api::tests::paths_match_even_when_one_is_canonical`, `api::tests::clearing_downloads_refuses_while_active_and_recycles_otherwise`, `transcribe::tests::recording_transcript_is_kept_unless_the_clip_has_its_own_readable_one`.

The previous batch (Immich hub, downloads, captions, Review/Voices Studio, security hardening) is committed and merged in `bd0d6a0` / `5cd5575` (PR #33). Its highlights by file remain valid:
- `immich.rs`: link map + `nolink`, `find_videos`, `download_to_work` (persistent downloads), per-id download progress/cancel + resume, `download_original` 403 messaging, `asset.download` test, `videos()` returns linked `transcript`, `download_to_work` for edit/transcribe.
- `said.rs`: `clip_names`, `remote_asset` (link/name+duration auto-link, respects `nolink`), `list()`/`open()` include `immich`/`id`, caption helpers consumed by UI.
- `checker.rs`: caption SRT generator + `write_caption_beside` / `refresh_caption`, tests, hooks in save/label.
- `transcribe.rs`: `refresh_caption` hooks in `write`/`after_export`, `using_work_dir` / `using_path` / `using_downloads`, `drop_recording_transcript`.
- `queue.rs`: link upload asset ids, drop source transcript after clip export, queue saver errors.
- `api.rs`: `/api/downloads/list|delete|clear`, `/api/immich/edit|progress|cancel`, `/api/tr/caption|immich-check|link-immich|immich`, `/api/storage|clear-temp`, `/api/diag`, `/api/title`.
- `settings.rs`: `tr_caption`, `tr_drop_source` config fields/JSON/read.
- `util.rs`: `downloads` path, `write_atomic` sync, logs, history rotation helpers.
- `ui/js/immich.js`: Library Immich + Downloaded logic, search/sort/transcripts-only, progress toasts, download/edit/transcribe-for-later, unlink/link, delete transcript action.
- `ui/js/menus.js`: `Delete transcript…` in `transcriptItems` + `deleteTranscriptFor`.
- `ui/js/library.js`: auto-watch, empty state, hidden-class fix in `renderLibrary`, persist list.
- `ui/js/said.js`: Review Studio, caption menu, link/unlink, change link, remote player wiring, status chips, empty states, queue strip, `immichDownload` using new progress helper.
- `ui/js/transcripts.js`: queue render, settings cards/values (`trCaption`, `trDropSource`), transcript link on add, picker modal `TR.immich`.
- `ui/js/voices.js`: Voices Studio rendering, search/filter, actions menu, skip advance, status count nav.
- `ui/js/miniplayer.js` / `checker.js`: remote stream source using `CK.immich`, hidden Voices-only for remote, error notes, `CK.immich` reset.
- `ui/js/settings.js`: Storage/Diagnostics, new caption checkbox handling.
- `ui/js/core.js`: token meta/auth helper, window title helper, NO_TIMEOUT additions.
- `ui/js/toasts.js`: `taskToast` progress toast helper, help overlay Ctrl+4/5 fix.
- `ui/js/queue.js`: Active/Finished filter, remove Immich tab logic.
- `ui/js/screens.js`: show hooks (`onLibraryShown`).
- `.github/workflows/ci.yml`, `rust-toolchain.toml`, `tools/test-immich-transcript.ps1` added in `c3db433`.

## Files changed on `fix/delete-followups`

- `src-tauri/src/transcribe.rs`: `after_export` clears the queue job's transcript place first; `drop_recording_transcript` passes that place as `clip_out` instead of looking the clip up by name, so a reused clip name can't lend an old transcript. The recording's transcript is only dropped when its own place is readable (zip opens, no loose role file beside a zip, at least one track, every track readable), the transcript belongs to this recording (`belongs_to_recording`: a whole recording, or in the recording's own folder with every track made from the recording, or a matching done entry for both source and place, case-insensitive; a matching name alone isn't enough), and the clip has a readable transcript of its own for every track the recording has.
- `src-tauri/src/api.rs`: `/api/downloads/clear` lists all entries before recycling anything and returns `Couldn't read the Downloaded folder: {e}` on any listing error, so a Windows error never appears as a file name. A missing folder still returns `(0, [])`. Reporting files inside a failed folder stops at the first listing error, so a repeating error can't loop forever.
- `ui/js/immich.js`: the `Clear all` partial-failure toast now reads `Cleared N downloaded folder(s). Couldn't remove: a, b, c and M more. They may be open in another program or too big for the Recycle Bin.`
- Tests added against `HEAD`: 5 in `transcribe.rs` (`recording_transcript_needs_a_readable_clip_copy_of_every_track`, `recording_transcript_is_kept_for_a_reused_clip_name`, `recording_transcript_must_be_made_from_the_recording`, `recording_transcript_files_must_all_be_readable`, `recording_transcript_must_belong_to_the_recording`) and 5 in `api.rs` (`clearing_downloads_reports_partial_failures_and_keeps_going`, `clearing_downloads_names_files_inside_a_failed_asset_folder`, `clearing_downloads_reports_when_every_entry_fails`, `clearing_downloads_errors_when_the_folder_cannot_be_read`, `clearing_downloads_treats_a_missing_folder_as_empty`). `cargo test -p clip-creator`: 70 pass.

## Failed / abandoned approaches

1. **Immich transcript via description / tags / custom metadata**: verified working with `tools/test-immich-transcript.ps1`, but decoupled from DaVinci and inline captions; abandoned for caption SRT.
2. **Single global download state**: rejected because it blocked concurrent downloads; replaced with per-asset map + per-token progress.
3. **Keeping downloads in `work_dir/immich`**: invisible and cleared on exit; replaced with persistent `%LOCALAPPDATA%\ClipCreator\downloads` and Library → Downloaded.
4. **Direct `/api/tr/immich` add** without track picker: replaced by `immichTranscribe` → check existing → `/api/immich/edit` → `openTranscribe` modal with `TR.immich` link.
5. **`renderLibrary()` class overwrite**: root cause of the mixed grid/timeline bug; fixed by re-adding `hidden` when source != local.
6. **Test script multipart field `asset`**: Immich expected `assetData` (fixed).

## Build and test commands

```powershell
# Rust compile / tests
cargo check -p clip-creator
cargo test -p clip-creator          # currently 60 passed

# JS syntax check (PowerShell)
Get-ChildItem ui\js\*.js | ForEach-Object { node --check $_.FullName }

# Run dev app
cargo tauri dev

# Debug server mode for headless smoke tests (prints URL with token)
cargo build -p clip-creator
target\debug\clip-creator.exe --server

# Portable build / release (keeps Whisper/Transcripts/Voices folders in dist)
.\build-portable.cmd
```

`CLIPCREATOR_DATA` / `CLIPCREATOR_CACHE` env vars point test runs at temp data/cache folders (used for browser smoke tests). Immich diagnostics script: `powershell -ExecutionPolicy Bypass -File tools\test-immich-transcript.ps1 [-Video path] [-SkipTags]`.

## Known bugs / limitations / risks

- No known compile/test failures; current automated checks: `cargo test` 70 pass (13 new safety-delete tests), `node --check` clean.
- `Delete transcript`/downloads delete/clear still use the Recycle Bin; `Clear all` now refuses while any Immich download is active and recycles instead of permanently deleting.
- Taskbar progress bar is not implemented (window title only).
- `Download to edit` on multiple Immich cards at once launches downloads concurrently; whichever finishes last opens in Editor (last one wins). Use `Download only` for batches.
- Download progress toast for the transcript menu's save-dialog path shows "starting download…" while the Windows dialog is open, then updates after choosing a filename.
- Auto-resolve by name can only guess when exact filename + duration is clear; ambiguous videos remain unlinked until the user uses **Link / Change Immich link**.
- `tr_drop_source` is destructive to the recording's transcript on first clip (intended; default off). Later clips from the same recording won't inherit transcript words.
- Deleting a downloaded video is refused while it's the Editor source, waiting in queue, or used by a transcript job; `Clear all` is likewise refused.
- `Clear temporary files` clears working copies/`.part` files (not persistent downloads; blocked while editor/queue/transcription uses work dir).
- Caption auto sidecar only updates for local clips (skips work/downloads); files are named `<clip>.captions.srt`; disabling the setting does not remove existing sidecars.
- Voices/Transcript old `.srt` remains word-per-subtitle (new caption SRT is separate and clearly labelled).
- Existing docs (README) describe older UI text in places; not updated in this pass.
- Frontend is still shared-scope scripts (no modules/bundler yet).

## What I have tested

Automated/compiler:
- `cargo check -p clip-creator` passes (only pre-existing `tiny_http` vendor warnings).
- `cargo test -p clip-creator`: 60 passed, including caption SRT tests and the 3 new safety-delete tests (canonical/normal path match, clear refuses active downloads and recycles otherwise, drop recording transcript requires separate readable clip transcript).
- `node --check` on all UI JS files passes.

Browser smoke tests against rebuilt debug app with seeded profile + mock Immich:
- Security: no-token 403, valid token 200, wrong Host 403, cross-site Origin 403, CSP/header presence; token/media flow works.
- Review Studio: seeded transcripts render, row selection, search hit/highlight, empty state/actions, queue strip mocked, transcript `⋯` menu including caption SRT, mark checked.
- Voices Studio: mocked voices render, row selection, search focus preservation, person `⋯` menu; Voices nav active state.
- Library/Immich/Downloaded: Local empty state; Immich source setup state; mock Immich grid loaded 2 cards; search/sort/transcripts-only; remote stream in player (`readyState 4`, duration 6s, seekable); `Download to edit` temp/cached in downloads and opened Editor; transcribe opened Add videos dialog with track picker; concurrent `Download only` two cards produced 2 Downloaded cards; `renderLibrary` no longer un-hides local grid while in Immich/Downloaded; `Clear temporary` storage UI present.
- Queue filters present; Settings Storage rows; caption checkbox default checked.
- Mock-Immich note: 502 thumbnail errors in test were expected (mock has no thumbnail endpoint).

User-confirmed earlier (before the `fix/safe-deletes` batch):
- Security rebuild checks passed (403/200 etc.).
- Transcripts/Voices redesign worked in real rebuilt app.
- Download-from-Immich-to-edit flow from transcript worked in testing.
- Immich test script worked after `assetData` fix; 403 on original traced to missing `asset.download` permission (fix added here).

## What is untested (needs manual verification after rebuild)

1. **Multiple downloads**: click several Immich cards' Download only quickly; each toast tracks its own bar; cancel one doesn't cancel others; resume after cancel/restart; same asset double-click message.
2. **Downloaded tab**: files persist across app restart; open in Editor; back out returns to Downloaded without local/Immich grid leak; right-click Remove + Clear all; blocked while editor/queue/transcription use them; storage sizes update.
3. **Timeline bug**: the exact scenario from the screenshot — open downloaded clip, back out — confirm only one library grid is shown; repeat from Local and Immich.
4. **Delete transcript**: local Library right-click, Queue clip right-click, Immich card right-click with Transcript badge; check Recycle Bin, badge disappears, streaming stops, re-transcribe re-links; no-transcript message.
5. **Drop recording transcript setting**: with it on, export clip from transcribed recording → recording transcript gone, clip transcript/SRT intact; with it off unchanged; second clip from same recording after deletion.
6. **Immich transcribe picker** with real unnamed multi-track recording: Add videos opens, choose tracks, add → linked job; after job finishes and app restarts, remote streaming works (temp no longer needed); existing transcript case skips download.
7. **Immich real server**: `asset.download` permission included in key; Test connection shows ✓ for `asset.download`; Download to edit/Download only/Transcribe work against real server; 403/401/offline errors clean.
8. **Caption SRT auto**: export clip from recording with existing transcript → `<clip>.captions.srt` next to it; export clip that transcribes after → SRT appears on finish; correcting/removing/naming updates it; setting off prevents new sidecars; HDR both outputs; DaVinci Resolve import timing/speaker formatting.
9. **Settings/Storage**: Clear temporary files blocked while editor/queue/transcription busy, works idle; Storage rows/Open; Copy diagnostics; Voices gear scroll; Ctrl+4/5 and help overlay; window title progress/reset.
10. **Regressions**: Library auto-watch/empty buttons; Queue All/Active/Finished with real jobs; transcript link/unlink/change link across restarts; remote-only clip player error when offline; Voices Studio rename/merge/re-record/delete; all previous security checks after rebuild.
11. **HANDOVER/README doc** text mentions old paths/labels; update docs later if desired.

## Next steps

1. Rebuild (`build-portable.cmd` or `cargo tauri dev`) and run the manual test list above; report any failures.
2. Manually verify the committed `fix/safe-deletes` changes in the pull request: delete a downloaded video while it is open/in queue/transcribing (now refused), Clear all while an Immich download is active (refused) and when idle (moves to Recycle Bin), and drop-source transcript setting with/without a separate readable clip transcript.
3. Optional remaining ideas (not started): remember game name per library folder + bulk set; `Ctrl+K` command palette / unified search; transcript search filters (date/game/speaker); transcript-driven suggested moments; voice sample quality hints + Voices keyboard shortcuts; taskbar progress bar; GitHub Release automation; frontend ES modules + Playwright smoke tests; update README for new features.

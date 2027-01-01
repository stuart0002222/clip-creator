-- Clip Creator schema 1: clip transcripts, edit information and searchable lines.
-- Artifacts are stored as exact bytes so the existing file formats stay unchanged.

CREATE TABLE clips (
    id text PRIMARY KEY DEFAULT gen_random_uuid()::text,
    owner_id text NOT NULL,
    name text NOT NULL DEFAULT '',
    game text NOT NULL DEFAULT '',
    local_path text NOT NULL DEFAULT '',
    source_recording text NOT NULL DEFAULT '',
    recorded_at timestamptz,
    recorded_tz text NOT NULL DEFAULT '',
    exported_at timestamptz,
    duration double precision NOT NULL DEFAULT 0,
    file_size bigint NOT NULL DEFAULT 0,
    file_mtime bigint NOT NULL DEFAULT 0,
    immich_asset_id text NOT NULL DEFAULT '',
    transcript_model text NOT NULL DEFAULT '',
    transcript_language text NOT NULL DEFAULT '',
    corrected boolean NOT NULL DEFAULT false,
    second_opinion boolean NOT NULL DEFAULT false,
    line_count integer NOT NULL DEFAULT 0,
    revision bigint NOT NULL DEFAULT 1,
    checked_at timestamptz,
    to_check_at timestamptz,
    deleted_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX clips_owner_active ON clips (owner_id) WHERE deleted_at IS NULL;
CREATE INDEX clips_owner_immich ON clips (owner_id, immich_asset_id) WHERE immich_asset_id <> '';

-- How a clip was made, for finding or rebuilding it in an editor later.
CREATE TABLE clip_edits (
    clip_id text PRIMARY KEY REFERENCES clips(id) ON DELETE CASCADE,
    source_path text NOT NULL DEFAULT '',
    source_size bigint NOT NULL DEFAULT 0,
    source_mtime bigint NOT NULL DEFAULT 0,
    source_duration double precision NOT NULL DEFAULT 0,
    segments jsonb NOT NULL DEFAULT '[]'::jsonb,
    moments jsonb NOT NULL DEFAULT '[]'::jsonb,
    source_width integer,
    source_height integer,
    source_fps_num integer,
    source_fps_den integer,
    source_rotation integer,
    source_codec text NOT NULL DEFAULT '',
    source_hdr text NOT NULL DEFAULT '',
    source_audio jsonb NOT NULL DEFAULT '[]'::jsonb,
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Each produced file of the clip, including Immich references for pulling media later.
CREATE TABLE clip_outputs (
    id text PRIMARY KEY DEFAULT gen_random_uuid()::text,
    clip_id text NOT NULL REFERENCES clips(id) ON DELETE CASCADE,
    kind text NOT NULL DEFAULT '',
    path text NOT NULL DEFAULT '',
    size bigint NOT NULL DEFAULT 0,
    mtime bigint NOT NULL DEFAULT 0,
    immich_asset_id text NOT NULL DEFAULT '',
    stack_group text NOT NULL DEFAULT '',
    is_primary boolean NOT NULL DEFAULT false,
    duration double precision NOT NULL DEFAULT 0,
    width integer,
    height integer,
    fps_num integer,
    fps_den integer,
    rotation integer,
    video_codec text NOT NULL DEFAULT '',
    hdr text NOT NULL DEFAULT '',
    audio_tracks jsonb NOT NULL DEFAULT '[]'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX clip_outputs_clip ON clip_outputs (clip_id);
CREATE INDEX clip_outputs_immich ON clip_outputs (immich_asset_id) WHERE immich_asset_id <> '';

-- A video's transcript files, exactly as written on disk (mic.json, discord.srt, and so on).
CREATE TABLE clip_files (
    clip_id text NOT NULL REFERENCES clips(id) ON DELETE CASCADE,
    tail text NOT NULL,
    data bytea NOT NULL,
    sha256 text NOT NULL DEFAULT '',
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (clip_id, tail)
);

-- Lines for searching and jumping to a time. The full words stay in the JSON artifacts.
CREATE TABLE clip_lines (
    clip_id text NOT NULL REFERENCES clips(id) ON DELETE CASCADE,
    role text NOT NULL,
    line_no integer NOT NULL,
    start_sec double precision NOT NULL DEFAULT 0,
    end_sec double precision NOT NULL DEFAULT 0,
    speaker text NOT NULL DEFAULT '',
    text text NOT NULL DEFAULT '',
    flags jsonb NOT NULL DEFAULT '{}'::jsonb,
    search tsvector GENERATED ALWAYS AS (
        to_tsvector('simple', coalesce(speaker, '') || ' ' || coalesce(text, ''))
    ) STORED,
    PRIMARY KEY (clip_id, role, line_no)
);

CREATE INDEX clip_lines_search ON clip_lines USING gin (search);
CREATE INDEX clip_lines_clip ON clip_lines (clip_id);

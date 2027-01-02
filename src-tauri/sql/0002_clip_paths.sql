-- Where a clip's transcript mirror lives on the PC, plus the counts the list needs.

ALTER TABLE clips ADD COLUMN out_path text NOT NULL DEFAULT '';
ALTER TABLE clips ADD COLUMN doubts integer NOT NULL DEFAULT 0;
ALTER TABLE clips ADD COLUMN unsure integer NOT NULL DEFAULT 0;

CREATE UNIQUE INDEX clips_owner_out
    ON clips (owner_id, lower(out_path))
    WHERE deleted_at IS NULL AND out_path <> '';

CREATE INDEX clips_owner_video
    ON clips (owner_id, lower(local_path))
    WHERE deleted_at IS NULL AND local_path <> '';

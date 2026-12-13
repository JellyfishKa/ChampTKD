-- NULL keeps the division-wide format for all stages in existing tournaments.
ALTER TABLE division ADD COLUMN stage_format_json TEXT;

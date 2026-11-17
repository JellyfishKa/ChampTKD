-- Human-facing DPPNN code, independent of stable internal row ids.
ALTER TABLE division ADD COLUMN code TEXT
    CHECK (code IS NULL OR (
        length(code) = 5 AND code GLOB '[1-9][0-9][0-9][0-9][0-9]'
        AND substr(code, 2, 2) != '00' AND substr(code, 4, 2) != '00'
    ));
CREATE UNIQUE INDEX division_public_code ON division(code) WHERE code IS NOT NULL;
ALTER TABLE delegation ADD COLUMN federation TEXT NOT NULL DEFAULT '';
ALTER TABLE athlete_entry ADD COLUMN federation TEXT NOT NULL DEFAULT '';
ALTER TABLE team ADD COLUMN federation TEXT NOT NULL DEFAULT '';

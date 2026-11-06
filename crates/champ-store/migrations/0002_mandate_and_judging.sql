-- Schema v2: mandate commission, corrections, protests, disqualifications, judging, LDJ files.
-- Journals outlive what they talk about: their `entry_id`, `protest.division_id` and
-- `disqualification.origin_division_id` are plain integers without a key, and so is the `entry_id`
-- of a medical admission. A weigh-in belongs to its division and goes with it; it refuses the
-- removal of its entry.
-- `judge_discipline_role` and `brigade_member` have no order column: rows come back in rowid order,
-- which is the order they were written in.

CREATE TABLE weigh_in (
    id INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL REFERENCES athlete_entry (id),
    division_id INTEGER NOT NULL REFERENCES division (id) ON DELETE CASCADE,
    removed INTEGER NOT NULL
);
CREATE INDEX weigh_in_entry ON weigh_in (entry_id);
CREATE INDEX weigh_in_division ON weigh_in (division_id);

CREATE TABLE weigh_in_attempt (
    weigh_in_id INTEGER NOT NULL REFERENCES weigh_in (id) ON DELETE CASCADE,
    "no" INTEGER NOT NULL,
    "at" TEXT NOT NULL,
    weight_g INTEGER NOT NULL,
    PRIMARY KEY (weigh_in_id, "no")
);

CREATE TABLE medical_admission (
    id INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL,
    doc_type TEXT NOT NULL,
    issue_date TEXT NOT NULL,
    term_months INTEGER,
    note TEXT NOT NULL
);

CREATE TABLE entry_correction (
    id INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL,
    "at" TEXT NOT NULL,
    source TEXT NOT NULL,
    paid INTEGER NOT NULL,
    requested_by TEXT NOT NULL,
    note TEXT NOT NULL,
    impact_json TEXT NOT NULL
);

CREATE TABLE entry_correction_change (
    correction_id INTEGER NOT NULL REFERENCES entry_correction (id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    field TEXT NOT NULL,
    before_value TEXT NOT NULL,
    after_value TEXT NOT NULL,
    PRIMARY KEY (correction_id, seq)
);

-- `bout_key` is "round:pair" or "third", NULL for a scored event.
CREATE TABLE protest (
    id INTEGER PRIMARY KEY,
    division_id INTEGER NOT NULL,
    bout_key TEXT,
    match_ended_at TEXT,
    filed_at TEXT NOT NULL,
    region_or_club TEXT NOT NULL,
    coach_name TEXT NOT NULL,
    category_number TEXT NOT NULL,
    discipline_text TEXT NOT NULL,
    dojang TEXT NOT NULL,
    chair_name TEXT NOT NULL,
    content TEXT NOT NULL,
    coach_signed INTEGER NOT NULL,
    fee_paid INTEGER NOT NULL,
    ruling_json TEXT
);

CREATE TABLE protest_athlete (
    protest_id INTEGER NOT NULL REFERENCES protest (id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    full_name TEXT NOT NULL,
    region_or_club TEXT NOT NULL,
    PRIMARY KEY (protest_id, seq)
);

-- The two origin columns are both set or both NULL.
CREATE TABLE disqualification (
    id INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL,
    reason TEXT NOT NULL,
    scope TEXT NOT NULL,
    origin_division_id INTEGER,
    origin_bout_key TEXT,
    "at" TEXT,
    note TEXT NOT NULL
);

-- `category` is a fixed name, or "other:" followed by the text as given.
CREATE TABLE judge (
    id INTEGER PRIMARY KEY,
    full_name TEXT NOT NULL,
    category TEXT,
    category_expires TEXT,
    region TEXT NOT NULL,
    club TEXT NOT NULL,
    qual INTEGER,
    assessment TEXT
);

CREATE TABLE judge_discipline_role (
    judge_id INTEGER NOT NULL REFERENCES judge (id) ON DELETE CASCADE,
    discipline TEXT NOT NULL,
    role TEXT NOT NULL,
    PRIMARY KEY (judge_id, discipline)
);

CREATE TABLE brigade (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    mat_id INTEGER REFERENCES mat (id) ON DELETE SET NULL,
    discipline TEXT NOT NULL
);
CREATE INDEX brigade_mat ON brigade (mat_id);

CREATE TABLE brigade_member (
    brigade_id INTEGER NOT NULL REFERENCES brigade (id) ON DELETE CASCADE,
    judge_id INTEGER NOT NULL REFERENCES judge (id),
    role TEXT NOT NULL,
    seat INTEGER NOT NULL,
    PRIMARY KEY (brigade_id, judge_id)
);
CREATE INDEX brigade_member_judge ON brigade_member (judge_id);

CREATE TABLE ldj_file (
    id INTEGER PRIMARY KEY,
    source_name TEXT NOT NULL,
    region TEXT NOT NULL
);

-- Raw cell text as read from the file.
CREATE TABLE ldj_row (
    file_id INTEGER NOT NULL REFERENCES ldj_file (id) ON DELETE CASCADE,
    row_no INTEGER NOT NULL,
    document TEXT NOT NULL,
    full_name TEXT NOT NULL,
    sex TEXT NOT NULL,
    birth_date TEXT NOT NULL,
    sport_qual TEXT NOT NULL,
    tech_qual TEXT NOT NULL,
    weight TEXT NOT NULL,
    disciplines_json TEXT NOT NULL,
    department TEXT NOT NULL,
    club TEXT NOT NULL,
    coach TEXT NOT NULL,
    PRIMARY KEY (file_id, row_no)
);

-- Schema v1. Enums are lowercase snake-case text, dates and timestamps ISO text.
-- `pos` keeps the order of a list inside its aggregate; `seq` is the aggregate's own value.
-- `has_*` tells an absent range from a range open on both sides, which are both NULL NULL.
-- Foreign keys without an action refuse the delete; they are checked at commit.

CREATE TABLE tournament (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    name TEXT NOT NULL,
    place TEXT NOT NULL,
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    status TEXT NOT NULL,
    age_rule TEXT NOT NULL,
    scheme_id INTEGER NOT NULL,
    separation TEXT NOT NULL,
    draw_mode TEXT NOT NULL,
    standings_order TEXT NOT NULL,
    standings_level TEXT NOT NULL,
    medal_min_entrants INTEGER NOT NULL,
    count_festival_medals INTEGER NOT NULL,
    team_absent_penalty INTEGER NOT NULL,
    weigh_in_tolerance_g INTEGER NOT NULL,
    weight_transfer TEXT NOT NULL,
    fl_remark_deduction TEXT NOT NULL,
    tied_third TEXT NOT NULL,
    power_format_json TEXT NOT NULL
);

CREATE TABLE tournament_power_event (
    discipline TEXT PRIMARY KEY,
    pos INTEGER NOT NULL
);

CREATE TABLE standings_points (
    place INTEGER PRIMARY KEY,
    points INTEGER NOT NULL,
    pos INTEGER NOT NULL
);

CREATE TABLE category_scheme (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL
);

CREATE TABLE age_group (
    id INTEGER PRIMARY KEY,
    scheme_id INTEGER NOT NULL REFERENCES category_scheme (id) ON DELETE CASCADE,
    mode TEXT NOT NULL,
    name TEXT NOT NULL,
    sex TEXT NOT NULL,
    age_from INTEGER NOT NULL,
    age_to INTEGER,
    round_seconds INTEGER,
    break_seconds INTEGER,
    rounds INTEGER,
    tie_break TEXT,
    seq INTEGER NOT NULL,
    pos INTEGER NOT NULL
);
CREATE INDEX age_group_scheme ON age_group (scheme_id);

CREATE TABLE category (
    id INTEGER PRIMARY KEY,
    age_group_id INTEGER NOT NULL REFERENCES age_group (id) ON DELETE CASCADE,
    discipline TEXT NOT NULL,
    qual_from INTEGER,
    qual_to INTEGER,
    has_weight INTEGER NOT NULL,
    weight_over_g INTEGER,
    weight_upto_g INTEGER,
    reporting TEXT NOT NULL,
    tuls_per_meeting TEXT NOT NULL,
    tul_format TEXT NOT NULL,
    scored_format_json TEXT,
    power_event INTEGER,
    seq INTEGER NOT NULL,
    pos INTEGER NOT NULL
);
CREATE INDEX category_age_group ON category (age_group_id);

CREATE TABLE mat (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    seq INTEGER NOT NULL
);

CREATE TABLE delegation (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    district TEXT NOT NULL,
    region TEXT NOT NULL,
    department TEXT NOT NULL,
    club TEXT NOT NULL,
    city TEXT NOT NULL,
    coach TEXT NOT NULL,
    pos INTEGER NOT NULL
);

CREATE TABLE athlete_entry (
    id INTEGER PRIMARY KEY,
    delegation_id INTEGER NOT NULL REFERENCES delegation (id),
    full_name TEXT NOT NULL,
    sex TEXT NOT NULL,
    birth_date TEXT,
    sport_rank TEXT,
    tech_qual INTEGER,
    tul_qual INTEGER,
    weight_g INTEGER,
    weight_text TEXT NOT NULL,
    district TEXT NOT NULL,
    region TEXT NOT NULL,
    department TEXT NOT NULL,
    club TEXT NOT NULL,
    city TEXT NOT NULL,
    coach TEXT NOT NULL,
    is_judge INTEGER NOT NULL,
    document_kind TEXT,
    document_number TEXT,
    source_file_id INTEGER,
    pos INTEGER NOT NULL
);
CREATE INDEX athlete_entry_delegation ON athlete_entry (delegation_id);

CREATE TABLE entry_discipline (
    entry_id INTEGER NOT NULL REFERENCES athlete_entry (id) ON DELETE CASCADE,
    discipline TEXT NOT NULL,
    PRIMARY KEY (entry_id, discipline)
);

CREATE TABLE team (
    id INTEGER PRIMARY KEY,
    delegation_id INTEGER NOT NULL REFERENCES delegation (id),
    mode TEXT NOT NULL,
    name TEXT NOT NULL,
    sex TEXT,
    age_from INTEGER,
    age_to INTEGER,
    has_qual INTEGER NOT NULL,
    qual_from INTEGER,
    qual_to INTEGER,
    district TEXT NOT NULL,
    region TEXT NOT NULL,
    department TEXT NOT NULL,
    club TEXT NOT NULL,
    city TEXT NOT NULL,
    coach TEXT NOT NULL,
    pos INTEGER NOT NULL
);
CREATE INDEX team_delegation ON team (delegation_id);

CREATE TABLE team_discipline (
    team_id INTEGER NOT NULL REFERENCES team (id) ON DELETE CASCADE,
    discipline TEXT NOT NULL,
    PRIMARY KEY (team_id, discipline)
);

CREATE TABLE team_member (
    team_id INTEGER NOT NULL REFERENCES team (id) ON DELETE CASCADE,
    entry_id INTEGER NOT NULL REFERENCES athlete_entry (id),
    is_captain INTEGER NOT NULL,
    is_reserve INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    PRIMARY KEY (team_id, seq)
);
CREATE INDEX team_member_entry ON team_member (entry_id);

CREATE TABLE division (
    id INTEGER PRIMARY KEY,
    mat_id INTEGER REFERENCES mat (id) ON DELETE SET NULL,
    name TEXT,
    source_category_id INTEGER,
    mode TEXT NOT NULL,
    discipline TEXT NOT NULL,
    sex TEXT,
    age_from INTEGER,
    age_to INTEGER,
    has_qual INTEGER NOT NULL,
    qual_from INTEGER,
    qual_to INTEGER,
    has_weight INTEGER NOT NULL,
    weight_over_g INTEGER,
    weight_upto_g INTEGER,
    round_seconds INTEGER,
    break_seconds INTEGER,
    rounds INTEGER,
    tie_break TEXT,
    format TEXT NOT NULL,
    reporting TEXT NOT NULL,
    tuls_per_meeting TEXT NOT NULL,
    tul_format TEXT NOT NULL,
    scored_format_json TEXT,
    third_place_match INTEGER NOT NULL,
    seq INTEGER NOT NULL
);
CREATE INDEX division_mat ON division (mat_id);

CREATE TABLE division_entry (
    id INTEGER PRIMARY KEY,
    division_id INTEGER NOT NULL REFERENCES division (id) ON DELETE CASCADE,
    participant_kind TEXT NOT NULL,
    participant_id INTEGER NOT NULL,
    draw_number INTEGER,
    pos INTEGER NOT NULL
);
CREATE INDEX division_entry_division ON division_entry (division_id);

CREATE TABLE bracket (
    division_id INTEGER PRIMARY KEY REFERENCES division (id) ON DELETE CASCADE,
    depth INTEGER NOT NULL,
    third_place INTEGER NOT NULL,
    festival_json TEXT
);

-- Round -1, positions 0 and 1, are the third-place slots. An untouched slot has no row.
CREATE TABLE bracket_slot (
    division_id INTEGER NOT NULL REFERENCES bracket (division_id) ON DELETE CASCADE,
    round INTEGER NOT NULL,
    position INTEGER NOT NULL,
    division_entry_id INTEGER,
    outcome TEXT NOT NULL,
    withdraw_method TEXT,
    PRIMARY KEY (division_id, round, position)
);

CREATE TABLE bracket_tul_change (
    division_id INTEGER NOT NULL REFERENCES bracket (division_id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    scope_json TEXT NOT NULL,
    count TEXT NOT NULL,
    "at" TEXT NOT NULL,
    by_name TEXT NOT NULL,
    note TEXT NOT NULL,
    PRIMARY KEY (division_id, seq)
);

-- "key" is "round:pair" or "third".
CREATE TABLE bout (
    division_id INTEGER NOT NULL REFERENCES bracket (division_id) ON DELETE CASCADE,
    "key" TEXT NOT NULL,
    number INTEGER NOT NULL,
    winner TEXT,
    tuls_required TEXT,
    planned_tuls_json TEXT NOT NULL,
    PRIMARY KEY (division_id, "key")
);

CREATE TABLE bout_attempt (
    division_id INTEGER NOT NULL,
    bout_key TEXT NOT NULL,
    seq INTEGER NOT NULL,
    scores_json TEXT NOT NULL,
    outcome_kind TEXT NOT NULL,
    outcome_side TEXT,
    outcome_method TEXT,
    duration_seconds INTEGER,
    PRIMARY KEY (division_id, bout_key, seq),
    FOREIGN KEY (division_id, bout_key) REFERENCES bout (division_id, "key") ON DELETE CASCADE
);

CREATE TABLE team_match (
    division_id INTEGER NOT NULL,
    bout_key TEXT NOT NULL,
    coin_winner TEXT,
    first_out TEXT,
    red_absent INTEGER NOT NULL,
    blue_absent INTEGER NOT NULL,
    absent_penalty INTEGER NOT NULL,
    PRIMARY KEY (division_id, bout_key),
    FOREIGN KEY (division_id, bout_key) REFERENCES bout (division_id, "key") ON DELETE CASCADE
);

CREATE TABLE team_bout (
    division_id INTEGER NOT NULL,
    bout_key TEXT NOT NULL,
    seq INTEGER NOT NULL,
    red_fighter INTEGER,
    blue_fighter INTEGER,
    result_json TEXT NOT NULL,
    PRIMARY KEY (division_id, bout_key, seq),
    FOREIGN KEY (division_id, bout_key)
        REFERENCES team_match (division_id, bout_key) ON DELETE CASCADE
);

CREATE TABLE team_extra_bout (
    division_id INTEGER NOT NULL,
    bout_key TEXT NOT NULL,
    seq INTEGER NOT NULL,
    red_fighter INTEGER NOT NULL,
    blue_fighter INTEGER NOT NULL,
    result_json TEXT NOT NULL,
    PRIMARY KEY (division_id, bout_key, seq),
    FOREIGN KEY (division_id, bout_key)
        REFERENCES team_match (division_id, bout_key) ON DELETE CASCADE
);

CREATE TABLE bout_reverted (
    division_id INTEGER NOT NULL,
    bout_key TEXT NOT NULL,
    seq INTEGER NOT NULL,
    cause_json TEXT NOT NULL,
    snapshot_json TEXT NOT NULL,
    PRIMARY KEY (division_id, bout_key, seq),
    FOREIGN KEY (division_id, bout_key) REFERENCES bout (division_id, "key") ON DELETE CASCADE
);

CREATE TABLE scored_list (
    division_id INTEGER PRIMARY KEY REFERENCES division (id) ON DELETE CASCADE,
    strikes INTEGER NOT NULL,
    strike_names_json TEXT NOT NULL,
    tied_third TEXT NOT NULL
);

CREATE TABLE scored_entrant (
    division_entry_id INTEGER PRIMARY KEY,
    division_id INTEGER NOT NULL REFERENCES scored_list (division_id) ON DELETE CASCADE,
    perf_order INTEGER NOT NULL,
    withdrawn INTEGER NOT NULL,
    pos INTEGER NOT NULL
);
CREATE INDEX scored_entrant_division ON scored_entrant (division_id);

CREATE TABLE scored_round (
    division_id INTEGER NOT NULL REFERENCES scored_list (division_id) ON DELETE CASCADE,
    round_no INTEGER NOT NULL,
    contested_place INTEGER,
    basis_json TEXT,
    target_boards INTEGER,
    participants_json TEXT NOT NULL,
    PRIMARY KEY (division_id, round_no)
);

CREATE TABLE scored_row (
    division_id INTEGER NOT NULL,
    round_no INTEGER NOT NULL,
    division_entry_id INTEGER NOT NULL,
    place_before INTEGER,
    pos INTEGER NOT NULL,
    PRIMARY KEY (division_id, round_no, division_entry_id),
    FOREIGN KEY (division_id, round_no)
        REFERENCES scored_round (division_id, round_no) ON DELETE CASCADE
);

CREATE TABLE scored_strike (
    division_id INTEGER NOT NULL,
    round_no INTEGER NOT NULL,
    division_entry_id INTEGER NOT NULL,
    strike_no INTEGER NOT NULL,
    kind TEXT NOT NULL,
    points INTEGER,
    PRIMARY KEY (division_id, round_no, division_entry_id, strike_no),
    FOREIGN KEY (division_id, round_no, division_entry_id)
        REFERENCES scored_row (division_id, round_no, division_entry_id) ON DELETE CASCADE
);

-- Written by stage 4 after `assign`.
CREATE TABLE unassigned (
    participant_kind TEXT NOT NULL,
    participant_id INTEGER NOT NULL,
    mode TEXT NOT NULL,
    discipline TEXT NOT NULL,
    reason_json TEXT NOT NULL
);

-- Participants several categories fit, placed in the narrowest; the secretary checks this list.
-- Replaced whole on each save, rows come back in rowid order. Its ids carry no key: the list can
-- outlive what it names.
CREATE TABLE auto_placement (
    participant_kind TEXT NOT NULL,
    participant_id INTEGER NOT NULL,
    mode TEXT NOT NULL,
    discipline TEXT NOT NULL,
    chosen_category_id INTEGER NOT NULL,
    candidates_json TEXT NOT NULL
);

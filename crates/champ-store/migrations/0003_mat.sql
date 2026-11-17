-- Schema v3: the mat's outbox of results and the bout it has on the board.
-- The outbox outlives what it talks about: `division_id` is a plain integer without a key, and a
-- row is never changed. `journal` is the file name of the bout journal a row came from. `bout` is `round:pair` or `third`. The mat state is a single row.

CREATE TABLE mat_outbox (
    pos INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    "at" INTEGER NOT NULL,
    division_id INTEGER NOT NULL,
    bout TEXT NOT NULL,
    attempt_seq INTEGER NOT NULL,
    journal TEXT NOT NULL,
    payload_json TEXT NOT NULL
);

CREATE TABLE mat_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    division_id INTEGER NOT NULL,
    bout TEXT NOT NULL,
    journal_path TEXT NOT NULL,
    on_board INTEGER NOT NULL
);

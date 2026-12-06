-- Tables of the prono database. Idempotent; run inside `db_prono`.

-- Everything is utf8mb4: answers, names and surveys contain emoji, which the
-- 3-byte `utf8` (`utf8mb3`) of older databases cannot store.
ALTER DATABASE CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS Users (
    user_id BIGINT AUTO_INCREMENT PRIMARY KEY,
    user_name TEXT NOT NULL,
    email TEXT,
    -- `NULL` after `prono-cli users reset-device`: the next device the user submits from becomes theirs.
    device_id VARCHAR(255) NULL UNIQUE,
    INDEX idx_user_name (user_name(255))
);
-- Databases created before the device could be reset have it `NOT NULL`; keeps its `UNIQUE` key.
ALTER TABLE Users MODIFY device_id VARCHAR(255) NULL;

-- One answer per user and question; the unique key also serves lookups by user.
CREATE TABLE IF NOT EXISTS AnswerResponse (
    user_id BIGINT NOT NULL,
    -- A UUID, stored as its 16 bytes (`sqlx` does this for `uuid::Uuid`).
    question_id BINARY(16) NOT NULL,
    answer TEXT NOT NULL,
    FOREIGN KEY (user_id) REFERENCES Users(user_id) ON DELETE CASCADE,
    INDEX idx_question (question_id),
    UNIQUE KEY uq_user_question (user_id, question_id)
);

-- The surveys: their JSON definitions, see `api/src/definition.rs`. Uploaded
-- with `prono-cli surveys upload`; there are no surveys until one is.
CREATE TABLE IF NOT EXISTS Survey (
    survey_id BIGINT UNSIGNED PRIMARY KEY,
    definition MEDIUMTEXT NOT NULL
);

-- The pass phrase of a survey: the only way to see and answer it, several
-- surveys may share one. Set with `prono-cli surveys pass-phrase`; the survey
-- stays closed until it is set.
CREATE TABLE IF NOT EXISTS SurveyPassPhrase (
    survey_id BIGINT UNSIGNED PRIMARY KEY,
    pass_phrase VARCHAR(255) NOT NULL
);

-- The name list of a survey with `"name_list": true`: besides the pass phrase,
-- only these participants may answer it. Set with `prono-cli surveys names`.
-- `pass_phrase` is the name's own, generated when it is put on the list: a
-- survey with `"personal_pass_phrases": true` is opened with it instead of
-- the survey's shared one. `email`, if known, is where an invitation goes.
CREATE TABLE IF NOT EXISTS SurveyAllowedUser (
    survey_id BIGINT UNSIGNED NOT NULL,
    first_name VARCHAR(255) NOT NULL,
    last_name VARCHAR(255) NOT NULL,
    pass_phrase VARCHAR(255),
    email VARCHAR(255),
    -- When the last invitation was sent (UTC).
    invited_at DATETIME,
    PRIMARY KEY (survey_id, first_name, last_name),
    INDEX idx_pass_phrase (pass_phrase)
);

-- Columns added since: existing tables get them here.
ALTER TABLE SurveyAllowedUser ADD COLUMN IF NOT EXISTS pass_phrase VARCHAR(255);
CREATE INDEX IF NOT EXISTS idx_pass_phrase ON SurveyAllowedUser (pass_phrase);
ALTER TABLE SurveyAllowedUser ADD COLUMN IF NOT EXISTS email VARCHAR(255);
ALTER TABLE SurveyAllowedUser ADD COLUMN IF NOT EXISTS invited_at DATETIME;

-- Existing tables keep the character set they were created with: convert them.
ALTER TABLE Users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci;
ALTER TABLE AnswerResponse CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci;
ALTER TABLE Survey CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci;
ALTER TABLE SurveyAllowedUser CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci;
ALTER TABLE SurveyPassPhrase CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci;

-- Surveys used to have an `"access"` key (a pass phrase or a name list). Every
-- survey has a pass phrase now and the key is no longer valid in a definition:
-- strip it from the stored ones. Run this before (or while) deploying the
-- backend that no longer reads it. The name lists (table `SurveyAllowedUser`)
-- are used again, by the surveys that say `"name_list": true`: re-upload those
-- surveys with that key. Surveys that had a name list have no pass phrase: set
-- one with `prono-cli surveys pass-phrase`.
UPDATE Survey SET definition = JSON_REMOVE(definition, '$.access')
    WHERE JSON_CONTAINS_PATH(definition, 'one', '$.access');

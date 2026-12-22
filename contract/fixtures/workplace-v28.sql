-- A synthetic Wobble database at schema version 28, the last version before the sync tables.
-- Written by the request handlers of commit d7eaada and dumped as text. The upgrade tests load
-- it, so it must stay exactly as that version wrote it. Only the generated ids are renamed.
BEGIN TRANSACTION;
CREATE TABLE agitations (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  text TEXT NOT NULL COLLATE NOCASE,
  UNIQUE (worksite_id, text)
);
INSERT INTO "agitations" VALUES('agitation-scheduling','worksite-fixture','Scheduling');
CREATE TABLE app_settings (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL
);
INSERT INTO "app_settings" VALUES('theme','system');
INSERT INTO "app_settings" VALUES('density','standard');
INSERT INTO "app_settings" VALUES('abbreviationListsRevision::worksite-fixture','sf05-fixture-1');
CREATE TABLE languages (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  name TEXT NOT NULL COLLATE NOCASE,
  UNIQUE (worksite_id, name)
);
INSERT INTO "languages" VALUES('language-spanish','worksite-fixture','Spanish');
CREATE TABLE saved_views (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  name TEXT NOT NULL COLLATE NOCASE,
  kind TEXT NOT NULL CHECK (kind IN ('workers', 'mapping')),
  snapshot TEXT NOT NULL CHECK (json_valid(snapshot)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (worksite_id, name)
);
INSERT INTO "saved_views" VALUES('view-by-name','worksite-fixture','By name','workers','{"version":1,"kind":"workers","workers":{"filters":{"population":{"answers":{},"exactAnswers":{},"missing":[]},"agitations":[],"languages":[],"assessments":[]},"sort":[{"column":"name","descending":true}],"hiddenColumns":["email"],"order":[]}}','2026-12-22T01:06:03.216Z','2026-12-22T01:06:03.216Z');
CREATE TABLE schema_migrations (
  version INTEGER PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
INSERT INTO "schema_migrations" VALUES(28,'current-schema-bootstrap','2026-12-22 01:06:03');
CREATE TABLE worker_agitations (
  worker_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  agitation_id TEXT NOT NULL REFERENCES agitations(id) ON DELETE CASCADE,
  PRIMARY KEY (worker_id, agitation_id)
);
INSERT INTO "worker_agitations" VALUES('worker-max','agitation-scheduling');
INSERT INTO "worker_agitations" VALUES('worker-rosalind','agitation-scheduling');
CREATE TABLE worker_attribute_values (
  worker_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  attribute_id TEXT NOT NULL REFERENCES worker_attributes(id) ON DELETE CASCADE,
  value TEXT NOT NULL CHECK (json_valid(value)),
  PRIMARY KEY (worker_id, attribute_id)
);
INSERT INTO "worker_attribute_values" VALUES('worker-max','dept','"floor"');
INSERT INTO "worker_attribute_values" VALUES('worker-max','shift','["days","nights"]');
INSERT INTO "worker_attribute_values" VALUES('worker-rosalind','dept','"floor"');
INSERT INTO "worker_attribute_values" VALUES('worker-rosalind','shift','["days","nights"]');
CREATE TABLE worker_attributes (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  name TEXT NOT NULL COLLATE NOCASE,
  kind TEXT NOT NULL CHECK (kind IN ('category', 'tag')),
  options TEXT NOT NULL CHECK (json_valid(options)),
  position INTEGER NOT NULL,
  UNIQUE (worksite_id, name)
);
INSERT INTO "worker_attributes" VALUES('dept','worksite-fixture','Department','category','[{"abbreviation":"Sales","abbreviationOrigin":"generated","id":"sales","mode":"multi","value":"Sales"},{"abbreviation":"Sales Flo…","abbreviationOrigin":"generated","id":"floor","parentId":"sales","value":"Sales Floor"},{"abbreviation":"Kitchen","abbreviationOrigin":"generated","id":"kitchen","value":"Kitchen"}]',0);
INSERT INTO "worker_attributes" VALUES('shift','worksite-fixture','Shifts','tag','[{"abbreviation":"Days","abbreviationOrigin":"generated","id":"days","value":"Days"},{"abbreviation":"NT","abbreviationOrigin":"edited","id":"nights","value":"Nights"}]',1);
CREATE TABLE worker_drafts (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  worker_id TEXT NOT NULL,
  payload TEXT NOT NULL CHECK (json_valid(payload)),
  updated_at TEXT NOT NULL,
  PRIMARY KEY (worksite_id, worker_id)
);
INSERT INTO "worker_drafts" VALUES('worksite-fixture','worker-rosalind','{"update":{"name":"Rosalind Franklin","email":"rosalind@example.test","phone":"","assessment":"Leader","attributes":{"dept":"floor","shift":["days","nights"]},"agitations":["agitation-scheduling"],"languages":["language-spanish"],"relationships":["worker-max"],"notes":[{"id":"note-1","text":"Prefers mornings","timestamp":"2026-10-01T12:00:00.000Z"}]},"pendingNote":{"text":"half a note"},"base":{"name":"Rosalind Franklin","email":"","phone":"","assessment":"Leader","attributes":{"dept":"floor","shift":["days","nights"]},"agitations":["agitation-scheduling"],"languages":["language-spanish"],"relationships":["worker-max"],"notes":[{"id":"note-1","text":"Prefers mornings","timestamp":"2026-10-01T12:00:00.000Z"}]}}','2026-12-22T01:06:03.215Z');
CREATE TABLE worker_languages (
  worker_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  language_id TEXT NOT NULL REFERENCES languages(id) ON DELETE CASCADE,
  PRIMARY KEY (worker_id, language_id)
);
INSERT INTO "worker_languages" VALUES('worker-max','language-spanish');
INSERT INTO "worker_languages" VALUES('worker-rosalind','language-spanish');
CREATE TABLE worker_relationships (
  worker_a_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  worker_b_id TEXT NOT NULL REFERENCES workers(id) ON DELETE CASCADE,
  CHECK (worker_a_id <> worker_b_id),
  PRIMARY KEY (worker_a_id, worker_b_id)
);
INSERT INTO "worker_relationships" VALUES('worker-max','worker-rosalind');
CREATE TABLE workers (
  id TEXT PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  email TEXT NOT NULL,
  phone TEXT NOT NULL,
  assessment TEXT NOT NULL,
  notes TEXT NOT NULL CHECK (json_valid(notes))
);
INSERT INTO "workers" VALUES('worker-max','worksite-fixture','Max Planck','max@example.test','','Leader','[]');
INSERT INTO "workers" VALUES('worker-rosalind','worksite-fixture','Rosalind Franklin','','','Leader','[{"id":"note-1","text":"Prefers mornings","timestamp":"2026-10-01T12:00:00.000Z"}]');
CREATE TABLE worksites (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  committee_goal INTEGER NOT NULL DEFAULT 5
);
INSERT INTO "worksites" VALUES('worksite-fixture','Upgrade Fixture',5);
CREATE INDEX idx_workers_worksite_id ON workers(worksite_id);
CREATE INDEX idx_worker_relationships_worker_b_id ON worker_relationships(worker_b_id, worker_a_id);
CREATE TRIGGER worker_relationships_same_worksite
BEFORE INSERT ON worker_relationships
WHEN (SELECT worksite_id FROM workers WHERE id = NEW.worker_a_id)
  <> (SELECT worksite_id FROM workers WHERE id = NEW.worker_b_id)
BEGIN
  SELECT RAISE(ABORT, 'Relationships must connect workers in the same worksite.');
END;
CREATE TRIGGER worker_drafts_cascade_worker
AFTER DELETE ON workers
BEGIN
  DELETE FROM worker_drafts WHERE worker_id = OLD.id;
END;
COMMIT;

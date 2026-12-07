-- 0001: 초기 스키마. 컬럼 이름은 설계 문서와 일치해야 합니다.
CREATE TABLE folders (
  id INTEGER PRIMARY KEY,
  path TEXT NOT NULL UNIQUE COLLATE NOCASE,  -- Windows 경로는 대소문자 무시
  enabled INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE shots (
  id INTEGER PRIMARY KEY,
  folder_id INTEGER REFERENCES folders(id),
  path TEXT NOT NULL UNIQUE COLLATE NOCASE,  -- Windows 경로는 대소문자 무시
  source TEXT NOT NULL,            -- 'file' | 'clipboard'
  created_at INTEGER NOT NULL,     -- unix ms
  width INTEGER, height INTEGER,
  bytes INTEGER,
  hash BLOB,                       -- blake3
  format TEXT,                     -- 'png' | 'webp' | 'jpg'
  thumb_path TEXT,
  ocr_status INTEGER DEFAULT 0,    -- 0 pending / 1 done / 2 failed / 3 skipped
  ocr_text TEXT,
  used_at INTEGER
);

CREATE INDEX idx_shots_created ON shots(created_at DESC);

CREATE VIRTUAL TABLE shots_fts USING fts5(
  ocr_text, content='shots', content_rowid='id', tokenize='trigram'
);

-- 외부 콘텐츠 FTS 동기화 트리거. 'delete' 명령에는 인덱싱했던 값과 같은 값을 넘겨야 합니다.
CREATE TRIGGER shots_fts_ai AFTER INSERT ON shots BEGIN
  INSERT INTO shots_fts(rowid, ocr_text) VALUES (new.id, new.ocr_text);
END;

CREATE TRIGGER shots_fts_ad AFTER DELETE ON shots BEGIN
  INSERT INTO shots_fts(shots_fts, rowid, ocr_text) VALUES ('delete', old.id, old.ocr_text);
END;

CREATE TRIGGER shots_fts_au AFTER UPDATE OF ocr_text ON shots BEGIN
  INSERT INTO shots_fts(shots_fts, rowid, ocr_text) VALUES ('delete', old.id, old.ocr_text);
  INSERT INTO shots_fts(rowid, ocr_text) VALUES (new.id, new.ocr_text);
END;

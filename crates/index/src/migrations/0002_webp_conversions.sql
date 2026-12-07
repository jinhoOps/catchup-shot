-- 0002: WebP 변환 기록(M5). 변환 한 번 시도할 때마다 한 행입니다.
--
-- 크래시 복구용 저널이기도 합니다. 'converting'/'committed'로 남은 행은 앱이 다음에 켜질 때 마무리합니다.
-- 행이 지워져도(감시 폴더에서 뺌 등) 복구할 수 있도록 shots에 외래 키를 걸지 않습니다.
CREATE TABLE webp_conversions (
  id INTEGER PRIMARY KEY,
  shot_id INTEGER NOT NULL,
  source_path TEXT NOT NULL COLLATE NOCASE,  -- 원본 PNG 절대 경로
  target_path TEXT NOT NULL COLLATE NOCASE,  -- 만들 .webp 절대 경로
  source_hash BLOB,                -- 시도할 때의 shots.hash (blake3). 바뀌면 다시 시도합니다.
  stage TEXT NOT NULL,             -- 'converting' | 'committed' | 'done' | 'failed' | 'skipped'
  reason TEXT,                     -- failed/skipped 이유
  before_bytes INTEGER,            -- 원본 크기
  after_bytes INTEGER,             -- WebP 크기
  retry_at INTEGER,                -- failed/skipped: 이 시각(unix ms) 뒤에 다시 시도. NULL이면 파일이 바뀔 때까지 안 함
  started_at INTEGER NOT NULL,     -- unix ms
  updated_at INTEGER NOT NULL      -- unix ms
);

CREATE INDEX idx_webp_conversions_shot ON webp_conversions(shot_id);
CREATE INDEX idx_webp_conversions_stage ON webp_conversions(stage);

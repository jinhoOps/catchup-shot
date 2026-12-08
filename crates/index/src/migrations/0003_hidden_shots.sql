-- 0003: 목록에서 숨기기(DESIGN.md §7). 원본 파일은 지우지 않고 목록·검색에서만 감춥니다.
ALTER TABLE shots ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;

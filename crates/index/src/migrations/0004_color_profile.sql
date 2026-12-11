-- 0004: 색 프로필 표시. PNG에 WebP로 옮기면 잃는 색 정보(ICC 프로필, HDR 등)가 있는지.
-- NULL은 아직 확인하지 않음(이전 버전이 색인한 행). 앱이 시작할 때 백필하며 채웁니다.
ALTER TABLE shots ADD COLUMN color_profile INTEGER;

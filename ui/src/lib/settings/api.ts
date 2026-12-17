// 설정 창에서만 쓰는 IPC. 공용 커맨드는 ../api.ts에 있습니다.
import { invoke } from "@tauri-apps/api/core";
import type {
  OcrLanguage,
  OcrStats,
  OrganizeResult,
  OrganizeStats,
  SystemChecks,
  SystemSettingsPage,
  UpdateInfo,
  WebpBatchResult,
} from "../types";

/** 앱 버전(Cargo 패키지 버전). 설정 창 맨 아래와 업데이트 줄에 표시합니다. */
export const appVersion = () => invoke<string>("get_app_version");

/** 서버에 새 버전이 있는지 확인합니다. 없으면 null. */
export const checkUpdate = () => invoke<UpdateInfo | null>("check_update");

/** 이미 찾아 둔 새 버전(시작할 때 자동 확인한 결과). 네트워크를 쓰지 않습니다. */
export const getPendingUpdate = () => invoke<UpdateInfo | null>("get_pending_update");

/** 새 버전을 내려받아 설치합니다. 성공하면 설치 프로그램이 뜨고 앱이 끝나 돌아오지 않습니다. */
export const installUpdate = () => invoke<null>("install_update");

/** 고급 섹션에 표시할 OCR 언어 팩 설치 여부. */
export const getOcrLanguages = () => invoke<OcrLanguage[]>("get_ocr_languages");

/** 부족한 OCR 언어 팩을 설치합니다(UAC 취소 시 오류 없이 돌아옵니다). */
export const installOcrLanguage = (tag: string) => invoke<void>("install_ocr_language", { tag });

/** 설치된 OCR 언어 팩을 삭제합니다(주 언어·마지막 남은 언어 제외, UAC 취소 시 오류 없이 돌아옵니다). */
export const removeOcrLanguage = (tag: string) => invoke<void>("remove_ocr_language", { tag });

/** 설정 창 검색 탭에 표시할 OCR 색인 통계를 가져옵니다. */
export const getOcrStats = () => invoke<OcrStats>("get_ocr_stats");

/** 폴더 루트에 정리되지 않고 남은 스크린샷 수를 가져옵니다. */
export const getOrganizeStats = () => invoke<OrganizeStats>("get_organize_stats");

/** 폴더 맨 위에 있는 기존 스크린샷을 날짜 형식 하위 폴더로 정리합니다. */
export const organizeExistingShots = () => invoke<OrganizeResult>("organize_existing_shots");

/** 이미 있는 PNG를 지금 한꺼번에 무손실 WebP로 바꿉니다. */
export const convertExistingWebp = () => invoke<WebpBatchResult>("convert_existing_webp");

/** Windows 시스템 옵션(PrtSc 캡처 도구, 알림)을 읽기 전용으로 점검합니다. */
export const getSystemChecks = () => invoke<SystemChecks>("get_system_checks");

/** Windows 설정 앱의 해당 화면을 엽니다(허용 목록의 주소만). */
export const openSystemSettings = (page: SystemSettingsPage) => invoke<void>("open_system_settings", { page });

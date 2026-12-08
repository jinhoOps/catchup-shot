// 설정 창에서만 쓰는 IPC. 공용 커맨드는 ../api.ts에 있습니다.
import { invoke } from "@tauri-apps/api/core";
import type { OcrLanguage, UpdateInfo } from "../types";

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

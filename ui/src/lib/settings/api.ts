// 설정 창에서만 쓰는 IPC. 공용 커맨드는 ../api.ts에 있습니다.
import { invoke } from "@tauri-apps/api/core";

/** 앱 버전(Cargo 패키지 버전). 설정 창 맨 아래에 표시합니다. */
export const appVersion = () => invoke<string>("app_version");

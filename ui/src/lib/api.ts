import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { Page, ShotDto } from "./types";

export const listShots = (cursor: number | null, limit: number) =>
  invoke<Page<ShotDto>>("list_shots", { cursor, limit });

export const hideGallery = () => invoke<void>("hide_gallery");

/** 썸네일 파일 경로를 asset 프로토콜 URL로 바꿉니다(scope는 썸네일 폴더로 제한됨). */
export const thumbUrl = (path: string) => convertFileSrc(path);

/** 카드를 끌기 시작할 때(버튼이 눌린 채로) 호출합니다. 놓거나 취소하면 돌아옵니다. */
export const startDrag = (id: number) => invoke<void>("start_drag", { id });

/** 원본을 PNG로 클립보드에 복사합니다. */
export const copyPng = (id: number) => invoke<void>("copy_png", { id });

/** 탐색기에서 원본 파일을 선택한 채로 폴더를 엽니다. */
export const reveal = (id: number) => invoke<void>("reveal", { id });

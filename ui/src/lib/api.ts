import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { Page, ShotDto } from "./types";

export const listShots = (cursor: number | null, limit: number) =>
  invoke<Page<ShotDto>>("list_shots", { cursor, limit });

export const hideGallery = () => invoke<void>("hide_gallery");

/** 썸네일 파일 경로를 asset 프로토콜 URL로 바꿉니다(scope는 썸네일 폴더로 제한됨). */
export const thumbUrl = (path: string) => convertFileSrc(path);

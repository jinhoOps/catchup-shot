import { boot } from "./boot";
import Popup from "./Popup.svelte";
import UpdatePopup from "./UpdatePopup.svelte";

// 업데이트 팝업(?mode=update)은 같은 페이지를 따로 뜨는 창에서 엽니다.
const update = new URLSearchParams(location.search).get("mode") === "update";

export default await boot(update ? UpdatePopup : Popup);

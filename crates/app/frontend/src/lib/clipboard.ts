import { invoke } from "@tauri-apps/api/core";

/** Write UTF-8 text to the pasteboard via the backend (WKWebView blocks navigator.clipboard on tauri://localhost). */
export function copyText(text: string): Promise<void> {
  return invoke<void>("copy_text", { text });
}

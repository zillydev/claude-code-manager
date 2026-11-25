import { invoke } from "@tauri-apps/api/core";

/** Which `agy` a terminal would start (`check_agy_binary`). */
export interface AgyBinary {
  path: string | null;
  error: string | null;
  overridden: boolean;
}

export function checkAgyBinary(overridePath: string): Promise<AgyBinary> {
  return invoke<AgyBinary>("check_agy_binary", { overridePath });
}

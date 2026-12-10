// Errors from the core. Tauri commands reject with `{ code, message }`
// (apps/desktop/src-tauri/src/commands.rs, CmdError); the browser mock throws
// the same class, so screens can react to a code the same way in both.

export class PostaError extends Error {
  /** The core's stable error kind: "invalid", "not_found", "connect", "media_host_required", ... */
  readonly code: string;
  /** The message's own code and parameters, for its translation (see i18n `coreMessage`). */
  readonly coded: { code: string; params: Record<string, unknown> } | null;
  constructor(code: string, message: string, coded: { code: string; params: Record<string, unknown> } | null = null) {
    super(message);
    this.name = "PostaError";
    this.code = code;
    this.coded = coded;
  }
}

/** The error code of anything thrown by api.ts, or null. */
export function errorCode(e: unknown): string | null {
  return e instanceof PostaError ? e.code : null;
}

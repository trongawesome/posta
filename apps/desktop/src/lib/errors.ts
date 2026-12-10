// Errors from the core. Tauri commands reject with `{ code, message }`
// (apps/desktop/src-tauri/src/commands.rs, CmdError); the browser mock throws
// the same class, so screens can react to a code the same way in both.

export class PostaError extends Error {
  /** The core's stable error kind: "invalid", "not_found", "connect", "media_host_required", ... */
  readonly code: string;
  constructor(code: string, message: string) {
    super(message);
    this.name = "PostaError";
    this.code = code;
  }
}

/** The error code of anything thrown by api.ts, or null. */
export function errorCode(e: unknown): string | null {
  return e instanceof PostaError ? e.code : null;
}

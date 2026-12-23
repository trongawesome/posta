// Settings → Assistants, the `posta` command: when to offer the line to run by
// hand. The core never writes one that would replace someone else's command.

const NOT_MADE = new Set(["command_no_password", "command_needs_admin", "command_failed"]);

/** `failure`: the message code of an add that failed. */
export const offersByHand = (failure: string | null): boolean => failure !== null && NOT_MADE.has(failure);

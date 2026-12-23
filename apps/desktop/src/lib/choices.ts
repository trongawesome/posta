// Lists of choices that come from the account (SettingField.optionsTool), such
// as Pinterest's boards. The setting and the preview share one answer.

export interface Choice {
  value: string;
  label: string;
}

export interface Choices {
  /** Null while loading. */
  options: Choice[] | null;
  error: unknown;
}

const LOADING: Choices = { options: null, error: null };
/** How long an answer is used before the next place that needs it asks again. */
const FRESH_MS = 60_000;

export function choiceStore(load: (channelId: string, tool: string) => Promise<Choice[]>, now: () => number = Date.now) {
  const lists = new Map<string, { state: Choices; at: number; busy: boolean }>();
  const listeners = new Set<() => void>();
  const keyOf = (channelId: string, tool: string) => `${channelId} ${tool}`;
  const put = (key: string, state: Choices, busy: boolean) => {
    lists.set(key, { state, at: now(), busy });
    listeners.forEach((f) => f());
  };
  return {
    get: (channelId: string, tool: string): Choices => lists.get(keyOf(channelId, tool))?.state ?? LOADING,
    subscribe(f: () => void) {
      listeners.add(f);
      return () => {
        listeners.delete(f);
      };
    },
    /** Reads the list unless a fresh answer is here or on its way; `again` reads it in any case. */
    ask(channelId: string, tool: string, again = false) {
      const key = keyOf(channelId, tool);
      const had = lists.get(key);
      if (had?.busy) return;
      const good = !!had && !had.state.error;
      if (good && !again && now() - had.at < FRESH_MS) return;
      put(key, good && !again ? had.state : LOADING, true);
      load(channelId, tool).then(
        (options) => put(key, { options, error: null }, false),
        (error: unknown) => put(key, { options: [], error }, false),
      );
    },
  };
}

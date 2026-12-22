import { useCallback, useEffect, useSyncExternalStore } from "react";
import { settingOptions } from "../lib/api";
import { choiceStore, type Choices } from "../lib/choices";

const store = choiceStore(settingOptions);
const NONE: Choices = { options: null, error: null };

/** Choices for a setting whose list comes from the account; `again` reads it once more. */
export function useChoices(channelId: string, tool: string | null | undefined): Choices & { again: () => void } {
  const state = useSyncExternalStore(store.subscribe, () => (tool ? store.get(channelId, tool) : NONE));
  useEffect(() => {
    if (tool) store.ask(channelId, tool);
  }, [channelId, tool]);
  const again = useCallback(() => {
    if (tool) store.ask(channelId, tool, true);
  }, [channelId, tool]);
  return { ...state, again };
}

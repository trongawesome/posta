// Pinterest has two ways to connect: the public site, and its test area for
// apps Pinterest hasn't approved yet (core providers/pinterest.rs).

/** Whether a provider posts to Pinterest's test area, where only the account's owner sees the pins. */
export const isTestArea = (provider: string | undefined): boolean => provider === "pinterest-sandbox";

/** A platform's name where a "Test area" label stands beside it. */
export const platformLabel = (provider: string, name: string): string => (isTestArea(provider) ? "Pinterest" : name);

/** Whether everything a card stands for goes to the test area. */
export const onlyTestArea = (providers: (string | undefined)[]): boolean => providers.length > 0 && providers.every(isTestArea);

/** The website a pin's link opens, as Pinterest shows it; null while it isn't a web address. */
export function linkDomain(link: unknown): string | null {
  if (typeof link !== "string") return null;
  try {
    const url = new URL(link.trim());
    return ["http:", "https:"].includes(url.protocol) ? url.hostname.replace(/^www\./, "") : null;
  } catch {
    return null;
  }
}

/**
 * The way to connect that is chosen at the start, given the channels' providers:
 * every new app has Trial access, and whoever has a channel already comes back
 * once Pinterest has approved the app.
 */
export const firstWay = (providers: string[]): "pinterest" | "pinterest-sandbox" => (providers.some((p) => p.startsWith("pinterest")) ? "pinterest" : "pinterest-sandbox");

/**
 * `firstWay`, decided once the channels are known and kept from then on: the
 * channel a sign-in has just made must not switch the screen to the other way.
 */
export function startingWay(): (providers: string[] | null) => ReturnType<typeof firstWay> {
  let kept: ReturnType<typeof firstWay> | null = null;
  return (providers) => kept ?? (providers ? (kept = firstWay(providers)) : firstWay([]));
}

/** What to say when the account has no boards: the test area has its own, which pinterest.com can't make. */
export const noBoards = (provider: string): "composer.pinterest.noBoards" | "testArea.noBoards" => (isTestArea(provider) ? "testArea.noBoards" : "composer.pinterest.noBoards");

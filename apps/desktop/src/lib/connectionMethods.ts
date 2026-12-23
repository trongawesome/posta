// A platform can have several ways to connect (Instagram, Pinterest). Each is
// a provider of its own in the core; people see one platform.

import type { ProviderInfo } from "./types";

/**
 * The providers that are ways to connect the same platform as `info`
 * (ProviderInfo.connectionMethod.group), lowest rank first. Just `info` when
 * it is the only way.
 */
export function methodsOf(info: ProviderInfo, providers: ProviderInfo[]): ProviderInfo[] {
  const group = info.connectionMethod?.group;
  if (!group) return [info];
  return providers.filter((p) => p.connectionMethod?.group === group).sort((a, b) => (a.connectionMethod?.rank ?? 0) - (b.connectionMethod?.rank ?? 0));
}

/** One entry per platform: of several ways to connect one, the entry is the provider with the platform's own id, if there is one. */
export function listed(providers: ProviderInfo[]): ProviderInfo[] {
  return providers.filter((p) => {
    const group = p.connectionMethod?.group;
    if (!group || group === p.id) return true;
    if (providers.some((q) => q.id === group)) return false;
    return methodsOf(p, providers)[0]?.id === p.id;
  });
}

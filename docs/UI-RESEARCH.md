# Posta UI research and direction

Date: 2026-12-10. Source: Mobbin (web screens). Brief: clean, white, minimal.

## References

### Composer
| App | Link | What to take |
|---|---|---|
| Buffer | https://mobbin.com/screens/24370d2b-c8ce-46bc-9434-99c2c630c594 | Best overall model. Editor left, live platform preview right. Channel avatars at top. Post type as radio (Post / Reel / Story). Media thumbnails inline with a dashed "add" tile. Footer: Save Draft left, time picker + Publish right |
| Semrush | https://mobbin.com/screens/1721c314-0538-4d35-8dc5-b24bea114615 | Quietest version of the same split. Almost no chrome |
| HubSpot | https://mobbin.com/screens/051f4daf-cf58-414f-9dec-1738c2ce045d | "X first reply" as a labelled field under the post; character counter with platform icon |
| Instagram | https://mobbin.com/screens/a4c8e5e8-01bf-4636-bc57-bf598dc56043 | Per-platform options as collapsed rows (Accessibility, Advanced settings) |

### Calendar
| App | Link | What to take |
|---|---|---|
| Buffer | https://mobbin.com/screens/d064970a-0daa-460d-ab40-2ad1e47cc25a | Closest to our target. White grid, hairline borders, small post cards with platform icon, time, one line of text and a thumbnail. Sidebar lists channels with counts |
| Hootsuite | https://mobbin.com/screens/8f8a2fdb-0356-4437-9847-50d5e121f771 | Post card with image on top and a status chip (Published) |
| Adobe Express | https://mobbin.com/screens/a9946797-645c-4f24-b8c3-2d63fff7e630 | Filter by status: Draft, Scheduled, Published, Failed, each with a coloured dot |
| Later | https://mobbin.com/screens/84ce465b-4540-415f-8acf-1be2f36e3dc6 | Media tray beside the calendar, drag onto a slot. Too busy overall; take the idea only |

### Connecting channels
| App | Link | What to take |
|---|---|---|
| Assembly | https://mobbin.com/screens/5ef9280b-4d86-4055-93e6-aae33ff8714b | Cleanest. Two-column list of platform rows with a chevron, inside a settings layout with a breadcrumb |
| Semrush | https://mobbin.com/screens/1a90b6fa-2dd8-4e6b-bcd2-428e2bf87ed3 | Row per platform with a "Connect" action on the right |
| Hootsuite | https://mobbin.com/screens/3ad1cbd6-203d-4415-9c5e-31b0da49cb36 | Confirmation line after connecting ("1 social account added") |

### Keys and settings
| App | Link | What to take |
|---|---|---|
| Hume AI | https://mobbin.com/screens/3257b5c8-e611-4f3a-95e9-1ac0bdca38ea | Exactly our "paste two values" case: API key and Secret key as two masked rows with show and copy icons, one card |
| Chatbase | https://mobbin.com/screens/e981633b-5d34-4862-9fde-b2f2bb1c6b8e | Single card, black primary button, success toast |
| Dub | https://mobbin.com/screens/40891822-3122-4987-85b9-4928b8431f05 | Settings sidebar grouping; calm empty state |

### Media library
| App | Link | What to take |
|---|---|---|
| Runway | https://mobbin.com/screens/b2d58551-dd52-4bc5-a413-7fdca162ea7e | Grid grouped by date, type filter (All / Image / Video), density control |
| Squarespace | https://mobbin.com/screens/5f4503b7-33a2-413f-b3bc-c9da732eb432 | Very restrained chrome, filename under each tile |

## What the references agree on

1. **Split composer.** Write on the left, see the real platform preview on the right. Every serious tool does this.
2. **Channels live in the sidebar**, not in a settings page, with avatars and a small platform badge.
3. **The calendar is the home screen.** Week view by default, month as an option.
4. **Post status is a small coloured dot or chip**: draft, scheduled, published, failed.
5. **Connecting a channel is a plain list of platform rows.**

## Where Posta should differ

- **Setup guidance is the product.** The references all assume a hosted service where "Connect" just works. Ours needs a guided, per-platform key screen: numbered steps on the left, the two paste fields on the right, a "Test connection" button, and a clear success state. Nothing in the research covers this well; it is our own design problem and the most important screen for non-technical users.
- **Two ways to connect, shown side by side**: "Use my own keys (free)" and "Connect with Posta (paid)".
- **Local-first signals**: a quiet status in the sidebar footer saying the scheduler is running and when the next post goes out; a notice when posts were missed while the computer was off.
- **Agent entry point**: an "Assistants" settings page with one-click setup for Claude Code and Codex, and an activity log of what the assistant created.

## Visual direction

| Element | Choice |
|---|---|
| Background | Pure white content area; sidebar a barely-there warm grey (#FAFAF9) |
| Borders | 1px hairlines (#EBEBEA), no drop shadows except on modals and popovers |
| Text | Near-black (#111) for primary, mid-grey (#6B6B6B) for secondary |
| Accent | One colour only, used for the primary button and today's marker. Black primary buttons (as in Chatbase and Hume) keep it most minimal; platform logos supply the only other colour |
| Status | Small dots: grey draft, blue scheduled, green published, red failed |
| Type | One sans-serif family, 13 to 14px base, medium weight for headings rather than large sizes |
| Radius | 8px cards and inputs, 6px buttons |
| Density | Comfortable, generous whitespace; no banners, badges or upsell blocks |
| Icons | Thin line icons, 16px |

## Screens for version one

1. **Calendar** (home): week and month, post cards, status filter, "New post".
2. **Composer**: split view, channel picker, per-platform overrides, media, thread/first comment, schedule control.
3. **Channels**: list of connected channels, add-channel list, guided key setup per platform.
4. **Media**: grid by date, type filter, drag and drop upload.
5. **Settings**: General, Assistants (CLI and MCP), AI keys, About.
6. **First run**: one screen, "Add your first channel", no account.

Navigation: a slim left sidebar with Calendar, Media, Channels (listed inline with avatars), and Settings at the bottom.

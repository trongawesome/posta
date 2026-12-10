# Rust migration plan: postiz-app (TypeScript/JavaScript)

7 packages, 476 source files (131706 lines), 0 test files, 371 UI files, grouped into 242 units.

| Ready | Caution | Blocked | Keep in source language |
| ---: | ---: | ---: | ---: |
| 28 | 88 | 0 | 126 |

## Start here

Best first ports: safe to port (readiness) and worth porting (loops and string work, tests, size).

| # | Unit | Lines | Priority | Readiness | Tests | Bridge | Main risks |
| ---: | --- | ---: | ---: | ---: | ---: | --- | --- |
| 1 | `apps/extension/custom-vite-plugins.ts` | 57 | 55 | 95 | 0 | napi-rs | Dynamic typing (2) |
| 2 | `apps/orchestrator/src/app.module.ts` | 36 | 51 | 94 | 0 | napi-rs | - |
| 3 | `libraries/nestjs-libraries/src/chat/ui/` | 532 | 51 | 83 | 0 | napi-rs | JSON round-trips (2) |
| 4 | `apps/extension/src/providers/` | 25 | 50 | 94 | 0 | wasm-bindgen | Insertion-ordered maps and object keys (1) |
| 5 | `libraries/nestjs-libraries/src/dtos/posts/transformers/` | 29 | 46 | 85 | 0 | napi-rs | Async and promises (2); Dynamic typing (1); Exceptions (1) |
| 6 | `apps/backend/src/app.module.ts` | 65 | 45 | 74 | 0 | napi-rs | State outside the arguments (globals, environment) (2) |
| 7 | `libraries/nestjs-libraries/src/database/prisma/` | 171 | 45 | 70 | 0 | napi-rs | Async and promises (4); Class inheritance (1) |
| 8 | `libraries/nestjs-libraries/src/3rdparties/` | 114 | 43 | 66 | 0 | napi-rs | Dynamic typing (8); Reflection and prototypes (5); Callback-shaped APIs (2) |
| 9 | `libraries/nestjs-libraries/src/services/attribution/` | 143 | 42 | 65 | 0 | napi-rs | Async and promises (10); Reflection and prototypes (3); Dynamic typing (2) |
| 10 | `libraries/nestjs-libraries/src/videos/` | 115 | 40 | 61 | 0 | napi-rs | Dynamic typing (10); Reflection and prototypes (6); Async and promises (2) |

### `apps/extension/custom-vite-plugins.ts`

57 lines in 1 file, wave 0, priority 55, readiness 95, bridge **napi-rs**.

- Leaf: imports no other unit.
- No tests found: write characterization tests against the original code first.
- Dynamic typing x2: `apps/extension/custom-vite-plugins.ts:14`

### `apps/orchestrator/src/app.module.ts`

36 lines in 1 file, wave 4, priority 51, readiness 94, bridge **napi-rs**.

- 1 npm dependency not in the crate table: check it by hand.
- Imports `apps/orchestrator/src/activities/`, `apps/orchestrator/src/health.controller.ts`, `libraries/nestjs-libraries/src/database/prisma/`, `libraries/nestjs-libraries/src/temporal/`, `libraries/nestjs-libraries/src/videos/`: port them first, or port them together.
- No tests found: write characterization tests against the original code first.

### `libraries/nestjs-libraries/src/chat/ui/`

532 lines in 2 files, wave 2, priority 51, readiness 83, bridge **napi-rs**.

- Import cycle with apps/frontend/src/components/webhooks/, apps/frontend/src/components/sets/, apps/frontend/src/components/plugs/, apps/frontend/src/components/notifications/, apps/frontend/src/components/new-layout/, apps/frontend/src/components/billing/, apps/frontend/src/components/autopost/, apps/frontend/src/components/videos/providers/, apps/frontend/src/components/videos/, apps/frontend/src/components/preview/, apps/frontend/src/components/platform-analytics/, apps/frontend/src/components/public-api/, apps/frontend/src/components/onboarding/, apps/frontend/src/components/new-launch/providers/continue-provider/youtube/, apps/frontend/src/components/new-launch/providers/continue-provider/tumblr/, apps/frontend/src/components/new-launch/providers/continue-provider/linkedin/, apps/frontend/src/components/new-launch/providers/continue-provider/instagram/, apps/frontend/src/components/new-launch/providers/continue-provider/gmb/, apps/frontend/src/components/new-launch/providers/continue-provider/facebook/, apps/frontend/src/components/new-launch/providers/continue-provider/, apps/frontend/src/components/launches/web3/providers/, apps/frontend/src/components/launches/web3/, apps/frontend/src/components/launches/polonto/, apps/frontend/src/components/launches/menu/, apps/frontend/src/components/, apps/frontend/src/components/developer/, apps/frontend/src/components/approved-apps/, apps/frontend/src/components/settings/, apps/frontend/src/components/ui/, apps/frontend/src/components/new-launch/providers/youtube/, apps/frontend/src/components/new-launch/providers/x/, apps/frontend/src/components/new-launch/providers/wordpress/, apps/frontend/src/components/new-launch/providers/whop/, apps/frontend/src/components/new-launch/providers/warpcast/, apps/frontend/src/components/new-launch/providers/vk/, apps/frontend/src/components/new-launch/providers/twitch/, apps/frontend/src/components/new-launch/providers/tumblr/, apps/frontend/src/components/new-launch/providers/tiktok/, apps/frontend/src/components/new-launch/providers/threads/, apps/frontend/src/components/new-launch/providers/telegram/, apps/frontend/src/components/new-launch/providers/slack/, apps/frontend/src/components/new-launch/providers/skool/, apps/frontend/src/components/new-launch/providers/reddit/, apps/frontend/src/components/new-launch/providers/pinterest/, apps/frontend/src/components/new-launch/providers/nostr/, apps/frontend/src/components/new-launch/providers/moltbook/, apps/frontend/src/components/new-launch/providers/mewe/, apps/frontend/src/components/new-launch/providers/medium/, apps/frontend/src/components/new-launch/providers/mastodon/, apps/frontend/src/components/new-launch/providers/listmonk/, apps/frontend/src/components/new-launch/providers/linkedin/, apps/frontend/src/components/new-launch/providers/lemmy/, apps/frontend/src/components/new-launch/providers/kick/, apps/frontend/src/components/new-launch/providers/instagram/, apps/frontend/src/components/new-launch/providers/hashnode/, apps/frontend/src/components/new-launch/providers/gmb/, apps/frontend/src/components/new-launch/providers/facebook/, apps/frontend/src/components/new-launch/providers/dribbble/, apps/frontend/src/components/new-launch/providers/discord/, apps/frontend/src/components/new-launch/providers/devto/, apps/frontend/src/components/new-launch/finisher/, apps/frontend/src/components/new-launch/providers/bluesky/, apps/frontend/src/components/new-launch/providers/, apps/frontend/src/components/third-parties/providers/, apps/frontend/src/components/third-parties/, apps/frontend/src/components/media/, apps/frontend/src/components/new-launch/, apps/frontend/src/components/launches/generator/, apps/frontend/src/components/ui/icons/, apps/frontend/src/components/automations/, apps/frontend/src/components/launches/, apps/frontend/src/components/launches/helpers/, apps/frontend/src/components/post-url-selector/, libraries/react-shared-libraries/src/form/, apps/frontend/src/components/auth/providers/, apps/frontend/src/components/auth/, apps/frontend/src/app/(app)/auth/, apps/frontend/src/components/layout/, libraries/react-shared-libraries/src/helpers/, libraries/nestjs-libraries/src/dtos/auth/, libraries/nestjs-libraries/src/track/providers/, libraries/nestjs-libraries/src/track/, libraries/nestjs-libraries/src/services/payment/providers/, libraries/nestjs-libraries/src/services/payment/, libraries/nestjs-libraries/src/services/attribution/providers/, libraries/nestjs-libraries/src/dtos/users/, libraries/nestjs-libraries/src/database/prisma/users/, libraries/nestjs-libraries/src/database/prisma/third-party/, libraries/nestjs-libraries/src/database/prisma/signatures/, libraries/nestjs-libraries/src/database/prisma/sets/, libraries/nestjs-libraries/src/database/prisma/oauth/, libraries/nestjs-libraries/src/database/prisma/errors/, libraries/nestjs-libraries/src/deepgram/, libraries/nestjs-libraries/src/database/prisma/clipping/, libraries/nestjs-libraries/src/database/prisma/webhooks/, libraries/nestjs-libraries/src/short-linking/providers/, libraries/nestjs-libraries/src/short-linking/, libraries/nestjs-libraries/src/dtos/posts/, libraries/nestjs-libraries/src/videos/seedance/, libraries/nestjs-libraries/src/videos/images-slides/, libraries/nestjs-libraries/src/videos/, libraries/nestjs-libraries/src/dtos/videos/, libraries/nestjs-libraries/src/database/prisma/subscriptions/, libraries/nestjs-libraries/src/database/prisma/media/, libraries/nestjs-libraries/src/database/prisma/posts/, apps/backend/src/services/auth/permissions/, libraries/nestjs-libraries/src/database/prisma/automations/, libraries/nestjs-libraries/src/database/prisma/announcements/, libraries/nestjs-libraries/src/upload/, libraries/nestjs-libraries/src/integrations/social/, libraries/nestjs-libraries/src/dtos/media/, libraries/nestjs-libraries/src/dtos/posts/providers-settings/, libraries/nestjs-libraries/src/dtos/integrations/, libraries/nestjs-libraries/src/database/prisma/integrations/, libraries/nestjs-libraries/src/integrations/, libraries/nestjs-libraries/src/temporal/, libraries/nestjs-libraries/src/database/prisma/notifications/, libraries/nestjs-libraries/src/database/prisma/agencies/, libraries/nestjs-libraries/src/database/prisma/admin-stats/, libraries/nestjs-libraries/src/database/prisma/, libraries/nestjs-libraries/src/database/prisma/autopost/, libraries/nestjs-libraries/src/database/prisma/organizations/, libraries/nestjs-libraries/src/services/, libraries/helpers/src/utils/, libraries/nestjs-libraries/src/chat/tools/, libraries/nestjs-libraries/src/chat/, apps/backend/src/services/auth/providers/, apps/backend/src/services/auth/: port them together.
- Imports `libraries/nestjs-libraries/src/upload/`: port it first, or port them together.
- No tests found: write characterization tests against the original code first.
- JSON round-trips x2: `libraries/nestjs-libraries/src/chat/ui/clipping.widget.ts:55`, `libraries/nestjs-libraries/src/chat/ui/upload.widget.ts:71`

### `apps/extension/src/providers/`

25 lines in 2 files, wave 0, priority 50, readiness 94, bridge **wasm-bindgen**.

- Import cycle with apps/extension/src/providers/list/: port them together.
- Imports `apps/extension/src/providers/list/`: port it first, or port them together.
- No tests found: write characterization tests against the original code first.
- Portable code: wasm-bindgen keeps it running in browsers and Node. It needs the wasm32-unknown-unknown target and wasm-bindgen; `bridge --kind napi` runs with what Node already has.
- Insertion-ordered maps and object keys x1: `apps/extension/src/providers/provider.registry.ts:8`

### `libraries/nestjs-libraries/src/dtos/posts/transformers/`

29 lines in 1 file, wave 3, priority 46, readiness 85, bridge **napi-rs**.

- 2 npm dependencies not in the crate table: check them by hand.
- Imports `libraries/nestjs-libraries/src/database/prisma/integrations/`: port it first, or port them together.
- No tests found: write characterization tests against the original code first.
- Async and promises x2: `libraries/nestjs-libraries/src/dtos/posts/transformers/integration.settings.transformer.ts:9`, `libraries/nestjs-libraries/src/dtos/posts/transformers/integration.settings.transformer.ts:16`
- Dynamic typing x1: `libraries/nestjs-libraries/src/dtos/posts/transformers/integration.settings.transformer.ts:9`
- Exceptions x1: `libraries/nestjs-libraries/src/dtos/posts/transformers/integration.settings.transformer.ts:14`

## Order by package

Packages come after the workspace packages they use. Inside a package, port by wave: a unit's imports are in earlier waves.

### 1. gitroom (`.`, node, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `jest.preset.js` | ready | 2 | 96 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/analytics/` | caution | 21 | 94 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/announcements/` | caution | 13 | 93 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/signature/` | caution | 9 | 93 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/sets/` | caution | 23 | 92 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/clipping/` | caution | 28 | 91 | napi-rs | - |
| 0 | `libraries/helpers/src/swagger/` | caution | 11 | 90 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/comments/` | caution | 47 | 90 | napi-rs | Class inheritance (1) |
| 0 | `libraries/nestjs-libraries/src/dtos/notifications/` | caution | 9 | 90 | napi-rs | Number semantics (1) |
| 0 | `libraries/nestjs-libraries/src/dtos/plugs/` | caution | 19 | 89 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/settings/` | caution | 41 | 89 | napi-rs | - |
| 0 | `libraries/helpers/src/configuration/` | caution | 86 | 88 | napi-rs | URL and encoding APIs (2); State outside the arguments (globals, environment) (1) |
| 0 | `libraries/nestjs-libraries/src/dtos/agencies/` | caution | 83 | 88 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/oauth/` | caution | 202 | 88 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/automations/` | caution | 68 | 87 | napi-rs | - |
| 0 | `libraries/helpers/src/decorators/` | caution | 52 | 85 | napi-rs | Reflection and prototypes (4); Dynamic typing (2) |
| 0 | `libraries/nestjs-libraries/src/dtos/generator/` | caution | 59 | 85 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/newsletter/` | caution | 30 | 85 | napi-rs | String offsets and slicing (1); State outside the arguments (globals, environment) (2) |
| 0 | `libraries/nestjs-libraries/src/dtos/billing/` | caution | 79 | 84 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/newsletter/providers/` | caution | 71 | 82 | napi-rs | State outside the arguments (globals, environment) (8); Async and promises (7) |
| 0 | `libraries/nestjs-libraries/src/user/` | ready | 42 | 80 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/encryption/` | caution | 57 | 79 | napi-rs | State outside the arguments (globals, environment) (7); Async and promises (4) |
| 0 | `libraries/react-shared-libraries/src/toaster/` | keep | 122 | 78 | keep | - |
| 0 | `libraries/helpers/src/auth/` | caution | 54 | 77 | napi-rs | State outside the arguments (globals, environment) (4); Exceptions (1) |
| 0 | `libraries/nestjs-libraries/src/throttler/` | caution | 42 | 73 | napi-rs | String offsets and slicing (1); Async and promises (3) |
| 0 | `libraries/nestjs-libraries/src/redis/` | ready | 32 | 65 | napi-rs | String offsets and slicing (1); Async and promises (6) |
| 0 | `libraries/nestjs-libraries/src/services/attribution/` | ready | 143 | 65 | napi-rs | Async and promises (10); Reflection and prototypes (3) |
| 0 | `libraries/nestjs-libraries/src/emails/` | caution | 142 | 63 | napi-rs | State outside the arguments (globals, environment) (11); Async and promises (6) |
| 0 | `libraries/react-shared-libraries/src/sentry/` | ready | 168 | 56 | napi-rs | Regex features the `regex` crate lacks (8); String offsets and slicing (2) |
| 0 | `libraries/helpers/src/subdomain/` | ready | 1412 | 55 | napi-rs | - |
| 0 | `libraries/nestjs-libraries/src/dtos/webhooks/` | caution | 257 | 48 | napi-rs | Dynamic typing (11); Async and promises (3) |
| 0 | `libraries/react-shared-libraries/src/translation/` | keep | 77 | 48 | keep | Regex features the `regex` crate lacks (2); Dynamic code (eval, code built at runtime, computed import) (1) |
| 0 | `libraries/nestjs-libraries/src/sentry/` | caution | 231 | 38 | napi-rs | Regexes built at runtime (3); String offsets and slicing (2) |
| 1 | `libraries/nestjs-libraries/src/dtos/third-party/` | caution | 27 | 90 | napi-rs | - |
| 1 | `libraries/nestjs-libraries/src/dtos/autopost/` | caution | 53 | 88 | napi-rs | - |
| 1 | `libraries/nestjs-libraries/src/openai/` | caution | 418 | 26 | napi-rs | String offsets and slicing (4); Regex features the `regex` crate lacks (2) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/announcements/` | caution | 47 | 92 | napi-rs | - |
| 2 | `libraries/nestjs-libraries/src/database/prisma/third-party/` | caution | 82 | 90 | napi-rs | Clock and random numbers (1) |
| 2 | `libraries/nestjs-libraries/src/dtos/users/` | caution | 46 | 90 | napi-rs | - |
| 2 | `libraries/nestjs-libraries/src/database/prisma/sets/` | caution | 71 | 88 | napi-rs | Async and promises (2) |
| 2 | `libraries/nestjs-libraries/src/dtos/auth/` | caution | 123 | 87 | napi-rs | - |
| 2 | `libraries/nestjs-libraries/src/database/prisma/signatures/` | caution | 70 | 86 | napi-rs | Async and promises (3); Clock and random numbers (1) |
| 2 | `libraries/nestjs-libraries/src/chat/ui/` | ready | 532 | 83 | napi-rs | JSON round-trips (2) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/webhooks/` | caution | 99 | 83 | napi-rs | Async and promises (3); Clock and random numbers (1) |
| 2 | `libraries/nestjs-libraries/src/dtos/integrations/` | caution | 89 | 82 | napi-rs | Dynamic typing (1) |
| 2 | `libraries/nestjs-libraries/src/dtos/videos/` | caution | 34 | 81 | napi-rs | Dynamic typing (4); Reflection and prototypes (1) |
| 2 | `libraries/nestjs-libraries/src/services/attribution/providers/` | caution | 82 | 81 | napi-rs | Async and promises (9); State outside the arguments (globals, environment) (4) |
| 2 | `libraries/nestjs-libraries/src/dtos/media/` | caution | 65 | 79 | napi-rs | Number semantics (1) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/errors/` | caution | 148 | 78 | napi-rs | Async and promises (10); Dynamic typing (3) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/agencies/` | caution | 368 | 77 | napi-rs | Async and promises (13) |
| 2 | `libraries/nestjs-libraries/src/dtos/posts/` | caution | 227 | 77 | napi-rs | Dynamic typing (1); Number semantics (3) |
| 2 | `libraries/nestjs-libraries/src/deepgram/` | caution | 42 | 76 | napi-rs | String offsets and slicing (1); Async and promises (4) |
| 2 | `libraries/nestjs-libraries/src/videos/seedance/` | caution | 104 | 74 | napi-rs | Async and promises (6); State outside the arguments (globals, environment) (3) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/` | ready | 171 | 70 | napi-rs | Async and promises (4); Class inheritance (1) |
| 2 | `libraries/nestjs-libraries/src/services/payment/providers/` | caution | 153 | 68 | napi-rs | Async and promises (11); State outside the arguments (globals, environment) (4) |
| 2 | `libraries/nestjs-libraries/src/short-linking/providers/` | caution | 327 | 62 | napi-rs | Async and promises (59); State outside the arguments (globals, environment) (10) |
| 2 | `libraries/nestjs-libraries/src/videos/` | ready | 115 | 61 | napi-rs | Dynamic typing (10); Reflection and prototypes (6) |
| 2 | `libraries/nestjs-libraries/src/track/` | ready | 141 | 55 | napi-rs | Date parsing (1); Dynamic typing (5) |
| 2 | `libraries/nestjs-libraries/src/track/providers/` | caution | 338 | 55 | napi-rs | Regex features the `regex` crate lacks (1); State outside the arguments (globals, environment) (15) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/admin-stats/` | caution | 437 | 54 | napi-rs | Intl and locale-aware strings (2); Async and promises (41) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/notifications/` | caution | 217 | 54 | napi-rs | Date parsing (1); Async and promises (22) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/users/` | caution | 630 | 50 | napi-rs | Async and promises (49); State outside the arguments (globals, environment) (3) |
| 2 | `libraries/nestjs-libraries/src/services/payment/` | ready | 302 | 50 | napi-rs | Async and promises (37); Dynamic typing (23) |
| 2 | `libraries/nestjs-libraries/src/videos/images-slides/` | caution | 260 | 46 | napi-rs | String offsets and slicing (3); Async and promises (32) |
| 2 | `libraries/nestjs-libraries/src/short-linking/` | caution | 158 | 35 | napi-rs | String offsets and slicing (4); Regexes built at runtime (3) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/organizations/` | caution | 934 | 31 | napi-rs | Date parsing (2); Async and promises (41) |
| 2 | `libraries/react-shared-libraries/src/form/` | keep | 934 | 29 | keep | Dynamic typing (11); Callback-shaped APIs (7) |
| 2 | `libraries/nestjs-libraries/src/temporal/` | caution | 203 | 28 | napi-rs | String offsets and slicing (1); State outside the arguments (globals, environment) (11) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/subscriptions/` | caution | 1098 | 25 | napi-rs | Date parsing (3); Async and promises (79) |
| 2 | `libraries/nestjs-libraries/src/dtos/posts/providers-settings/` | caution | 1210 | 17 | napi-rs | Regex features the `regex` crate lacks (9); String offsets and slicing (4) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/media/` | caution | 731 | 16 | napi-rs | String offsets and slicing (5); Async and promises (81) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/oauth/` | caution | 1154 | 14 | napi-rs | Date parsing (4); String offsets and slicing (1) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/autopost/` | caution | 461 | 11 | napi-rs | String offsets and slicing (1); Regex features the `regex` crate lacks (1) |
| 2 | `libraries/react-shared-libraries/src/helpers/` | keep | 789 | 8 | keep | Dynamic typing (27); Async and promises (17) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/clipping/` | caution | 1146 | 2 | napi-rs | String offsets and slicing (3); Regex features the `regex` crate lacks (1) |
| 2 | `libraries/helpers/src/utils/` | keep | 943 | 0 | keep | Regex features the `regex` crate lacks (27); String offsets and slicing (5) |
| 2 | `libraries/nestjs-libraries/src/chat/` | caution | 1287 | 0 | napi-rs | String offsets and slicing (7); Async and promises (71) |
| 2 | `libraries/nestjs-libraries/src/chat/tools/` | caution | 2499 | 0 | napi-rs | Async and promises (61); Dynamic typing (44) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/automations/` | caution | 1606 | 0 | napi-rs | String offsets and slicing (4); Regex features the `regex` crate lacks (3) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/integrations/` | caution | 2234 | 0 | napi-rs | String offsets and slicing (5); Date parsing (3) |
| 2 | `libraries/nestjs-libraries/src/database/prisma/posts/` | caution | 3057 | 0 | napi-rs | String offsets and slicing (12); Regex features the `regex` crate lacks (1) |
| 2 | `libraries/nestjs-libraries/src/integrations/` | caution | 1065 | 0 | napi-rs | String offsets and slicing (8); Async and promises (47) |
| 2 | `libraries/nestjs-libraries/src/integrations/social/` | caution | 26136 | 0 | napi-rs | String offsets and slicing (211); Regex features the `regex` crate lacks (25) |
| 2 | `libraries/nestjs-libraries/src/services/` | caution | 2367 | 0 | napi-rs | String offsets and slicing (8); Date parsing (3) |
| 2 | `libraries/nestjs-libraries/src/upload/` | caution | 1177 | 0 | napi-rs | String offsets and slicing (6); Date parsing (3) |
| 3 | `libraries/nestjs-libraries/src/3rdparties/hubspot/` | caution | 21 | 92 | napi-rs | Async and promises (2); Class inheritance (1) |
| 3 | `libraries/nestjs-libraries/src/dtos/posts/transformers/` | ready | 29 | 85 | napi-rs | Async and promises (2); Dynamic typing (1) |
| 3 | `libraries/nestjs-libraries/src/3rdparties/heygen/` | caution | 187 | 77 | napi-rs | String offsets and slicing (1); Async and promises (19) |
| 3 | `libraries/nestjs-libraries/src/3rdparties/reelfarm/` | caution | 101 | 77 | napi-rs | String offsets and slicing (2); Async and promises (7) |
| 3 | `libraries/nestjs-libraries/src/3rdparties/` | ready | 114 | 66 | napi-rs | Dynamic typing (8); Reflection and prototypes (5) |
| 3 | `libraries/nestjs-libraries/src/agent/` | caution | 627 | 42 | napi-rs | Async and promises (33); State outside the arguments (globals, environment) (3) |

### 2. postiz-backend (`apps/backend`, node, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 2 | `apps/backend/src/services/auth/permissions/` | caution | 313 | 41 | napi-rs | String offsets and slicing (2); Async and promises (14) |
| 2 | `apps/backend/src/services/auth/` | caution | 717 | 32 | napi-rs | Regex features the `regex` crate lacks (1); Async and promises (66) |
| 2 | `apps/backend/src/services/auth/providers/` | caution | 440 | 13 | napi-rs | String offsets and slicing (3); Async and promises (37) |
| 4 | `apps/backend/src/api/routes/` | caution | 4526 | 0 | napi-rs | Date parsing (10); String offsets and slicing (1) |
| 5 | `apps/backend/src/api/` | caution | 142 | 89 | napi-rs | State outside the arguments (globals, environment) (1) |
| 5 | `apps/backend/src/public-api/routes/v1/` | caution | 717 | 35 | napi-rs | String offsets and slicing (1); Async and promises (59) |
| 6 | `apps/backend/src/public-api/` | caution | 37 | 91 | napi-rs | State outside the arguments (globals, environment) (1) |
| 7 | `apps/backend/src/app.module.ts` | ready | 65 | 74 | napi-rs | State outside the arguments (globals, environment) (2) |
| 8 | `apps/backend/src/main.ts` | ready | 109 | 62 | napi-rs | Dynamic typing (10); State outside the arguments (globals, environment) (9) |

### 3. postiz-command (`apps/commands`, node, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 4 | `apps/commands/src/tasks/` | caution | 57 | 84 | napi-rs | Async and promises (4) |
| 5 | `apps/commands/src/command.module.ts` | ready | 16 | 90 | napi-rs | - |
| 6 | `apps/commands/src/main.ts` | ready | 17 | 81 | napi-rs | String offsets and slicing (1); Async and promises (5) |

### 4. postiz-extension (`apps/extension`, portable, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `apps/extension/src/providers/list/` | ready | 11 | 98 | wasm-bindgen | - |
| 0 | `apps/extension/src/types/` | ready | 67 | 97 | wasm-bindgen | - |
| 0 | `apps/extension/custom-vite-plugins.ts` | ready | 57 | 95 | napi-rs | Dynamic typing (2) |
| 0 | `apps/extension/src/providers/` | ready | 25 | 94 | wasm-bindgen | Insertion-ordered maps and object keys (1) |
| 1 | `apps/extension/src/background.ts` | ready | 191 | 65 | wasm-bindgen | Regex features the `regex` crate lacks (2); Async and promises (26) |

### 5. postiz-frontend (`apps/frontend`, node, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `apps/frontend/src/app/(app)/auth/login-required/` | keep | 7 | 98 | keep | Async and promises (1) |
| 0 | `apps/frontend/src/app/(app)/integrations/social/` | keep | 12 | 98 | keep | Async and promises (1) |
| 0 | `apps/frontend/src/app/(app)/(site)/plugs/` | keep | 5 | 94 | keep | Async and promises (1) |
| 0 | `apps/frontend/src/app/(app)/(site)/third-party/` | keep | 5 | 94 | keep | Async and promises (1) |
| 0 | `apps/frontend/src/app/(app)/integrations/connect/` | keep | 16 | 94 | keep | Async and promises (1) |
| 0 | `apps/frontend/src/app/` | keep | 20 | 92 | keep | - |
| 0 | `apps/frontend/src/instrumentation.ts` | caution | 11 | 91 | napi-rs | Async and promises (3); State outside the arguments (globals, environment) (3) |
| 0 | `apps/frontend/src/fonts/plus-jakarta-sans/` | ready | 11 | 90 | napi-rs | - |
| 0 | `apps/frontend/scripts/` | ready | 120 | 69 | napi-rs | String offsets and slicing (8); Async and promises (10) |
| 0 | `apps/frontend/src/app/(app)/api/uploads/[[...path]]/` | caution | 66 | 68 | napi-rs | String offsets and slicing (1); Regex features the `regex` crate lacks (1) |
| 1 | `apps/frontend/src/components/auth/providers/placeholder/` | keep | 28 | 96 | keep | - |
| 1 | `apps/frontend/src/app/(app)/(site)/err/` | keep | 17 | 92 | keep | Async and promises (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/bluesky/` | keep | 17 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/kick/` | keep | 14 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/mastodon/` | keep | 13 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/moltbook/` | keep | 31 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/nostr/` | keep | 13 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/telegram/` | keep | 13 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/threads/` | keep | 33 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/tumblr/` | keep | 28 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/vk/` | keep | 13 | 98 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/continue-provider/facebook/` | keep | 61 | 97 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/continue-provider/instagram/` | keep | 73 | 97 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/continue-provider/linkedin/` | keep | 47 | 97 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/continue-provider/gmb/` | keep | 84 | 96 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/x/` | keep | 141 | 95 | keep | - |
| 2 | `apps/frontend/src/components/launches/web3/` | keep | 26 | 94 | keep | Callback-shaped APIs (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/continue-provider/tumblr/` | keep | 71 | 93 | keep | Intl and locale-aware strings (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/continue-provider/youtube/` | keep | 71 | 92 | keep | Intl and locale-aware strings (1); Number semantics (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/discord/` | keep | 81 | 92 | keep | Dynamic typing (1); Callback-shaped APIs (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/slack/` | keep | 81 | 92 | keep | Dynamic typing (1); Callback-shaped APIs (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/twitch/` | keep | 88 | 92 | keep | - |
| 2 | `apps/frontend/src/components/` | keep | 67 | 91 | keep | Callback-shaped APIs (2); Dynamic typing (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/dribbble/` | keep | 86 | 91 | keep | Dynamic typing (2); Callback-shaped APIs (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/gmb/` | keep | 159 | 91 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/finisher/` | keep | 62 | 90 | keep | - |
| 2 | `apps/frontend/src/components/new-launch/providers/listmonk/` | keep | 142 | 88 | keep | Dynamic typing (2); Callback-shaped APIs (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/mewe/` | keep | 94 | 88 | keep | Dynamic typing (1); Callback-shaped APIs (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/skool/` | keep | 156 | 88 | keep | Dynamic typing (2); Callback-shaped APIs (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/whop/` | keep | 166 | 88 | keep | Dynamic typing (2); Callback-shaped APIs (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/wordpress/` | keep | 156 | 88 | keep | Dynamic typing (2); Callback-shaped APIs (2) |
| 2 | `apps/frontend/src/components/videos/` | keep | 63 | 88 | keep | Dynamic typing (2); Async and promises (2) |
| 2 | `apps/frontend/src/app/(app)/auth/` | keep | 115 | 81 | keep | Async and promises (7); URL and encoding APIs (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/medium/` | keep | 176 | 80 | keep | Dynamic typing (4); Callback-shaped APIs (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/devto/` | keep | 172 | 78 | keep | Dynamic typing (5); Callback-shaped APIs (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/hashnode/` | keep | 182 | 77 | keep | Dynamic typing (5); Callback-shaped APIs (2) |
| 2 | `apps/frontend/src/components/approved-apps/` | keep | 115 | 74 | keep | Intl and locale-aware strings (1); Date parsing (1) |
| 2 | `apps/frontend/src/components/new-launch/providers/warpcast/` | keep | 203 | 73 | keep | Async and promises (7); Dynamic typing (3) |
| 2 | `apps/frontend/src/components/videos/providers/` | keep | 217 | 73 | keep | String offsets and slicing (1); Async and promises (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/lemmy/` | keep | 228 | 72 | keep | Async and promises (7); Dynamic typing (3) |
| 2 | `apps/frontend/src/components/new-launch/providers/pinterest/` | keep | 256 | 72 | keep | Regex features the `regex` crate lacks (3); String offsets and slicing (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/youtube/` | keep | 308 | 71 | keep | Regex features the `regex` crate lacks (4); String offsets and slicing (2) |
| 2 | `apps/frontend/src/components/post-url-selector/` | keep | 204 | 69 | keep | Callback-shaped APIs (4); Dynamic typing (3) |
| 2 | `apps/frontend/src/components/new-launch/providers/linkedin/` | keep | 558 | 68 | keep | String offsets and slicing (3); Regex features the `regex` crate lacks (3) |
| 2 | `apps/frontend/src/components/third-parties/providers/` | keep | 227 | 66 | keep | Dynamic typing (6); Async and promises (5) |
| 2 | `apps/frontend/src/components/sets/` | keep | 199 | 64 | keep | Async and promises (10); Dynamic typing (4) |
| 2 | `apps/frontend/src/components/launches/polonto/` | keep | 175 | 62 | keep | Async and promises (7); Dynamic typing (4) |
| 2 | `apps/frontend/src/components/launches/web3/providers/` | keep | 489 | 61 | keep | Async and promises (14); Generators (2) |
| 2 | `apps/frontend/src/components/notifications/` | keep | 201 | 61 | keep | Regex features the `regex` crate lacks (2); Date parsing (2) |
| 2 | `apps/frontend/src/components/developer/` | keep | 624 | 58 | keep | Async and promises (16); Dynamic typing (1) |
| 2 | `apps/frontend/src/components/ui/` | keep | 313 | 57 | keep | Regex features the `regex` crate lacks (4); Callback-shaped APIs (6) |
| 2 | `apps/frontend/src/components/new-launch/providers/continue-provider/` | keep | 297 | 56 | keep | Callback-shaped APIs (8); Async and promises (4) |
| 2 | `apps/frontend/src/components/webhooks/` | keep | 309 | 56 | keep | Async and promises (11); Dynamic typing (8) |
| 2 | `apps/frontend/src/components/new-launch/providers/facebook/` | keep | 578 | 54 | keep | String offsets and slicing (5); Regex features the `regex` crate lacks (4) |
| 2 | `apps/frontend/src/components/new-launch/providers/reddit/` | keep | 484 | 54 | keep | String offsets and slicing (1); Async and promises (8) |
| 2 | `apps/frontend/src/components/ui/icons/` | keep | 970 | 53 | keep | - |
| 2 | `apps/frontend/src/components/launches/generator/` | keep | 381 | 50 | keep | String offsets and slicing (2); Async and promises (7) |
| 2 | `apps/frontend/src/components/launches/menu/` | keep | 734 | 49 | keep | Async and promises (16); Callback-shaped APIs (6) |
| 2 | `apps/frontend/src/components/autopost/` | keep | 415 | 47 | keep | Async and promises (14); Dynamic typing (8) |
| 2 | `apps/frontend/src/components/onboarding/` | keep | 822 | 46 | keep | Regexes built at runtime (1); Async and promises (10) |
| 2 | `apps/frontend/src/components/plugs/` | keep | 507 | 38 | keep | Regexes built at runtime (1); Async and promises (12) |
| 2 | `apps/frontend/src/components/new-launch/providers/instagram/` | keep | 884 | 35 | keep | String offsets and slicing (4); Regex features the `regex` crate lacks (4) |
| 2 | `apps/frontend/src/components/new-launch/providers/tiktok/` | keep | 1148 | 35 | keep | String offsets and slicing (6); Regex features the `regex` crate lacks (3) |
| 2 | `apps/frontend/src/components/auth/providers/` | keep | 524 | 31 | keep | Async and promises (30); Generators (3) |
| 2 | `apps/frontend/src/components/new-layout/` | keep | 485 | 26 | keep | String offsets and slicing (2); Async and promises (6) |
| 2 | `apps/frontend/src/components/auth/` | keep | 1009 | 24 | keep | Async and promises (25); Dynamic typing (1) |
| 2 | `apps/frontend/src/components/third-parties/` | keep | 928 | 24 | keep | Async and promises (28); Dynamic typing (24) |
| 2 | `apps/frontend/src/components/public-api/` | keep | 1414 | 22 | keep | String offsets and slicing (2); Regexes built at runtime (2) |
| 2 | `apps/frontend/src/components/new-launch/providers/` | keep | 655 | 21 | keep | Async and promises (14); Dynamic typing (10) |
| 2 | `apps/frontend/src/components/platform-analytics/` | keep | 1207 | 12 | keep | String offsets and slicing (4); Intl and locale-aware strings (1) |
| 2 | `apps/frontend/src/components/preview/` | keep | 1009 | 11 | keep | String offsets and slicing (2); Intl and locale-aware strings (1) |
| 2 | `apps/frontend/src/components/automations/` | keep | 2031 | 0 | keep | String offsets and slicing (6); Regex features the `regex` crate lacks (1) |
| 2 | `apps/frontend/src/components/billing/` | keep | 2992 | 0 | keep | String offsets and slicing (3); Intl and locale-aware strings (2) |
| 2 | `apps/frontend/src/components/launches/` | keep | 9264 | 0 | keep | String offsets and slicing (14); Regex features the `regex` crate lacks (3) |
| 2 | `apps/frontend/src/components/launches/helpers/` | keep | 1745 | 0 | keep | String offsets and slicing (6); Regex features the `regex` crate lacks (4) |
| 2 | `apps/frontend/src/components/layout/` | keep | 4713 | 0 | keep | Intl and locale-aware strings (6); Date parsing (6) |
| 2 | `apps/frontend/src/components/media/` | keep | 1320 | 0 | keep | Dynamic typing (23); Async and promises (21) |
| 2 | `apps/frontend/src/components/new-launch/` | keep | 5269 | 0 | keep | Regex features the `regex` crate lacks (7); String offsets and slicing (1) |
| 2 | `apps/frontend/src/components/settings/` | keep | 1407 | 0 | keep | String offsets and slicing (3); Async and promises (53) |
| 3 | `apps/frontend/src/app/(app)/(site)/` | keep | 8 | 98 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(extension)/modal/` | keep | 9 | 98 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(provider)/provider/add/` | keep | 5 | 98 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/integrations/connect/[token]/` | keep | 10 | 96 | keep | Async and promises (2) |
| 3 | `apps/frontend/src/app/(app)/(site)/analytics/` | keep | 11 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/(site)/automations/` | keep | 16 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/(site)/billing/` | keep | 15 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/(site)/billing/lifetime/` | keep | 11 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/(site)/launches/` | keep | 11 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/(site)/media/` | keep | 10 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/auth/activate/` | keep | 13 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/auth/activate/[code]/` | keep | 13 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/auth/forgot/` | keep | 11 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/auth/login/` | keep | 11 | 94 | keep | Async and promises (1) |
| 3 | `apps/frontend/src/app/(app)/(preview)/review-ask/[action]/` | keep | 16 | 92 | keep | Async and promises (2) |
| 3 | `apps/frontend/src/app/(app)/(site)/settings/` | keep | 16 | 92 | keep | Async and promises (2) |
| 3 | `apps/frontend/src/app/(app)/auth/forgot/[token]/` | keep | 15 | 92 | keep | Async and promises (2) |
| 3 | `apps/frontend/src/app/(app)/integrations/social/[provider]/` | keep | 19 | 89 | keep | Async and promises (4); Dynamic typing (1) |
| 3 | `apps/frontend/src/app/(app)/(preview)/p/[id]/` | keep | 193 | 80 | keep | Async and promises (7); Dynamic typing (3) |
| 3 | `apps/frontend/src/components/standalone-modal/` | keep | 61 | 79 | keep | Async and promises (6) |
| 3 | `apps/frontend/src/app/(extension)/` | keep | 71 | 74 | keep | State outside the arguments (globals, environment) (32); Async and promises (1) |
| 3 | `apps/frontend/src/app/(provider)/` | keep | 73 | 74 | keep | State outside the arguments (globals, environment) (32); Async and promises (1) |
| 3 | `apps/frontend/src/components/provider-preview/` | keep | 190 | 67 | keep | Callback-shaped APIs (5); Insertion-ordered maps and object keys (3) |
| 3 | `apps/frontend/src/components/launches/comments/` | keep | 370 | 66 | keep | String offsets and slicing (2); Async and promises (16) |
| 3 | `apps/frontend/src/components/oauth/` | keep | 471 | 61 | keep | Async and promises (12); URL and encoding APIs (2) |
| 3 | `apps/frontend/src/app/(app)/` | keep | 118 | 58 | keep | State outside the arguments (globals, environment) (43); Async and promises (2) |
| 3 | `apps/frontend/src/components/analytics/` | keep | 662 | 47 | keep | String offsets and slicing (4); Async and promises (6) |
| 3 | `apps/frontend/src/proxy.ts` | caution | 165 | 47 | napi-rs | String offsets and slicing (4); Date parsing (2) |
| 3 | `apps/frontend/src/components/agents/` | keep | 851 | 22 | keep | Regex features the `regex` crate lacks (1); Async and promises (11) |
| 3 | `apps/frontend/src/components/admin/` | keep | 737 | 17 | keep | Date parsing (10); Intl and locale-aware strings (6) |
| 4 | `apps/frontend/src/app/(extension)/modal/[style]/[platform]/` | keep | 11 | 100 | keep | - |
| 4 | `apps/frontend/src/app/(app)/(site)/admin/errors/` | keep | 15 | 94 | keep | Async and promises (1) |
| 4 | `apps/frontend/src/app/(app)/(site)/admin/stats/` | keep | 15 | 94 | keep | Async and promises (1) |
| 4 | `apps/frontend/src/app/(app)/(site)/agents/[id]/` | keep | 12 | 94 | keep | Async and promises (1) |
| 4 | `apps/frontend/src/app/(app)/(site)/agents/` | keep | 22 | 92 | keep | Async and promises (2) |
| 4 | `apps/frontend/src/app/(app)/oauth/authorize/` | keep | 23 | 91 | keep | Async and promises (3) |
| 4 | `apps/frontend/src/app/(provider)/provider/[p]/` | keep | 90 | 85 | keep | Async and promises (4); Callback-shaped APIs (3) |

### 6. postiz-orchestrator (`apps/orchestrator`, node, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 0 | `apps/orchestrator/src/signals/` | ready | 16 | 94 | napi-rs | - |
| 0 | `apps/orchestrator/src/health.controller.ts` | caution | 32 | 78 | napi-rs | Async and promises (6); State outside the arguments (globals, environment) (5) |
| 3 | `apps/orchestrator/src/activities/` | caution | 861 | 13 | napi-rs | Date parsing (3); Regex features the `regex` crate lacks (2) |
| 4 | `apps/orchestrator/src/app.module.ts` | ready | 36 | 94 | napi-rs | - |
| 4 | `apps/orchestrator/src/workflows/post-workflows/` | caution | 5230 | 0 | napi-rs | Async and promises (476); Dynamic typing (14) |
| 5 | `apps/orchestrator/src/main.ts` | ready | 18 | 85 | napi-rs | Async and promises (3); State outside the arguments (globals, environment) (1) |
| 5 | `apps/orchestrator/src/workflows/` | caution | 802 | 44 | napi-rs | Date parsing (1); Async and promises (93) |

### 7. @postiz/node (`apps/sdk`, node, 0 test files)

| Wave | Unit | Status | Lines | Readiness | Bridge | Main risks |
| ---: | --- | --- | ---: | ---: | --- | --- |
| 3 | `apps/sdk/src/index.ts` | ready | 85 | 84 | napi-rs | Async and promises (8); Dynamic typing (1) |

## npm dependencies

| Package | Units | Rust | Fit | Note |
| --- | ---: | --- | --- | --- |
| `@nestjs/common` | 54 | ? | unknown |  |
| `class-validator` | 28 | ? | unknown |  |
| `class-transformer` | 17 | ? | unknown |  |
| `@nestjs/core` | 14 | ? | unknown |  |
| `nestjs-temporal-core` | 11 | ? | unknown |  |
| `@temporalio/common` | 10 | ? | unknown |  |
| `@sentry/nestjs` | 5 | ? | unknown |  |
| `striptags` | 4 | ? | unknown |  |
| `@mastra/core` | 3 | ? | unknown |  |
| `@nestjs/swagger` | 3 | ? | unknown |  |
| `@nestjs/throttler` | 3 | ? | unknown |  |
| `@temporalio/workflow` | 3 | ? | unknown |  |
| `class-validator-jsonschema` | 3 | ? | unknown |  |
| `mime` | 3 | ? | unknown |  |
| `nestjs-command` | 3 | ? | unknown |  |
| `next` | 3 | ? | unknown |  |
| `reflect-metadata` | 3 | ? | unknown |  |
| `@langchain/core` | 2 | ? | unknown |  |
| `@langchain/langgraph` | 2 | ? | unknown |  |
| `@langchain/openai` | 2 | ? | unknown |  |
| `@nestjs/platform-express` | 2 | ? | unknown |  |
| `@neynar/nodejs-sdk` | 2 | ? | unknown |  |
| `@temporalio/activity` | 2 | ? | unknown |  |
| `@temporalio/client` | 2 | ? | unknown |  |
| `googleapis` | 2 | ? | unknown |  |
| `jsdom` | 2 | ? | unknown |  |
| `mime-types` | 2 | ? | unknown |  |
| `@ag-ui/mastra` | 1 | ? | unknown |  |
| `@ai-sdk/openai` | 1 | ? | unknown |  |
| `@atproto/api` | 1 | ? | unknown |  |
| `@aws-sdk/client-kms` | 1 | ? | unknown |  |
| `@aws-sdk/client-s3` | 1 | ? | unknown |  |
| `@aws-sdk/client-sesv2` | 1 | ? | unknown |  |
| `@aws-sdk/lib-storage` | 1 | ? | unknown |  |
| `@aws-sdk/s3-request-presigner` | 1 | ? | unknown |  |
| `@casl/ability` | 1 | ? | unknown |  |
| `@copilotkit/runtime` | 1 | ? | unknown |  |
| `@gitroom/react` | 1 | ? | unknown |  |
| `@langchain/tavily` | 1 | ? | unknown |  |
| `@mastra/mcp` | 1 | ? | unknown |  |
| `@mastra/memory` | 1 | ? | unknown |  |
| `@mastra/pg` | 1 | ? | unknown |  |
| `@modelcontextprotocol/sdk` | 1 | ? | unknown |  |
| `@nest-lab/throttler-storage-redis` | 1 | ? | unknown |  |
| `@nx/jest` | 1 | ? | unknown |  |
| `@sentry/nextjs` | 1 | ? | unknown |  |
| `@sentry/profiling-node` | 1 | ? | unknown |  |
| `@sentry/react` | 1 | ? | unknown |  |
| `@temporalio/worker` | 1 | ? | unknown |  |
| `accept-language` | 1 | ? | unknown |  |
| `bs58` | 1 | ? | unknown |  |
| `cookie-parser` | 1 | ? | unknown |  |
| `evp_bytestokey` | 1 | ? | unknown |  |
| `file-type` | 1 | ? | unknown |  |
| `form-data` | 1 | ? | unknown |  |
| `google-auth-library` | 1 | ? | unknown |  |
| `image-to-pdf` | 1 | ? | unknown |  |
| `json-to-graphql-query` | 1 | ? | unknown |  |
| `music-metadata` | 1 | ? | unknown |  |
| `nestjs-real-ip` | 1 | ? | unknown |  |
| `node-telegram-bot-api` | 1 | ? | unknown |  |
| `nodemailer` | 1 | ? | unknown |  |
| `nostr-tools` | 1 | ? | unknown |  |
| `openai` | 1 | ? | unknown |  |
| `parse5` | 1 | ? | unknown |  |
| `qrcode` | 1 | ? | unknown |  |
| `resend` | 1 | ? | unknown |  |
| `rss-parser` | 1 | ? | unknown |  |
| `slugify` | 1 | ? | unknown |  |
| `source-map-support` | 1 | ? | unknown |  |
| `stripe` | 1 | ? | unknown |  |
| `tldts` | 1 | ? | unknown |  |
| `tweetnacl` | 1 | ? | unknown |  |
| `twitter-api-v2` | 1 | ? | unknown |  |
| `viem` | 1 | ? | unknown |  |
| `@prisma/client` | 29 | sqlx, diesel, sea-orm | partial | an ORM's dynamic queries need redesign |
| `dayjs` | 20 | jiff | partial | Format tokens, lenient non-ISO parsing, locales and (moment, dayjs) mutability differ from jiff: port the calls you use and test them. |
| `lodash` | 14 | std, itertools | partial | Only the simple helpers have a std counterpart; merge, get, template, debounce and isEqual have none. |
| `express` | 12 | axum | partial | Middleware ports by hand. |
| `zod` | 5 | serde, garde | partial | Schemas become types plus validation; error messages will differ. |
| `multer` | 1 | multer | partial | parses multipart bodies (axum's Multipart wraps it); storing the files is up to the handler |
| `yup` | 1 | serde, garde | partial | Schemas become types plus validation; error messages will differ. |
| `uuid` | 6 | uuid, nanoid | good |  |
| `axios` | 3 | reqwest | good |  |
| `jsonwebtoken` | 3 | jsonwebtoken | good |  |
| `sharp` | 3 | image | good |  |
| `p-limit` | 2 | tokio::sync::Semaphore | good |  |
| `bcrypt` | 1 | argon2, bcrypt | good |  |
| `compression` | 1 | tower-http | good | middleware moves into the axum layer stack |
| `dotenv` | 1 | dotenvy | good |  |
| `ioredis` | 1 | redis | good |  |
| `node-fetch` | 1 | reqwest | good |  |
| `undici` | 1 | reqwest | good |  |
| `ws` | 1 | tokio-tungstenite | good |  |

## Risk guide

- **String offsets and slicing** (High): Rust slices strings at UTF-8 byte offsets that fall on character boundaries. Convert offsets from the source's indexing units as needed and test with non-ASCII text.
- **Regex features the `regex` crate lacks** (High): Lookaround, backreferences and the `y` flag are not in the `regex` crate. Use `fancy-regex` for those patterns, or rewrite them, and test them on non-ASCII text: `\w`, `\b` and case-insensitive matching differ between engines even where a pattern compiles. JS `/i` without `u` never matches a non-ASCII letter to an ASCII one, Rust `(?i)` does (`ſ` matches `s`, the Kelvin sign `K` matches `k`): write `(?i-u)` or compare with `eq_ignore_ascii_case`.
- **Regexes built at runtime** (High): Patterns come from data or config, in the original language's regex syntax. Rust regex syntax differs, so user-visible behavior can change. Pin it with tests on real patterns.
- **Dynamic code (eval, code built at runtime, computed import)** (High): eval, code built and run at runtime, and computed imports have no Rust equivalent. Keep this part in the original language or replace it with an explicit registry.
- **Dynamic typing** (Medium): Values whose shape is checked at runtime need an explicit Rust enum or `serde_json::Value`.
- **Insertion-ordered maps and object keys** (Medium): JS Map, Set and object keys keep insertion order. `HashMap` does not: use `indexmap` wherever order reaches output. With serde_json's `preserve_order`, `Map::remove` swaps the last key into the hole: use `shift_remove` for JS `delete`. Sort with `js::sort` when a comparator can return NaN: the order then depends on V8's algorithm.
- **Exceptions** (Low): Represent source exceptions with `Result`. Preserve the original exception type and message when errors cross the bridge.
- **Async and promises** (Medium): Promises become futures. Bridge with napi-rs `async fn` or `wasm-bindgen-futures`, or keep the async shell in JS and port the sync core.
- **Generators** (Medium): Lazy generators become iterators, or return a collected Vec across the bridge.
- **Class inheritance** (Medium): Class hierarchies become traits plus composition; `instanceof` checks become enums.
- **Reflection and prototypes** (Medium): Proxy, Reflect, Symbol and prototype tricks need a redesign, not a translation.
- **Callback-shaped APIs** (Medium): Function-typed parameters and methods cross the bridge on every call. Keep boundaries coarse: pass data in, get data out.
- **Number semantics** (Low): JS numbers are f64; bitwise ops truncate to i32; parseInt is lenient. Pick Rust integer types deliberately. Printing differs: `${n}` gives `1e+21`, `1e-7` and `0` for -0 where Rust's `{}` does not, so use `js::number_to_string`. `Math.round` rounds halves up (-2.5 gives -2), Rust's `round` away from zero: use `js::math_round`. `toFixed` rounds exact halves up ((2.5).toFixed(0) is "3"), Rust's `{:.0}` to even.
- **JSON round-trips** (Low): JSON.stringify key order and number formatting must match `serde_json` output if the result is user-visible.
- **Clock and random numbers** (Low): Results that depend on the time or on random numbers differ on every run, so a plain recording cannot pin them down. Record with `record --pin-clock` (TS/JS with the napi bridge, Python): `Date.now()`, `new Date()` and `Math.random` (`time.time`, `datetime.now` and `random`) then return fixed values during record, diff and gate, and the port reads the same ones from `src/port/pinned.rs` (`now_ms()`, `random()`, a documented mulberry32). Or pass the time and the seed in as parameters.
- **Intl and locale-aware strings** (High): `Intl.Segmenter`, `Intl.Collator`, `normalize` and the `toLocale*` methods run on the engine's ICU data. ICU4X (`icu_segmenter`, `icu_collator`, `icu_normalizer`) covers them, but engines still differ at the edges: V8 splits a katakana compound such as "ドラゴンクエスト" with its CJK dictionary where ICU4X keeps it whole. Record CJK, Thai and accented inputs, and list a difference you accept in `known-diffs.jsonl`.
- **Date parsing** (High): `Date.parse` and `new Date(string)` accept implementation-defined formats: V8 takes `Wed, 25 Nov 2026 10:00:00 GMT`, `May 1, 21` and `Wed Sep 1 2021 08:43:51 (Coordinated Universal Time)`, rolls `2026-02-30` over to 2 March, and reads a date-time without a zone in local time. No crate parses the same set. Port the formats the data really holds, and test them with a generator of date strings, not only the recorded cases: dates inside other encodings rarely come out of `record` or `fuzz`.
- **URL and encoding APIs** (Medium): `new URL` and `URLSearchParams` follow the WHATWG URL standard: the `url` crate does too (`host` with a default port dropped, IDNA to Punycode, `query_pairs` for `searchParams`). `atob` validates its input before decoding, `TextDecoder` replaces bad UTF-8 and drops a leading BOM, `btoa` takes Latin-1: port each exactly, and record malformed inputs.
- **State outside the arguments (globals, environment)** (Medium): A function that reads or changes a module, package or global variable, or reads the environment, does not depend on its arguments alone: a port owns a second copy of the variable (other code of the source module no longer sees its changes) and a recording holds this machine's value. `bridge` keeps such an export in the source language; port it together with the state, or pass the state in as a parameter.

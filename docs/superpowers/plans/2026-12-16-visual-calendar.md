# Visual Calendar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the calendar's hour grid and text cards with media covers. The four views become Weeks (A), Month (M1), List (L5) and Day (D3). A post sent to several channels shows as one cover.

**Architecture:** One pure module groups a range's posts into "cover groups". Each group holds the posts that share a `groupId` and a minute. The module also works out each group's worst status and the day and header counts. It is tested with `node --test`. Shared React pieces sit on top of it: the cover, the time line, the stacked platform marks and the preview panel. Each view is its own file. `Calendar.tsx` keeps what it already does well: the header, search, filters, the late notice, drag state and moving posts. It loses `TimeGrid`, `PostCard` and `DayCell`.

**Tech Stack:** React 19, TypeScript (strict), Tailwind 4, date-fns 4, lucide-react, and `node --test` (Node 22 strips types, so tests import `.ts` directly).

**Spec:** The chosen prototypes in `apps/desktop/.impeccable/explore/` are untracked. Open each one in a browser.
- Weeks: `calendar.html#1`
- Month: `calendar-month-list.html#1`
- List: `calendar-month-list.html#10`
- Day: `calendar-day.html#3`

The preview panel's channel list is shown in `calendar-day.html?post=5#3`. The look follows `docs/DESIGN.md`.

## Global Constraints

- **Words on screen:** come from `src/i18n/locales/en.json` through `t()`. `tests/i18n.test.mjs` fails on text written into the code.
- **New or reworded keys:** a new key goes into all 15 catalogues. A key whose English changes gets its translations redone (see `docs/TRANSLATING.md`). Plural texts use `{ "one", "other" }` forms.
- **Status colours:**
  - posted: `st-published`
  - scheduled: `st-scheduled`
  - draft: `st-draft`
  - failed: `st-failed`
  - needs review: `st-review`
  - Use `StatusDot` and `statusLabel` from `components/ui.tsx`.
- **Shapes and motion:**
  - Radii: 6 for covers and chips, 8 for rows, 12 for the sheet.
  - Icons: Lucide at stroke 1.75.
  - Motion: `ease-snap`. Nothing animates under `prefers-reduced-motion`.
- **Channel pane:** it stays open on the calendar, as it is today (`App.tsx` `showChannels`). Do not add a collapse control.
- **Saved view:** stays in `localStorage["posta.calendarView"]` with the values `day | week | month | list`. Only the label of `week` changes, to "Weeks".
- **Mixed groups:** a group whose channels have different statuses shows the worst status on its time line. The failed channel's mark gets a red ring. The cover gets a chip: "{n} of {total} failed".
- **Actions:** only ones that exist in `lib/api.ts`. There is no stored link to a published post, so there is no "View on {platform}" button.
- **Commits:** on branch `dev`, with author email `26541725+trongawesome@users.noreply.github.com`.

## Review Focus

1. **Group with channels at different times** (one channel moved on its own). It shows as two covers, one per time. It must not be one cover with a wrong time. Test: `groupPosts splits a group by minute` (Task 1).
2. **Text-only post** (no media). It shows a white cover with the platform mark and its first lines. It must not be an empty grey box. Test: `coverKind is "text" without media` (Task 1). Also checked on screen in Task 2.
3. **Dragging a group whose channels can't all move** (one channel already posted). The cover is not draggable, and its menu's Move explains why. Test: `groupMovable is false when one post can't move` (Task 1).
4. **A day with 8 or more posts** in Weeks or Month. The time lines stop at the limit and add "+{count} more", which opens that day. The cell must not grow taller than its row. Test: `dayDeck caps lines and counts the rest` (Task 1).
5. **Replies in a thread.** They never become covers. The lead post's cover shows the reply count only in the preview. Test: `groupPosts drops replies` (Task 1).

---

### Task 1: Cover groups (pure logic)

**Files:**
- Create: `apps/desktop/src/lib/coverGroups.ts`
- Test: `apps/desktop/tests/cover-groups.test.mjs`

**Interfaces:**
- Produces, all exported from `coverGroups.ts`. It has no runtime imports, only `import type`.
  ```ts
  export interface CoverGroup {
    key: string;            // `${groupId}@${minute}`
    lead: Post;             // first post of the group, for media and text
    posts: Post[];          // one per channel, in channel order of `channelOrder`
    at: string;             // ISO time shared by the group (publishAt ?? createdAt)
    status: PostStatus;     // worst of posts
    mixed: boolean;         // statuses differ
  }
  export type CoverKind = "image" | "video" | "text";
  export const STATUS_RANK: Record<PostStatus, number>; // failed 0, needs_review 1, publishing 2, draft 3, scheduled 4, published 5
  export function groupPosts(posts: Post[], channelOrder: string[]): CoverGroup[]; // roots only, sorted by `at`
  export function worstStatus(posts: Post[]): PostStatus;
  export function coverKind(p: Post): CoverKind;      // media[0].mime video/* → video; image/* → image; none → text
  export function groupMovable(g: CoverGroup, canMove: (p: Post) => boolean): boolean;
  export function failedCount(g: CoverGroup): number;
  export interface StatusCounts { posted: number; scheduled: number; drafts: number; needYou: number } // needYou = failed + needs_review; counts groups
  export function statusCounts(groups: CoverGroup[]): StatusCounts;
  export function dayDeck(groups: CoverGroup[], max: number): { shown: CoverGroup[]; more: number };
  ```

- [ ] **Step 1: Write the failing tests** in `tests/cover-groups.test.mjs`. Import `../src/lib/coverGroups.ts`, and build posts with a small `post({ ... })` helper.
  - `groupPosts merges channels of one group`: two posts with `groupId: "g"`, the same `publishAt`, and channels `ig` and `fb`. Result: one group with `posts.length === 2`.
  - `groupPosts splits a group by minute`: same `groupId`, `publishAt` 09:00 and 09:30. Result: two groups.
  - `groupPosts drops replies`: a post with `parentId` is not in any group.
  - `groupPosts orders by time, then channel order`: the result is sorted by `at`. The `posts` inside a group follow `channelOrder`.
  - `worstStatus picks failed over published`: `["published","failed"]` gives `"failed"`. `["scheduled","draft"]` gives `"draft"`.
  - Mixed groups: `mixed` is true for published+failed and false for published+published.
  - `coverKind is "text" without media`: `media: []` gives `"text"`. A `video/mp4` gives `"video"`. An `image/jpeg` gives `"image"`.
  - `groupMovable is false when one post can't move`: with `canMove = p => p.status !== "published"` and a group of scheduled+published, the result is false.
  - `failedCount`: published+failed gives 1.
  - `statusCounts counts groups, not posts`: one group of 3 published posts plus one failed post gives `{ posted: 1, scheduled: 0, drafts: 0, needYou: 1 }`. A group of published+failed counts under `needYou` only.
  - `dayDeck caps lines and counts the rest`: 5 groups with `max` 3 give `shown.length === 3` and `more === 2`. 2 groups give `more === 0`.

- [ ] **Step 2: Run the tests to see them fail.**
  Run: `cd apps/desktop && node --test tests/cover-groups.test.mjs`
  Expected: FAIL. The module can't be found.

- [ ] **Step 3: Implement `coverGroups.ts`** with the signatures above.
  - Group with a `Map` keyed by `groupId` and the minute (`Math.floor(Date.parse(at) / 60000)`).
  - Inside a group, sort by `channelOrder.indexOf(channelId)`. Unknown channels go last.

- [ ] **Step 4: Run the tests to see them pass.**
  Run: `cd apps/desktop && node --test tests/cover-groups.test.mjs`
  Expected: all pass. Then run `pnpm test`: all pass, the i18n tests included.

- [ ] **Step 5: Commit.**
  `git add apps/desktop/src/lib/coverGroups.ts apps/desktop/tests/cover-groups.test.mjs`
  `git commit -m "Calendar: group a post's channels into one cover"`

### Task 2: Cover, time line and platform stack

**Files:**
- Create: `apps/desktop/src/components/Cover.tsx`
- Modify: `apps/desktop/src/i18n/locales/*.json`. New keys:
  - `cover.failedOf`: `{ "one": "{count} of {total} failed", "other": "{count} of {total} failed" }`
  - `cover.photos`: `"{count} photos"`, used as the label of the carousel badge
  - `cover.video`: `"Video"`
  - `cover.moreInDay`: `{ "one": "+{count} more", "other": "+{count} more" }`

**Interfaces:**
- Consumes: `CoverGroup`, `coverKind` and `failedCount` (Task 1). Also `MediaThumb`, `StatusDot`, `statusLabel` and `Avatar` from `ui.tsx`, and `PlatformMark` from `lib/platforms`.
- Produces:
  ```tsx
  export function Cover(props: { group: CoverGroup; ratio: "9/16" | "3/4"; caption?: boolean; className?: string }): JSX.Element
  // Media (object-cover) or, for text, a white card: platform mark top-left, first lines of the text (line-clamp-6).
  // Badges: video → play mark top-right; media.length > 1 → count; draft → "Draft" chip top-left; failedCount>0 && mixed → red "failed of" chip.
  // caption → bottom gradient with the first line of text (Weeks only).
  export function PlatformStack(props: { posts: Post[]; size?: number }): JSX.Element
  // Overlapping marks (−4px), white ring; a failed post's mark gets a 1.5px st-failed ring.
  export function TimeLine(props: { group: CoverGroup; active?: boolean; onFocus?: () => void; onOpen: () => void; showPosted?: boolean }): JSX.Element
  // A button: StatusDot(status) · time HH:mm (with "Posted" before it when showPosted and status published and !mixed and one channel) · failed count in st-failed when mixed · PlatformStack at the end. Never wraps (whitespace-nowrap, truncate).
  ```

- [ ] **Step 1: Implement the three components** to match `calendar.html#1`. That page shows the chip, the stacked marks and the red ring on a failed mark. The `aria-label` of `TimeLine` reads `{status}, {time}, {channel names}`, using the existing `calendar.cardLabelChannel` pattern.
- [ ] **Step 2: Add the keys** to `en.json`, then to the other 14 catalogues.
  Run: `cd apps/desktop && pnpm test`
  Expected: pass. Then run `pnpm build`: no type errors.
- [ ] **Step 3: Commit.** Message: `Calendar: cover, time line and stacked platform marks`

### Task 3: Weeks view (A)

**Files:**
- Create: `apps/desktop/src/screens/calendar/WeeksView.tsx`
- Modify: `apps/desktop/src/screens/Calendar.tsx`
  - the `range` memo: `week` now spans 14 days from `startOfWeek(cursor, WEEK)`
  - `step` still moves 1 week
  - the title
  - the render switch
- Modify: locales. New keys: `calendar.thisWeek` "This week", `calendar.nextWeekRow` "Next week", `calendar.weekRange` "{from}–{to}", plurals `calendar.countPosted` "{count} posted", `calendar.countScheduled` "{count} scheduled", `calendar.countDrafts` "{count} draft"/"{count} drafts", `calendar.countNeedYou` "{count} needs you"/"{count} need you", `calendar.openSlot` "Open slot". Changed value: `calendar.viewWeek` "Week" becomes "Weeks", and its translations are redone.

**Interfaces:**
- Consumes: Tasks 1–2. From `Calendar.tsx` it uses `DragCtx`/`useDrag`, `useDropTarget(day, null)` (keeps the time of day) and `canMove`. It takes `slots: FreeSlot[]` from the existing `timeSlotsBetween`.
- Produces:
  - `export function WeeksView(props: { from: Date; groups: CoverGroup[]; slots: FreeSlot[]; loading: boolean; onCompose: (r: ComposerRequest) => void; onOpenDay: (d: Date) => void }): JSX.Element`
  - `export function countsText(c: StatusCounts): string`. It joins the non-zero pieces with " · ": the four `calendar.count*` keys. Day and List use it too.

- [ ] **Step 1: Build the layout.**
  - Two rows. Each starts with a heading ("This week" or "Next week" plus its range) and `countsText` for that week on the right.
  - Below the heading, 7 columns:
    - day label, with today as a filled ink pill
    - the deck: the top cover at `9/16`, with stacked edges behind it when there are 2 or more groups
    - up to 3 `TimeLine`s, then `cover.moreInDay`, which calls `onOpenDay`
  - Hovering or focusing a time line makes its group the top cover.
  - Clicking a cover or a time line opens the composer on `lead.id`.
  - An empty future day shows a dashed "Open slot". It uses the day's first free slot (time and channel) or 09:00, and clicking it calls `onCompose({ at, channelIds })`.
  - Past empty days stay blank.
- [ ] **Step 2: Add drag.** The top cover is draggable when `groupMovable(group, canMove)`. Each column is a drop target.
- [ ] **Step 3: Move the whole group on drop.** Add `useMoveGroup(onError)` to `components/MovePost.tsx`.
  - It calls `api.movePost` for each post of the group.
  - It shows one toast, "Moved to {when}", with an Undo that puts every post back.
  - `useMovePost` stays for single posts.
- [ ] **Step 4: Check it.**
  - Run `pnpm test`, then `pnpm build`. Both must pass.
  - Run `pnpm dev`, open the browser preview (mock data), and screenshot Weeks at 1488×1000 with the channel pane open. Compare it with `calendar.html#1`.
- [ ] **Step 5: Commit.** Message: `Calendar: Weeks view with covers`

### Task 4: Month view (M1)

**Files:**
- Create: `apps/desktop/src/screens/calendar/MonthView.tsx`
- Modify: `apps/desktop/src/screens/Calendar.tsx`. Replace `MonthGrid`/`DayCell`.

**Interfaces:**
- Consumes: Tasks 1–3 (`Cover ratio="3/4"`, `TimeLine`, `dayDeck(groups, 2)`, `useMoveGroup`).
- Produces: `export function MonthView(props: { from: Date; to: Date; month: Date; groups: CoverGroup[]; onCompose; onOpenDay }): JSX.Element`

- [ ] **Step 1: Build the grid.**
  - 7 columns. Each day has a date number (today filled with accent) and, when it has posts, a 3:4 deck with up to 2 time lines and then "+N more".
  - Days outside the month sit at 45% opacity.
  - Future empty days show the slot on hover.
  - The grid scrolls inside the sheet. A cell's height comes from its content, so it never clips.
- [ ] **Step 2: Add drag and drop.** Same as Weeks: drop on a day, keep the time.
- [ ] **Step 3: Check it.** Run `pnpm build`, then take a screenshot of the month of 16 Dec 2026 and compare it with `calendar-month-list.html#1`.
- [ ] **Step 4: Commit.** Message: `Calendar: Month view with covers`

### Task 5: Preview panel

**Files:**
- Create: `apps/desktop/src/components/PostPreview.tsx`
- Modify: locales. New keys:
  - `preview.sentTo`: `{ "one": "Channel", "other": "Sent to {count} channels" }`
  - `preview.postAgain`: "Post again"
  - `preview.duplicate`: "Duplicate"
  - `preview.edit`: "Edit"
  - `preview.move`: "Move"
  - `preview.sendNow`: "Send now"
  - `preview.keepDraft`: "Keep as draft"
  - `preview.open`: "Open"
  - `preview.empty`: "Choose a post to see it here."
  - `preview.replies`: plural, "{count} replies in the thread"

**Interfaces:**
- Consumes: `CoverGroup`, `Cover`, `PlatformStack`, `Avatar`, `api.copyPost`, `api.resolveLate`, `MoveDialog`, `canMove`, `coreMessage` (for `errorCoded`) and `formatDate`.
- Produces: `export function PostPreview(props: { group: CoverGroup | null; replies: number; onCompose: (r: ComposerRequest) => void; onMove: (g: CoverGroup) => void }): JSX.Element`

- [ ] **Step 1: Build the layout**, matching `calendar-day.html?post=5#3`.
  - On the left, the `Cover ratio="9/16"` at 560px tall. It scales down with the panel width (max-height 70vh).
  - On the right:
    - the time, large, with the date and a relative time below it
    - the full text
    - the action row
    - the channel list. One row per post: avatar, channel name, platform, status dot and label, and a row action. A failed row shows its error (`coreMessage(errorCoded) ?? error`) in `st-failed` text below it.
- [ ] **Step 2: Wire the actions to the group's worst status.**
  - Every channel published: "Post again" calls `copyPost(lead.id, { kind: "republish", allChannels: true })`, then opens the composer on the copy. "Duplicate" uses `kind: "duplicate"`.
  - Needs review: "Send now" calls `resolveLate(id, "send")` for each needs-review post. "Keep as draft" uses `"skip"`.
  - Failed: "Edit" opens the lead. "Duplicate". On the failed row, "Open" calls `onCompose({ postId })`.
  - Draft or scheduled: "Edit". "Move" calls `onMove(group)` and is disabled with a title from `cantMoveReason` when it can't move. "Duplicate".
  - Row action on a published row: none. There is no link to it.
- [ ] **Step 3: Check it.** Run `pnpm build`, then `pnpm test`.
- [ ] **Step 4: Commit.** Message: `Calendar: preview panel with each channel's status`

### Task 6: Day view (D3)

**Files:**
- Create: `apps/desktop/src/screens/calendar/DayView.tsx`
- Modify: `apps/desktop/src/screens/Calendar.tsx`. Day renders `DayView`.
- Modify: locales. New keys: `calendar.nowAt` "Now · {time}" and `calendar.usuallyPosts` "{channel} usually posts now".

**Interfaces:**
- Consumes: Tasks 1, 2 and 5, and `FreeSlot[]` from `timeSlotsBetween`.
- Produces: `export function DayView(props: { day: Date; groups: CoverGroup[]; slots: FreeSlot[]; replies: Map<string, Post[]>; onCompose; onMove: (g: CoverGroup) => void }): JSX.Element`

- [ ] **Step 1: Build the left column** (400px).
  - Heading: the day's long date and `countsText`.
  - Rows for groups and free slots, merged in time order.
  - Group row: the time, a 40×71 `Cover`, two lines of text, `StatusDot`, the status label and `PlatformStack`.
  - Slot row: a dashed box with `+`, "Open slot", and `calendar.usuallyPosts` naming the slot's first channel. Clicking it calls `onCompose({ at, channelIds })`.
  - When the day is today, a red "Now · HH:mm" divider sits before the first row after now.
- [ ] **Step 2: Build the right side.** `PostPreview` shows the selected group.
  - On load, the selection is the first group at or after now, or else the last one.
  - The arrow keys ↑ and ↓ move the selection.
  - The selection is kept by `key` when the posts reload.
- [ ] **Step 3: Check it.** Run `pnpm build`, then take a screenshot of Day for today in the mock and compare it with `calendar-day.html#3`.
- [ ] **Step 4: Commit.** Message: `Calendar: Day view as a timeline with preview`

### Task 7: List view (L5)

**Files:**
- Modify: `apps/desktop/src/screens/PostList.tsx`
- Modify: `apps/desktop/src/screens/Calendar.tsx`. The list tabs move from their own bar into the List's left column.

**Interfaces:**
- Consumes: `groupPosts`, `PostPreview` and the row from Task 6. Extract it as `export function GroupRow(props: { group: CoverGroup; time: string; selected: boolean; onSelect: () => void })` in `DayView.tsx`, and reuse it here.
- Produces: `PostList` keeps its props.

- [ ] **Step 1: Build the left column** (400px).
  - Top: the tabs with counts (`All 28 · Scheduled 15 …`). The counts come from `api.queryPosts({ ...tabQuery(tab), rootsOnly: true, limit: 0 })`.
  - Below: day headings ("Today · December 16", using the existing `dayLabel`), then `GroupRow`s.
  - "Show more" and the empty states stay as they are.
  - The groups are built per page with `groupPosts`.
- [ ] **Step 2: Build the right side.** It is `PostPreview` with the same selection rules as Day.
- [ ] **Step 3: Check it.** Run `pnpm build`, then `pnpm test`, then take a screenshot of List and compare it with `calendar-month-list.html#10`.
- [ ] **Step 4: Commit.** Message: `Calendar: List with preview`

### Task 8: Remove the old grid

**Files:**
- Modify: `apps/desktop/src/screens/Calendar.tsx`. Delete these once nothing uses them:
  - `TimeGrid`
  - `HourCell`
  - `PostCard`
  - `ReplyRows`
  - `ReplyDots`
  - `TagDots`
  - `useTagColors`
  - `SlotChip`
  - `MonthGrid`
  - `DayCell`
- Modify: locales. Remove from all 15 catalogues the `calendar.*` keys that no file uses any more. Find them with `grep -rL`.

- [ ] **Step 1: Delete.** Then run `pnpm build`, which shows no unused-symbol errors, and `pnpm test`, which passes.
- [ ] **Step 2: Check all four views.** In the browser preview:
  - Screenshot every view.
  - Drag a scheduled cover to another day in Weeks, then click Undo.
  - Search for a word, and check that the search note and "See every match" still work.
  - Narrow the window to 1100px, and check that the covers shrink and the header stays on one row.
- [ ] **Step 3: Commit.** Message: `Calendar: remove the hour grid`

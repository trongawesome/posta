# Posta's design system

The desktop app's look follows Pond (study: `docs/POND-STUDY.md`). The tokens
live in one place, `apps/desktop/src/index.css`; components use the token
names (`bg-surface`, `text-ink`, `shadow-control` ...) and never fixed colours,
so light and dark both follow from that file.

## Window

- **Title bar**, 48px (macOS only: the native one is hidden by
  `tauri.macos.conf.json`, the traffic lights sit at 18,22). It shows a New post
  button and the page name, and drags the window (`data-tauri-drag-region`).
- **Rail**, 60px: workspace or Posta mark at the top, then Calendar, Media,
  Analytics and Channels, with Settings at the bottom. The current page is a
  white raised tile. A blue dot means something needs you.
- **Sheet**: the page on white, radius 12, hairline edge, inset 8px from the
  window. Panes inside it are split by 1px `line` borders; every pane header
  is 48px (title 14px medium, actions on the right as 28px icon buttons).
- The calendar's sheet starts with the **channel pane** (232px).

## Page grid

One grid for every page, so titles, lists and forms share one left edge.

- **Inset** (`page`, 24px): left and right of every pane header (`px-page`),
  and on every side of a page's content. Side panes (Settings' sections) put
  their item text on the same 24px line.
- **12 columns** (`grid-12`), 24px gutter (`gap-gutter`), at most 1104px wide
  (`page` utility: the inset plus `max-w`), from the start edge, never
  centred. Children take `col-span-*` and drop to all 12 when the pane is
  narrow (`@container` on the scroller, spans at `@3xl`/`@4xl`).
- **Spans**: a list or a single column takes 12; forms and reading text take
  8 (Settings); a setup screen puts its steps on 7 and its form on 5.
- **Vertical rhythm**: 32px between a page's sections (`gap-section`).
- Exceptions: the calendar and media grid use the full width (media keeps the
  24px inset), and the assistant's conversation stays a centred 720px column.

## Tokens

| | Light | Dark |
|---|---|---|
| window (`side`) | #f7f7f7 | #0c0c0c |
| sheet (`surface`) | #ffffff | #141414 |
| menus, dialogs (`elevated`) | #ffffff | #1c1c1c |
| text: `ink` / `ink-soft` / `muted` / `faint` | #1b1b1b / #393939 / #5f5f5f / #757575 | #eee / #c2c2c2 / #979797 / #808080 |
| `hover` / `selected` | black 4% / 7% | white 5% / 8% |
| `accent` | #0078d6 | #0078d6 |
| `danger` | #e62431 | #e62431 |

- Type: Allo, then Inter, then the system font. Body 13/20, small 12/18,
  pane titles 14, page titles 14 medium.
- Radius: 6 small parts, 8 rows and controls, 10 menus and fields, 12 sheet,
  14 dialogs, full for buttons and segmented controls.
- Shadows: `shadow-sheet` and `shadow-raised` (hairline plus contact shadow) for
  things on the page; `shadow-control` for white buttons; `shadow-menu` and
  `shadow-dialog` only for layers above the page.
- Motion: 150-200ms with `--ease-snap`; nothing moves when reduced motion is on.

## Components

- **Button**: `primary` is the blue pill (one per view), `secondary` is a white
  pill with `shadow-control`, `ghost` is text with a hover fill, and `danger`
  is a red pill used only to confirm a delete.
- **Rows**: 36px, radius 8. The selected row is `bg-selected`, never a coloured bar.
- **Segmented**: a grey pill track with a white raised pill for the choice.
- **Fields**: 36px, radius 10; on focus, an accent border with a soft accent ring.
- **Icons**: Lucide at 16-18px, line 1.75 on Lucide's 24 grid (about 1.2px on
  screen), outline only.

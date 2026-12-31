# Puppeteer design system

Single reference for how UI is built in `src/` (app + `controller/`). Before
adding UI, reuse what is listed here; if something is missing, extend the shared
primitive (or add a token) instead of hand-writing classes in a screen.

Primitives live in `src/components/ui/` and are imported from `@/components/ui`.

## 1. Tokens

### Colors (`src/assets/main.css`)

The default theme is flat **Zinc + Indigo**, tuned for mid-range IPS monitors:
neutral surfaces, one indigo accent, 1px solid borders, no glass and no
shadows on in-page surfaces (shadows only on popovers, menus, toasts, modals).
Dark mode is charcoal (`#151518` sidebar → `#1f1f23` page → `#2e2e34` card →
`#3c3c44` popover), not deep navy, so the tiers stay apart on a panel with
washed-out blacks.

Use the semantic utilities — they follow light/dark mode and the color themes.

| Purpose | Utility | Never |
|---|---|---|
| Page / surface | `bg-background`, `bg-card`, `bg-sidebar`, `bg-muted` | `bg-white`, `bg-slate-*` |
| Text | `text-foreground`, `text-muted-foreground` | `text-gray-*` |
| Brand / selected | `primary` (`bg-primary`, `text-primary`, `bg-primary/15` for a selected row) | `indigo-*` |
| Hover | `bg-accent` (`hover:bg-accent/50` for rows) | |
| Field / outline-button border | `border-input` (`border-border` is the quiet divider for cards and regions) | |
| Floating layer border (menu, popover, modal, tooltip) | `border-popover-border` | `border-border` |
| Error / delete | `destructive` | `red-*` |
| Success / done / connected | `success` | `emerald-*`, `green-*` |
| Warning / pending / overdue-soon | `warning` | `amber-*`, `yellow-*` |
| Info / neutral highlight | `info` | `sky-*`, `blue-*` |

Tinted surfaces use opacity on the same token: `bg-warning/10 border-warning/20 text-warning`.
Solid fills pair with their foreground: `bg-success text-success-foreground`,
`bg-warning text-warning-foreground`, `bg-info text-info-foreground`,
`bg-destructive text-destructive-foreground` (never `text-white` / `text-black`).
Question / plan prompts and the "ok" segment of usage meters use `info` (fixed hue — `primary` changes per color theme and can collide with warning/destructive).

`dark:` variants follow the app's `.dark` class (`@custom-variant dark` in
`main.css`), not the OS setting.

Exceptions (raw palette is OK): `Badge` `info` tone (violet), chart series colors,
calendar event colors, decorations — data-driven palettes, not UI state. Text on a
calendar colour is black or white, picked by `readableTextOn` (`lib/calendar.ts`).

### Status, diff and chart tones

Shared maps: import them instead of picking a colour per screen.

| What | Source | Tones |
|---|---|---|
| Run status | `lib/runStatusTone.ts`: `runStatusTone(status)`, classes from `runStatusTextClass` / `runStatusBgClass` | running (phone: `streaming`) `info` · done `success` · failed (phone: `error`) `destructive` · cancelled `warning` · fetched `tag-violet` · other `muted-foreground` |
| Diff add / delete | `lib/diffTone.ts`: `DIFF_ADD_*` / `DIFF_DEL_*` (row, text, stat, block, gutter, line) | raw emerald / red (data, like chart series), in every diff view and +N / −N count |
| Transcript in-progress | `SubagentPanel.vue` / `SubagentStateIcon.vue` (sub-agent), `StreamToolEntry.vue` (tool, todo) | sub-agent running `info` (same meaning as run status running) · tool / todo working inside the turn `warning`, on purpose: "busy in this turn", not a run state |
| Chart text | `lib/chartTheme.ts` (`chartTheme`), read in a component through `useChartTheme()` (`composables/useChartTheme.ts`) | ticks `--muted-foreground`, grid `--border` at 60%, `--warning`, 13px × text scale; follows dark mode, colour theme and text size |

### Radius

`rounded-sm` (6px) nav items, tabs, chips, dock rows, small icon buttons · `rounded-md`
(8px) inputs and buttons · `rounded` inner chips / segments · `rounded-card` (10px) board
columns, trash groups, schedule blocks · `rounded-lg` (12px) modals, cards & floating
toolbars · `rounded-full` dots, count pills, avatars.

### Typography scale

The body text is 13px / 1.4 (`main.css`, `body`), so an element with no size class is
13px too. `text-2xs`, `text-xs`, `text-sm` and `text-md` are redefined in `main.css` so
nothing renders below 13px — smaller text breaks up on low-density IPS panels. Every
step is multiplied by Settings › General › font size (`--text-scale`).

| Size | Use |
|---|---|
| `text-2xs` (13px / 18px) | the floor: badges, count pills, Button `xs` text, meta lines, hints under fields, list secondary text, segmented controls, banners, kbd hints |
| `text-xs` (13px / 18px) | default UI text: form fields, Button `sm`, list content |
| `text-sm` (13px / 1.4) | list row primary titles, menu items, tabs, body copy |
| `text-md` (14px / 1.4) | the few labels drawn a step larger: sidebar and Settings nav items, the session name, trash group names |
| 15px | page title in `PageHeader` (15px / 21px) and the permission prompt title (`PermissionPrompt`): the mockup's size, written as a scaled arbitrary value (`calc(0.9375rem*var(--text-scale))`); nowhere else |
| `text-base` (16px) | detail-pane title (`DetailHeader`) |
| `text-lg`+ | empty states / About only |

Never use arbitrary sizes (`text-[11px]`, `text-[13px]`…): pick a step from the
table. Weights: 400 body, 500 labels/badges, 600 titles — no 300.

### Icons (lucide)

| Context | Size | Stroke (set by CSS) |
|---|---|---|
| tiny marks in chips and badges | `h-2.5 w-2.5` | 2 |
| inside Button `xs`, inline meta, inline retry | `h-3 w-3` | 2 |
| inside Button `sm` / `icon-sm` / `icon`, menu items, list rows | `h-3.5 w-3.5` | 1.75 |
| inside Button `md` / `icon-lg`, card actions | `h-4 w-4` | 1.75 |
| other sizes (`h-5`…) | | 1.75 |
| empty states | `h-6 w-6` in a `h-12 w-12 rounded-xl bg-muted` tile (also `h-8`–`h-12`) | 1.5 |
| bold tick of a checkbox / selected row | add class `icon-tick` | 3 |

The stroke comes from the `.lucide` rules in `src/assets/main.css`; never put
`stroke-width` / `:stroke-width` on an icon (it has no effect, and
`iconStroke.test.mjs` fails). Need a different weight? Add a named class there.

## 2. Sizing scale — one height per size, shared by every control

| Size | Height | Button | Input / AppSelect / DatePicker | Icon button |
|---|---|---|---|---|
| `2xs` | 24px `h-6` | `size="2xs"` (only inside a 28px chip) | — | `size="icon-2xs"` |
| — | 28px `h-7` | — | — | `size="icon-xs"` (dense spots only) |
| `xs` | 28px `h-7` | `size="xs"` (13px text) | `size="xs"` | `size="icon-sm"` |
| `sm` | 32px `h-8` | `size="sm"` (default) | `size="sm"` (default) | `size="icon"` (28px, §3) |
| `md` | 36px `h-9` | `size="md"` | `size="md"` | `size="icon-lg"` |

Heights come from `controlHeight` in `controlStyles.ts`. Fields have a 10px side padding; Input `md` is the 36px / 14px search field of the mockup; AppSelect has a `--input` border on a `--card` background and `0 8px 0 10px` padding. Controls placed in the
same row must use the same size, so their edges line up. Never override height
with `class="h-…"` on a shared control.

Input and Textarea take `mono` for code-like values (keys, commands, JSON). Input
`leadingIcon` leaves 32px at the start for a search icon the host draws;
`trailingAction` leaves 32px at the end for a clear button.

## 3. Buttons — which size/variant where

Always `<Button>`; a raw `<button>` is only for non-button-looking hit areas
(a list row, a tab, a checkbox square, an inline text link, a chip's ×).

| Place | Size | Variant |
|---|---|---|
| `PageHeader` actions | `sm` / `icon` | `outline` (primary action `primary`) |
| List sidebar toolbar (next to search) | `icon` | `outline` (`primary` when toggled on, e.g. pin) |
| List sidebar "+ New" | `sm` | `primary` |
| Detail-pane header (`DetailHeader`, Note/Todo/Secret headers): Save, Cancel, More ⋯, Edit, Done, plus the project select / due date / Sessions in that row | `sm` / `icon` (icon 28px, radius 6px — same as the list sidebar toolbar beside it) | Save `primary`, others `outline` |
| `DetailSection` actions (Add, Test…) | `xs` | `outline` |
| Inline row actions (remove a row, clear a field) | `icon-sm` | `destructive-ghost` / `ghost` |
| Dense spots (banner retry, chip ×, folder-header actions, h-8 sub-toolbars) | `icon-xs` | `ghost` / `destructive-ghost` |
| Inside a 28px bordered chip (cache-expiry, limit-resume) | `2xs` / `icon-2xs` | `ghost` |
| Composer model picker: its button and its footer buttons | `chip` (`chip-compact` in a narrow composer) | `outline` (permission footer `ghost`) |
| Composer MCP button (icon only) | `icon` (28px square, chip radius) | `outline` |
| Card hover toolbars | `icon-sm` | `ghost` / `destructive-ghost` |
| Modal / Drawer footer | `sm` | Cancel `ghost`, confirm `primary`, delete `destructive` |
| Empty state CTA | `sm` | `primary` (+ secondary `outline`) |

Toggled icon buttons: `:variant="on ? 'primary' : 'outline'"` + `:aria-pressed` (window Pin: `'primary' : 'ghost'`).
Icon sizes are 28px with a 6px radius; every variant has a 1px transparent border, so heights match across variants.
`ghost` text is `--foreground`. `destructive` stays tinted; `destructive-solid` (solid red) is only for emptying the Trash.
`tinted` (primary tint, bold) is only for the "Turn on in Features" button (`FeatureOffHint`).
`dashed` (outline with a dashed border) is only for the Calendar picker's "+ Add Google account" button.
Every icon-only button needs `:title` and `:aria-label`.
A disabled Button has no pointer events, so a `title` on it alone never shows. A Button whose call
site binds `disabled` (any value, even one that starts `undefined`) and a `title` renders inside a
`span` with the same title, so hovering shows it while disabled. Do not wrap it by hand. The span is
there while enabled too, so toggling never moves or swaps the button. Margin, flex / grid item and
width classes (`ml-auto`, `shrink-0`, `w-full`, `max-w-*`…) go on the span; everything else stays
on the button. A click on the disabled pair goes nowhere: a DropdownMenu trigger or a clickable row
around it does not react. Put position and display classes (`absolute`, `hidden`…) on a parent
element, not on such a Button: they stay on the button, so the span stays in the flow (with
`hidden` on the button, the empty span still takes a flex `gap`).

## 4. Layout patterns

- **Full-page view**: `PageHeader` (h-13, px-6) → optional toolbar strip
  (`border-b border-border/60 px-6 py-2`) → scrolling content.
- **List-detail screen** (Skills, Rules, MCP, Servers, Notes/Todos, Secret
  notes): `listDetail/ListDetailSidebar` (280px) + right pane with
  `listDetail/DetailHeader`, body of `listDetail/DetailSection`s, and
  `listDetail/DetailEmpty` when nothing is selected. Pane shell, folder headers
  and rows come from `listDetail/rowStyles` (card pane, solid divider; 6px rows
  `px-2 py-1.5`, solid `bg-accent` on hover / selection, no dividers between rows).
- **Empty state**: `EmptyState` (48px muted icon tile, 13px semibold title, muted
  hint, actions in the slot; `fill` centres it in a whole page) — never a
  hand-copied block. Set `title-as="h2"` when the empty state is the
  page's main content and stands where a heading would be (vault gate steps).
- **Switchers** (filters, view modes, auth method): `SegmentedControl` — 30px bordered track, 24px segments; `radio` gives a `radiogroup` (Trash search mode).
- **Dropdowns**: `AppSelect` for values, `DropdownMenu` + `DropdownItem` for actions.
  `DropdownItem inset` indents a row under a `DropdownLabel` group heading; the label
  takes its padding from the host menu (§8).
- **Dialogs**: `Modal`, `ConfirmModal`, `PromptModal`, `Drawer` — never a custom overlay.
- **On/off**: `ToggleSwitch` — `size="sm"` in list rows/cards, `size="md"` in
  settings rows; `:checked="'mixed'"` for partially-enabled groups; `indicator` draws
  only the track when the whole row is the `role="switch"` control (a popover option).
  Never a hand-drawn track + knob.
- **Tick boxes**: `Checkbox` (16px, `v-model`; in a `<label>` the text toggles it) —
  `indicator` draws only the box when the whole row is the control (a menu item,
  a permission option), `round` for single choice. Never a hand-drawn box + `Check`.
- **Loading**: `Spinner size="xs|sm|md|lg"` (12 / 14 / 16 / 24px) — never a bare
  `Loader2` + `animate-spin`. `tone="muted|primary|info"` colours it; without `tone`
  it takes the text colour around it. A placeholder while data loads is `Skeleton` (size and
  rounding by class, the lint allows them; its sweep stops under Reduce Motion) —
  never a hand-written `animate-pulse` block (`skeletonPrimitive.test.mjs`).
  Under Reduce Motion `animate-pulse` and `animate-ping` stop at a visible rest
  (`main.css`); `Spinner` keeps turning, it is the loading signal.
- **Status pill**: `Badge` (22px, 4px radius, 1px tone border, transparent fill) / `StatusBadge`; count pill: `CountPill` (see below; `PageHeader`
  draws one for its `count`, and its `#leading` slot holds a back button or page icon).
  `mono` for a code-like value (version, tool name).
- **Key label**: `Kbd` — 20px chip, 12px / 500, 1px `border-border`, 4px radius; the one text size below 13px (Settings search hotkey).
- **Panels**: `Card` — 10px radius, solid `border-border`; `#header` is a 44px
  transparent row (`px-3.5`) with a solid divider. `interactive` when the whole card is
  clickable (hover border `primary/40`).
- **Inline messages**: `Banner tone="destructive|warning|success|info"` (+ `#actions`
  slot for retry/dismiss) — `bg-card` with a solid 1px tone border, `px-3 py-2`;
  never a hand-copied tinted box. `flush` for an edge-to-edge strip under a pane
  header (no radius, bottom border only).

### Forms (FormField)

Every form field is a `FormField` around its control — never a hand-written
`<label>` + `<span class="text-…">` + error `<p>`.

```vue
<!-- Before -->
<label class="block space-y-1"><span class="text-2xs text-muted-foreground">Name</span><Input v-model="name" /></label>
<!-- After -->
<FormField :label="t('…name')" :error="nameError" required><Input v-model="name" /></FormField>
```

- **Anatomy**: label above (`text-xs font-medium text-foreground`, sentence case),
  the control, then one line under it: the `hint` (`text-2xs text-muted-foreground`,
  about one line) or, when set, the `error` in its place (`text-2xs text-destructive`,
  announced through an `aria-live="polite"` region). A longer explanation goes in
  `tip` (an `InfoTip` beside the label), never a paragraph under the field.
- **Wiring**: `Input`, `Textarea`, `AppSelect`, `DatePicker`, `TimePicker` and
  `DateRangePicker` take the field's `id`, `aria-describedby` (hint or error),
  `aria-invalid` and `aria-required` by themselves (`lib/formFieldContext`); outside a
  `FormField` they render as before. A control inside a field needs no `aria-label`;
  a caller one still wins, and a caller `id` / `aria-describedby` is kept (the label
  follows the id, the description is appended).
- **Invalid**: `aria-invalid="true"` turns the border and focus ring `destructive`
  (`fieldBase`, `pickerTrigger`, the `AppSelect` trigger). An error that belongs to
  no field (a failed save) is a `Banner tone="destructive" live` at the form's end.
- **Typed date / time**: an impossible text in `DatePicker` / `TimePicker` shows its
  own error (a polite live region, like `FormField`; while shown, its id is appended to
  the input's `aria-describedby`, after the caller's / field's) and keeps the last good v-model
  value; a form that must not save that value listens to `@invalid-change` (boolean)
  and blocks submit while it is `true` (`calendar/EventEditorModal.vue`). A real date
  outside `DatePicker`'s `min` / `max` gets its own message, the event's second
  argument `outOfRange` is `true`, and the field re-checks it when the bounds move.
- **Required**: `required` adds a `*` (hidden from screen readers; the control's
  `aria-required` carries it).
- **`#aside`**: right end of the label row — a character counter, a link.
- **`#label-prefix`**: a small decorative icon before the label (hidden from screen
  readers, keeps the caller's colour); the label text stays the field's name.
- **`group`**: several controls in one field (a date + a time, a list of rows):
  the label names the group (`role="group"`), no control takes the field id, and
  each keeps its own `aria-label`.
- **Spacing**: label → control 6px and control → message 4px (inside `FormField`);
  field → field 12px (`gap-3`), group → group 20px (`gap-5`). Footer buttons: §3.
- **Placeholder** is never the only name of a field; a field with no visible label
  (a search box) has an `aria-label`.
- **Raw `<input>` / `<textarea>`** only where the control has its own behaviour and
  look: the composer, inline rename, FindBar, the CommandPalette search, the file
  tree filter, OTP. Every other field is `Input` / `Textarea`.
- **Settings**: don't nest a `FormField` in a `SettingsRow` — the row is already
  the field frame (its label names the control).
- Reference forms: `settings/ResponseStyleModal.vue`, the add form of
  `settings/GoogleAccountsSettings.vue`, `calendar/EventEditorModal.vue`.

### Group headings (SectionLabel)

A heading over a group of fields in a form or card is `SectionLabel`:
`text-2xs font-semibold text-muted-foreground`, sentence case, never `uppercase` /
`tracking-*`. `as` sets the heading level (default `h3`); `#actions` holds a small
button on the right. Under a Modal title or a `SettingsSectionHead` (both `h3`) pass
`as="h4"`. Settings section titles stay `SettingsSectionHead`; headings inside a menu
stay `DropdownLabel`.

### Other primitives

One row per primitive not covered above; the comment at the top of each file is
its API. A new primitive in `src/components/ui/` gets a row here
(`designSystemCoverage.test.mjs` fails otherwise).

| Primitive | Use when |
|---|---|
| `CountPill` | a number beside a title, tab or sidebar row; `tone` `default` / `warning` / `danger` / `info` / `success` / `primary`, `label` names the count for the tooltip and screen readers; `size="sm"` (16px, grows with the text size) on a sidebar rail icon, the runs dock, the phone tab bar, a group heading or a card header, never a hand-written `h-4` chip |
| `Skeleton` | content is loading and its layout is known: compose blocks that mirror it (icon, text lines, badges); size and rounding by class |
| `Textarea` | multi-line text: Input's look and sizes (§2) plus vertical resize |
| `TimePicker` | a time of day (`HH:mm`, hours and minutes), the partner of `DatePicker`; `invalidChange` reports a typed time that is not valid (Forms, "Typed date / time") |
| `DateRangePicker` | a from–to date range in one trigger (`v-model:from` / `v-model:to`) |
| `CalendarMonth` | inside `DatePicker` only: its month grid, first column follows the locale's week start |
| `ContextMenu` | a menu anchored to a point (right-click); same panel and items as `DropdownMenu` |
| `DropdownSubmenu` | a menu row that opens a menu of its own beside it |
| `DropdownLabel` | a group heading inside a menu or popover (sentence case) |
| `FormField` | the frame of one form field: label, control, hint or error (see Forms above) |
| `SectionLabel` | a heading over a group of fields in a form or card (see Group headings above) |
| `DropdownSeparator` | the divider between groups of items in any menu |
| `InfoTip` | ⓘ beside a label, for an explanation that would otherwise be a paragraph under the field; the `trigger` slot puts it on another control |
| `BetaBadge` | the "Beta" mark of an unfinished screen or setting, with a tip that opens on hover / focus; `tip` swaps the text, `descId` inside a link or button (describes the parent instead of taking focus). Flag a screen in `NAV_ROUTES` / a section in `SETTINGS_SECTIONS` for its sidebar / nav row; in a header or section head put `<BetaBadge />` (don't hand-write a badge) |
| `CollapsibleMessage` | over-long message content: clamps the height behind a fade and a Show more / Show less toggle |
| `ToastHost` | mounted once in `App.vue`; show toasts through `useToast`, never mount another |
| `ImpactConfirmDialog` | mounted once in `App.vue`; before an operation that moves, clears or pauses things across projects, ask through `useImpactConfirm().confirmImpact()` |

## 5. Remote controller (`src/controller/`, phones)

Same tokens (§1), touch-first layout — don't use `PageHeader` / list-detail or
desktop `xs`/`icon-sm` sizes here.

| Piece | Size | Use |
|---|---|---|
| `ControllerHeader` | h-12, px-3, title `text-base font-semibold` | header of every tab/editor |
| `HeaderButton` | 32px, icon `h-4 w-4` | back / refresh / disconnect, plain icon buttons in the composer |
| `FabButton` | 56px round, bottom-right | "+ new" on list tabs |
| `BottomTabBar` | icon `h-5`, label `text-2xs` | tab navigation |
| `SearchField` | full width | top of list tabs |
| Sheets (`ThemeSheet`, `PushSheet`) | scrim `bg-black/50`, `rounded-t-xl` panel | secondary settings |
| List rows | `px-3 py-2.5`, whole row tappable, `border-b border-border/40` | inbox / runs / notes |

Touch targets: ≥ 32px in dense toolbars, ≥ 36px (`Button size="md"`) for decision
buttons, ≥ 44px for a standalone primary action.

## 6. Themes

Palettes live one per file in `src/assets/themes/<id>.css` (imported at the top of `main.css`) and are registered in `src/lib/colorThemes.ts`. Every file defines a `[data-theme='<id>']:not(.dark)` and a `[data-theme='<id>'].dark` block with the full token set; `src/lib/__tests__/themeContrast.test.mjs` enforces WCAG AA on every pair.

A theme changes **colors only**: never radius, font, material or motion, so every component has one look. All palettes follow one rule: each declares its surfaces, text, primary and four status colors; secondary text, `--input`, `--popover-border`, `--border` and the tinted surfaces are derived from the text color until secondary text is ≥ 4.5:1 on every surface (≥ 7:1 in `contrast`), `--input` / `--popover-border` ≥ 3:1, and `--border` a quiet ~1.4:1. A removed palette id is mapped to its replacement in `normalizeColorTheme`.

The agent state (`idle` · `running` · `waiting` · `error` · `done`) shows as a 2px solid strip under the title bar (`components/app/AgentStatusStrip.vue`): transparent / `--info` / `--warning` / `--destructive` / `--success`. It never animates or transitions.

## 7. Checklist for a new screen

1. Layout from §4, primitives from `@/components/ui`.
2. Buttons and controls follow §2–§3; same-row controls share one size.
3. Colors only from §1 tokens; icons per the icon table.
4. i18n keys in both `en` and `vi`; titles/aria-labels on icon buttons.

## 8. Lint: no restyling of primitives

`puppeteer/no-primitive-restyle` (error, `src/**/*.vue` except `src/components/ui/`) reports a static `class` on a primitive tag (anything in `src/components/ui/`, PascalCase or kebab-case) that carries a visual class: `bg-*`, `text-*` colour or size, `border*`, `rounded*`, `shadow*`, `ring*`, padding (`p-`, `px-`, `pt-`, ...), `h-`, `min-h-`, `font-*`, also behind variants (`hover:`, `md:`) or `!`.

Exceptions — these classes are the primitive's API, not a restyle: on `Skeleton`, `h-*`, `min-h-*` and `rounded*` (it has no size or shape of its own); on `Textarea`, `min-h-*` (it has no fixed height, §2: how tall it opens is the host's call, like `rows`); on `DropdownLabel`, padding (it has none; the host menu sets it). Their other visual classes are still reported.

Allowed on a primitive: layout (`m*`, `w-`, `min-w-` / `max-w-`, `flex*`, `grow`, `shrink`, `basis-`, `self-`, `justify-`, `items-`, `gap-`, `order-`, `col-` / `row-`, `hidden`, `sr-only`, `truncate`) and text alignment (`text-left`, `text-center`, `text-wrap`, ...). A dynamic `:class` is not inspected, and native elements and `<component :is>` are never checked.

When you want another look, add a variant or prop to the primitive (§2–§3) instead of a class at the call site.

Offenders that existed when the rule landed are listed per file and token, by count, in `eslint-rules/no-primitive-restyle.baseline.json`; moving one to another line is fine, adding one is an error. The baseline only shrinks: after fixing offenders run `node scripts/eslint-restyle-baseline.mjs` and commit the smaller file, never regenerate it to hide a new one. `node scripts/eslint-restyle-baseline.mjs --check` (a CI step) walks all of `src/` and fails on a new offender or on a stale entry. An editor's ESLint server needs a restart to read a regenerated baseline.

### Forms, headings, spinners

`puppeteer/no-raw-form-chrome` (error, `src/**/*.vue` except `src/components/ui/` and `src/controller/`, whose phone UI has its own touch styles, §5) keeps forms on the primitives above. It reports (classes also behind variants or `!`):

- a native `<label>` with typography (`text-*` size or colour, `font-*`, `uppercase`, `tracking-*`) in its static `class`: a field label is `FormField`'s `label` (Forms); a label that wraps a `Checkbox` or `ToggleSwitch` keeps its text style on an inner `<span>`;
- `uppercase` together with `tracking-wider` / `tracking-widest` on any element: a group heading is `SectionLabel` (sentence case), a tag is `Badge`;
- a `Loader2` / `LoaderCircle` icon (any lucide name or `as` alias, also through `<component :is>`) with `animate-spin`: use `Spinner` while loading (Loading).

The last two also read a `:class`: its string literals and object keys (`:class="{ 'animate-spin': saving }"`, `:class="x ? 'uppercase tracking-wider' : ''"`), together with the static `class`; a label's `:class` is not read for typography. The labels kept when the rule landed (they wrap a `Checkbox` / `ToggleSwitch`, a radio card, a search-field frame, or the inline timeout field of a worktree script row) are counted per file and kind in `eslint-rules/no-raw-form-chrome.baseline.json`, with the same rules as above: the baseline only shrinks (`node scripts/eslint-form-chrome-baseline.mjs` after fixing one), and `node scripts/eslint-form-chrome-baseline.mjs --check` (a CI step) fails on a new offender or a stale entry.

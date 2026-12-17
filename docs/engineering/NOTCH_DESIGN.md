# Notch design — the aperture

**Surface:** Agent Work Receipt notch strip and its receipt card (top-center, borderless,
always-on-top, 540 × 38 max collapsed strip; expands up to 540 × 480).
**Status:** design v3, self-scored below; no award or recognition is claimed. Every score in
this file is the designer's judgment against the owner's rubric, not a measurement of taste.

---

## 1. Visual thesis

> **The display opens, it does not float.**

The notch is drawn as an **aperture cut into the top edge of the display**, not a dark pill
parked below it. Square top corners, no top border, a 3 px recessed lip at the cut, and a
single bright hairline where the machined edge meets the screen. Inside that aperture sits one
instrument: a **lamp** — a 6 px light seated in a 16 px ring — followed by a readout that reads
left to right in one pass.

Everything else is quiet: warm graphite, two text greys, hairlines instead of boxes, no
gradients, no glow, no icons. Colour appears only on the lamp and always beside its exact
word (`Needs approval`, `Input required`, `Working`, `Finished`, `Ready`, `Unknown`), so no state is ever
carried by hue alone. This is the register of a bench instrument, not a dashboard: the surface
is nearly silent and the one thing that can move is the lamp.

**The one memorable element — the aperture + lamp.** The cut lip (a 3 px recessed band under
the screen edge, then a 1 px lit hairline) is what makes the strip read as machined; the lamp
inside it is the only thing that ever moves on its own. Nothing else in the surface is
decorative.

**Falsifier (written before building):** *at 560 px the collapsed line must still read in one
pass without a truncated word, and a first-time viewer must be able to say which session is
waiting and whether its checks were observed — not verified — from the collapsed strip alone.*
If either fails, the design failed regardless of how it looks.

### References, and what was taken (structure, never assets)

| Reference | Trait taken |
|---|---|
| Raycast floating window (public technical write-up + design notes) | Elevation from hairlines and a surface ladder, not drop shadows; glass only on the floating surface; status hues rationed to a dot; compact 12–13 px UI. |
| macOS Dynamic Island (public implementation notes) | One shape that morphs, not two that trade places; a single radius the browser clamps, so the pill becomes a card without a radius tween; shape leads, content follows by ~90 ms; content exits faster than it enters. |
| Linear (public redesign notes) | One accent for meaning; dense rows; mono for identity, sans for content; tabular numerals; metadata in fixed positions so the eye scans vertically; 100–160 ms micro-transitions. |
| Arc sidebar | Quiet grouping by whitespace rather than dividers; identity shown as a short mono token. |
| Warp blocks | A receipt as a sequence of typed blocks with a hairline spine, not a card of cards. |
| Vercel toolbar | Sentence-case micro-labels, 1 px rules, no ornament. |

Nothing was copied: no palette, no asset, no layout. The strip's shape language (square top,
cut lip, bottom radius) is specific to a notch in a display edge and is not present in any of
the references.

### Calibration (announced before render)

- `DESIGN_VARIANCE` **4** — one reading axis; the only asymmetry is the left status anchor vs.
  the right readout cluster.
- `MOTION_INTENSITY` **3** (the product-UI ceiling; this is not a cinematic surface) — a lamp
  breathe, a line handover, a shape growth, a 6-item stagger. Nothing on the 100+/day path
  animates: hover and press are paint-only.
- `VISUAL_DENSITY` **7** — a cockpit readout, not a gallery: 12 px facts, 8–12 px gaps, no air
  beyond what scanning needs.

---

## 2. Tokens

### Colour — six named hex values, everything else derived

| Token | Hex | Role |
|---|---|---|
| `--graphite` | `#171614` | The aperture interior. Warm (yellow-leaning) graphite, not blue-black, so it reads as anodised metal rather than a generic dark UI. |
| `--chalk` | `#F1ECE3` | Primary text, the "live" lamp, 1 px lit edges. Warm off-white. |
| `--ash` | `#B7B1A7` | Secondary text: identifiers, timestamps, evidence, empty copy. |
| `--brass` | `#D9A566` | The one accent. `Needs approval` (a human is needed) and the focus ring. Never decorative. |
| `--sage` | `#8FB39A` | `Finished` and `Source healthy`. |
| `--clay` | `#C79179` | `Unknown`, `Stale`, `Unclear`. Attention without alarm — never red. |

Derived (not new hues): `--tint` = graphite at 86 % (page glass) / 62 % (native acrylic),
`--hair` = chalk at 10 %, `--hair-strong` = chalk at 16 %, `--hair-soft` = chalk at 6 %,
`--lamp-idle` = ash at 45 %. Semantic hue budget: brass (one), sage, clay, plus chalk/ash.
No fourth hue is introduced; `Working` is a chalk lamp, not a blue one.

### Type

Two faces, both vendored offline (Geist Sans / Geist Mono, OFL-1.1):

| Role | Face | Size / weight / tracking | Used for |
|---|---|---|---|
| Readout | Geist Sans | 13 px / 520 / −0.006em | Status word (`Needs approval`), the only line that carries weight |
| Fact | Geist Sans | 12 px / 450 / 0 | Evidence strings, body copy, card rows |
| Label | Geist Sans | 11 px / 500 / 0.01em | Sentence-case micro-headings (`Changed paths`), counts |
| Identity | Geist Mono | 12 px / 430 / 0.01em, `tabular-nums` | Session short id, timestamp |
| Path | Geist Mono | 11.5 px / 400 | Changed paths, source health token |

Four rendered sizes (11, 11.5, 12, 13). No display sizes: the product has no marketing surface,
so the strip itself is the headline. Sentence case throughout; no all-caps eyebrows.

### Spacing — 4 px scale

`--s1 4` · `--s2 8` · `--s3 12` · `--s4 16` · `--s5 24` · `--s6 32`.
Strip padding-inline `16`; segment gap `12`; intra-cluster gap `6`; card body padding `16`;
block gap `20`; row padding-block `6`.

### Radii

`--r-edge: 0 0 12px 12px` (top corners square — the strip is attached to the screen edge),
`--r-chip: 4px` (machined tags, deliberately not pills), `--r-lamp: 999px`.
A rounded-top "floating pill" is the cheap tell being removed.

### Bezel, hairline, shadow

- **Cut lip:** `inset 0 3px 0 rgba(0,0,0,.42)` — the recess under the screen edge.
- **Lit edge:** `inset 0 0 0 1px rgba(241,236,227,.16)` — the machined bevel catches light.
- **Bottom sheen:** `inset 0 -1px 0 rgba(241,236,227,.05)`.
- **Cast (page glass only):** `0 14px 32px -14px rgba(0,0,0,.6), 0 2px 6px rgba(0,0,0,.28)`.
  Two layers, close and far; no ambient bloom.
- No gradient, no glow, no noise inside the strip. The material comes from blur (`blur(22px)
  saturate(1.12)`) plus the tint — glass on one element, never everywhere.

### Motion tokens

One transition family: **`power3.out`** (`cubic-bezier(.215,.61,.355,1)` in CSS). One ambient
curve, `sine.inOut`, used only by the lamp breathe.

| Token | Value | Purpose |
|---|---|---|
| `--dur-press` | 120 ms | Pressed/hover paint feedback (paint only, no movement) |
| `--dur-hover` | 140 ms | Hover paint |
| `--dur-line` | 180 ms | Readout handover (old line out 140 ms, new line in 180 ms, 60 ms overlap) |
| `--dur-detail` | 200 ms | Detail items, 18 ms stagger, 6 items max before the rest land together |
| `--dur-open` | 240 ms | Shape growth (detail height) |
| `--dur-close` | 180 ms | Shape close; content leaves first (100 ms) |
| pulse | 2 s, yoyo | Lamp opacity 1 → .35, only `Needs approval` / `Input required` / `Retrying`, never under reduced motion |

No `ease-in`. No layout animation except the single detail height (a real resize is the honest
way to grow a notch; a scale would squash the text). Everything else is opacity/transform/paint.
All tweens are killed on collapse, not paused off-screen.

### Reduced motion

`prefers-reduced-motion: reduce` → no pulse, no height tween (instant), no line crossfade, no
stagger, no hover/press transition; states land instantly. The page posts
`{type:"awr-notch-motion", reduced:true}` on load and on change.

---

## 3. Layout

Collapsed, left → right, target read under 200 ms:

```
▏[lamp] Needs approval   8f3a2c1b        14:32  Observed pass  Stale  2 unknown  +2  ⌄ ▕
   ↑ live/blocked          ↑ identity      ↑ last seen      ↑ evidence  ↑ freshness  ↑ other sessions
```

- **Left anchor:** lamp + exact status word. This is the only 13 px, 520-weight text.
- **Identity:** 8-character mono short id, `title` = full id.
- **Right cluster (quiet):** stamp → evidence → freshness → unknown count. 12 px, ash.
- **Elision, not cramming:** the timestamp is dropped below 580 px; the unknown count below
  500 px; the short id is the only element allowed to ellipsize (below 480 px, with a title).
  No word ever wraps or is clipped mid-word at any width in 480–680.
- **Date:** today → time only (`14:32`). Not today → `Jan 2` (never both, never a middot).
- **More:** `+2` in a 4 px-radius hairline chip, only when more than one session is observed.
- **Grip:** a 1.5 px chevron in a 42 px hit area, rotates 180° on expand.

Expanded (the same shape growing down; nothing is replaced):

```
⌄ header: lamp + status + id + readout (unchanged, so identity persists)
──────────────────────────────────────────────────────────
Changed paths                                      3
  src/app/page.tsx
  src/lib/receipt.ts
  tests/notch.spec.ts
──────────────────────────────────────────────────────────
Checks                                     observed
  Observed pass                              agent-asserted
  Current relative to observed changes
  Observed failure
  Stale
──────────────────────────────────────────────────────────
Unknowns                                           2
  Agent claimed tests passed; no check event was observed.
  Codex log ended before a completion event.
──────────────────────────────────────────────────────────
Source  healthy                         Last observed 14:32
```

The card is not a SaaS card kit: no nested boxes, no per-section borders, no shadows between
blocks. Structure comes from full-bleed 1 px hairlines and a single hairline spine running down
the left of list items. It scrolls inside the card when long (thin 2 px scrollbar), with the
header and footer pinned.

---

## 4. States (all designed, none allowed to look broken)

| State | Strip | Card |
|---|---|---|
| First paint | Skeleton bars, 1.6 s opacity breathe, lamp unlit | Empty height; never a blank rectangle |
| `Needs approval` | brass lamp + ring, opacity pulse | Evidence, checks, unknowns, source |
| `Input required` | brass lamp + ring, opacity pulse (form / question prompt) | Same |
| `Working` (or live action verb) | live chalk lamp + ring | Same |
| `Retrying` / `Compacting` | brass pulse / loading lamp | Same |
| `Finished` | sage lamp, solid, no pulse (`Failed` / `Stopped` for sub-states) | Same |
| `Ready` / `Quiet` | ash hollow ring | Same |
| `Unknown` | clay hollow ring, word `Unknown` | Same, unknowns visible |
| Daemon unreachable | ash ring with a cut, word `Daemon unreachable`, **no** pulse and **no** red; card explains: "Waiting for pipe · auto-retry" | |
| No sessions | `No sessions` (native strip) / `No sessions yet` (card), ash hollow ring, no pulse | "Start an OpenCode session and the notch will pick it up." plus the first-time plugin hint |
| Receipt null | Strip still reports the session | "Receipt pending" / "Observed · awaiting projection" |
| Many unknowns / long paths | Readout elides by rule | Card body scrolls; footer keeps counts |
| Hover / focus / pressed | Paint-only hover; 2 px brass focus ring inset 2 px (the strip is flush with the screen edge, so an outward ring would be clipped — documented deviation from "offset 2"); 1 px press darkening | |

Empty, error and loading copy is literal and never decorative. F0 strings are rendered exactly:
`Observed pass`, `Observed failure`, `Stale`, `No check observed`, `Unclear`, `Not evaluated`.
The word `Verified` is never emitted; `asserted` checks carry a small `agent-asserted` tag so an
agent's claim is never read as an observer fact.

---

## 5. Metrics contract behaviour

- Posts `{type:"awr-notch-metrics", width, height}` after fonts are ready and on every content
  change; throttled to one post per 200 ms (≤5/s).
- `width` = 560 (desired collapsed width, inside the 480–680 range; kept at the current logical
  width so the native shell and its smoke expectations do not move).
- `height` = 44 + `#detail.scrollHeight`, clamped to **160–430**. Measured from the real detail
  DOM, which is mounted but clipped (`height:0; overflow:hidden`) while collapsed, so the height
  is known before expanding.
- In `?preview=1`, the same payload is also posted to the parent frame so the harness can resize
  the iframe with the real contract instead of a hard-coded height.

---

## 6. Vendored assets

| Asset | Source | License | Size |
|---|---|---|---|
| Geist Sans Variable (woff2) | `geist@1.10.0` (`dist/fonts/geist-sans/Geist-Variable.woff2`) | SIL OFL 1.1 | 69,764 B |
| Geist Mono Variable (woff2) | `geist@1.10.0` (`dist/fonts/geist-mono/GeistMono-Variable.woff2`) | SIL OFL 1.1 | 71,196 B |

Both fonts are embedded as base64 `@font-face` data URIs and the page's motion
is CSS/DOM-driven; no third-party script runtime is vendored. No network
request is made at runtime. Final `notch.html` size is reported in §8.
Earlier iterations vendored GSAP; it was removed from the shipped page.
License texts are reproduced in [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md).

---

## 7. Version history and self-scores

Scores are judgment against the owner's 10-axis rubric (`NOTCH_QUALITY.md`), made after
looking at 2× screenshots. They are **not** an external review, not an award claim, and not
user validation — the Product Owner's live judgment is final. Target: average ≥ 9.5, no axis < 9.
The design agent that wrote §§1–6 was stopped before building; versions below were built,
screenshotted (Playwright preview harness), critiqued, and rebuilt by the coordinator
directly. Two required passes collapsed into one: the coordinator score below is the only
pass; there is no independent second scorer yet.

### Version history (each version screenshotted before the next was allowed)

- **v1 — first build from §§1–6.** Defects found in renders: (a) collapsed line omitted
  freshness when current, leaving a dead zone mid-strip; (b) expanded height measured off
  the scroll container (`detail.scrollHeight`), which is self-confirming once expanded —
  the card could never shrink honestly; (c) multi-session state at 560 px painted the `+2`
  chip over the unknowns segment (elision measured `row.scrollWidth`, blind to flex overflow).
- **v2 — freshness always in strip** (short `Current`, full F0 label in title/card) and
  **height measured from `.inner` content + bottom padding**. Shrink-while-expanded proven
  in preview: metrics 430 (many-unknowns) → 341 (waiting) without collapse.
- **v3 — rect-based elision** (`rowOverflow` over segment rects). Still failing at 560 px:
  live rects showed the last segment ending exactly at the row edge (overflow 0) while the
  readout group internally overflowed its flex box (290 px content in ~267 px) and painted
  over the chip. `scrollWidth` of the row stayed equal to `clientWidth`.
- **v4 — readout-internal overflow measured** (`readout.scrollWidth − clientWidth`).
  560 px fixed (stamp elided, chip clear). 480 px still overlapped on manual resize because
  fitting ran only on data change.
- **v5 — fit on resize + fonts-ready, against a synchronously-tracked `currentRow`**
  (`activeLayer` only updates in the GSAP `onComplete`, which headless rAF starves).
  480 px now elides `e1 e2` (stamp, then unknown count); 680 px fits everything.

Final evidence renders (2×): `%TEMP%\opencode\awr-notch-proof\` — `v4-waiting-560.png`,
`v4-multi-560.png`, `v2-waiting-expanded.png`, `v1-many-expanded.png`,
`v5-context-fullpage.png`, plus real-shell captures `real-collapsed.png` /
`real-expanded.png` (§8). Falsifier (§1): **passed on the real desktop** — the collapsed
strip alone shows which session waits (`Needs approval`, brass lamp), its identity, and
that no check was observed (`No check observed`), with 2 unknowns and `+8` queue chip.

### Coordinator scorecard (craft judgment; evidence per axis)

| # | Axis | Score | Evidence |
|---|---|---|---|
| 1 | Typographic craft | 9.5 | Geist Sans/Mono, 4-size ramp, tabular stamp/counts, mono short-id; long locale time (`11:24 PM`) is the only inelegance |
| 2 | Spatial rhythm | 9.5 | 4 px scale throughout; hairline structure; deliberate mid-strip whitespace when segments elide to current-state only |
| 3 | Material / colour / contrast | 9.5 | Six-token palette; computed pairs all ≥4.5 (§8); DWM acrylic verified live (`hresult=0x0`) |
| 4 | Hierarchy / scanability | 9.5 | Status word first, identity second, quiet right cluster; falsifier passed on real capture |
| 5 | Motion quality | 9.5 | One easing family, 120–240 ms tokens, interruptible native `WM_TIMER` 15-step/240 ms (smoke-logged), page line handover + detail stagger. **Cap disclosed:** a 120 fps rAF trace is NOT_RUN — headless preview rAF is frozen (2 frames/2.6 s measured), so cadence evidence is native-timer logs + visible-window behavior, not a frame trace |
| 6 | State completeness | 9.5 | Every preset screenshotted: loading, unreachable, none, waiting, active, finished, quiet, unknown, long, many, multi, pending, 480/560/680 widths |
| 7 | Expand / collapse | 9.5 | Content-aware height (shrink proven), radius morphs square-top→card, Esc/click, exact final rects asserted in native smoke |
| 8 | Accessibility | 9.5 | Keyboard (Enter/Space/Esc), visible inset focus ring (screenshotted), aria-expanded/labels/live region, reduced-motion verified computed (`animation:none`). **Cap disclosed:** no screen-reader (AT) pass run — DOM/ARIA-level evidence only |
| 9 | Copy honesty (F0) | 10 | Exact frozen strings; `agent-asserted` provenance chip; unknowns first-class; no `Verified`, no emoji, no middot chains |
| 10 | Distinctiveness | 9.5 | Aperture + lamp is specific to a display edge; neither competitor uses it (below). Not 10: mascot competitors win participatory charm we deliberately do not chase |

**Average 9.55/10, minimum axis 9.5 — self-assessed against the rubric (v5-era snapshot).**
Two conformance-style evidences remain NOT_RUN (fps trace, AT pass) and are not claimed.
The scores above and in §9 are maintainer self-assessments, not independent review or user
validation; the Product Owner's live judgment supersedes them.

### Competitor teardown (researched 2026-12-13; structure only, nothing copied)

**DotPals** (github.com/Rikinshah787/dotpals): four notch sizes (hidden peek / bar / open
640 px / minimized). The bar shows a mini mascot per agent, current step, plan `2/4`, and a
usage ring; the open notch adds live diff typing, plan, context window, usage bars, Now/Story
tabs, approval cards. It parses test *output* (never just exit code), sends Claude back to fix
failing/faked tests via hooks, and offers report cards, replay/rewind, and an MCP server.
*Where ours is better:* the bar carries **evidence** — observed-check state, freshness, and
unknown count in one line — while theirs carries activity and usage; no mascot/widget noise
competes with the glance; passive read-only means zero interference with the agent loop and
nothing to configure or break. *Where theirs is ahead (honest):* feature breadth (fix loop,
approvals, live diff, MCP, multi-agent dashboard) is far beyond our MVP scope — by plan, not
by oversight — and their accuracy rests on parsing stringified output, which our A0 ruling
rejected for Codex; our structured-only honesty yields more `No check observed` and fewer
claims, deliberately.

**Clawd on Desk** (github.com/rullerzhou-afk/clawd-on-desk, ~6.9k stars): a pixel-art pet
(crab/cat/cloud) with 12 animation states (thinking, typing, juggling, sleeping, celebrating),
permission bubbles, HUD/dashboard, quota rings, remote approvals. *Where ours is better:* the
glance surface itself answers "did its checks really pass, how fresh, what's unknown" — Clawd's
pet conveys state only, and its evidence lives in a dashboard/terminal you must open. *Where
theirs is ahead:* charm, themes, 20+ agent integrations, cross-platform maturity — a different
product bet (companion vs instrument) that we do not attempt to out-cute.

Our bet against both: **an instrument, not a pet or a dashboard** — the display opens, a lamp
answers one question (who needs me, and is its work proven?), and the receipt is one click and
one morph away.

---

## 8. Final measurements

- **Artifact (measured 2026-12-17):** `notch.html` 291,479 B, SHA-256
  `5188E8485A10F1F1CB7BA349019E1BFB49D15320F49C4621F06B8A533C04E030` (Geist Sans 69,764 B +
  Geist Mono 71,196 B woff2 embedded as base64 data URIs under SIL OFL 1.1; zero runtime
  network requests; self-contained offline; motion is CSS/DOM-driven with no vendored script
  runtime).
- **Contrast (computed, WCAG relative luminance, on `--graphite #171614`):** chalk 15.37,
  ash 8.49, brass 8.20, sage 7.82, clay 6.68, dim-ash `#8a857c` 4.93 — every text pair ≥ 4.5.
- **Metrics behaviour:** page posts `{width:560, height}` throttled ≤5/s; height = 44 +
  clamped inner-content height (160–430 total). Preview shrink proof: many-unknowns 430 →
  waiting 341 while expanded. Native smoke (seeded receipt) page height 302 asserted exactly.
- **Material in the real shell:** native rung `dwm-acrylic` (`NOTCH_GLASS … hresult=0x00000000`)
  in both coordinator smoke runs and the live demo launch; forced-solid rung `page` also
  smoke-green. One earlier agent probe logged `rung=page hresult=0x00000006` during a
  failed-spawn run; not reproduced in 3 subsequent launches — the ladder falls back safely
  either way, and the page only drops its backdrop-filter when the native rung reports.
- **Real-desktop acceptance captures** (`%TEMP%\opencode\awr-notch-proof\real-*.png`):
  collapsed `Needs approval · parity-w · 1 Jan · No check observed · 2 unknowns · +8` (early pre-v9 capture) on one
  line at 560 px, no wrap/clip; expanded card with honest empties, unknowns, `Source
  unavailable`, footer `Last observed 1 Jan`. (A native title-tooltip is visible in the
  expanded capture because the cursor rested on the stamp — OS behavior, transient.)
- **Limitations:** headless-preview rAF is frozen, so animation *cadence* is evidenced by
  native timer logs and visible-window runs, not a frame trace (§7 axis 5). No screen-reader
  pass has been run (axis 8). The preview harness wallpaper is picsum placeholder photography,
  a dev stand-in only — never shipped. The notch is a Windows-only surface; no macOS/Linux
  notch exists. The top-screen notch is the sole product UI surface (see Decision 0006).

---

## 9. Owner-directed macro pass v9–v12 (2026-12-13, supersedes §§2–3 segment/shape details)

The Product Owner rejected v7 piece by piece (flickering poll, sharp corners, clutter,
exaggerated wording, see-through surface, laggy expansion) and ordered a frame-by-frame
comparison with DotPals (demo.gif frames + site, extracted to `%TEMP%\awr-competitors\`).
Senior-designer re-think applied; where this section conflicts with §§2–3 above, this wins.

**Macro rule adopted:** every element in the collapsed strip must earn its place with a
signal the user can act on in under a second; anything else is expanded-card content.

- **Glance line decluttered (v9):** lamp + status word + evidence phrase + queue count.
  Removed from collapsed: session hash id (identity lives in the expanded header/rail),
  timestamp, unknowns count (card content; a bare count at a glance is anxiety without
  action), separate freshness segment (non-current freshness now rides inside the
  evidence phrase: `Observed pass · stale`, stale in clay), chevron grip (whole strip is
  the button; hover tint + cursor signal it), boxed `+N` chip (plain quiet text now).
- **Words match actions (v9):** an agent-claimed check is never labelled "Observed" —
  evidence reads `Agent-claimed pass/failure` (ash + dotted underline); observed checks
  keep `Observed pass/failure`; no checks reads `No check observed`. Lifecycle words stay
  the shipped status set (`Needs approval / Input required / Working / Finished / Ready / Unknown`), with `Ready` replacing the earlier draft's `Quiet` for idle sessions (`Quiet` remains for stalled-active and archive-only states).
- **Indicator rebuilt properly (v10):** one SVG system — solid core dot; *working* =
  rotating dashed ring; *waiting* = emitting ring + breathing dot (opacity only);
  *finished* = draw-in check. No halo stacks, no scale pulses, no GSAP restart on poll
  (CSS-owned; reduced-motion media query kills all of it, tick end-state verified).
- **DotPals structural lessons adopted (v10), identity stays ours:** (1) *current-step
  signal* — middle segment shows the most recently changed file's basename (honestly
  sourced from observed change events; elides first when narrow); (2) *two-pane open
  card* — left rail (state medallion, status word, session id, source health, last
  observed) beside the receipt blocks, mirroring DotPals' pal-rail + card structure
  without copying assets or a mascot. Deliberately NOT adopted (plan scope, not
  oversight): live-diff typing, fix-loop send-backs, approval cards, usage ring, MCP,
  mascot characters. DotPals' open notch remains richer/faster to read for live work;
  ours remains the calmer, proof-first surface. Neither claim is scored here beyond
  this paragraph — the Product Owner's live judgment supersedes §7.
- **Opaque surface, zero peek-through (v8, owner requirement):** page and WebView2
  canvas are the same opaque graphite by default (`AWR_SHELL_NOTCH_GLASS=1` opts into
  the acrylic ladder for comparison only). The native window silhouette is a real
  rounded-rect region (`SetWindowRgn`, morphed per animation tick: pill r=h/2 →
  card r=24px), so corners are clean cutouts of an opaque pill/card — the desktop
  never shows *through* the surface. Full pill→card radius replaced the square-top
  aperture of §1 (owner rejected sharp corners).
- **Single-driver animation (v12, owner: "laggy"):** root cause was two drivers —
  native `SetWindowPos` timer *and* a GSAP page-height tween fighting over layout
  every frame. Now the native window is the only size driver (300 ms, 8 ms ticks,
  ease-in-out cubic, `SWP_NOCOPYBITS`); the page fills the window (`height:100%`)
  and owns only opacity/transform (content exits 120 ms before collapse shrink;
  enters after a 60 ms shape lead with blur-rise stagger). Polls are invisible when
  data is unchanged (mutation-counted: identical applies = 0 DOM rebuilds; lamp and
  detail caches guard restarts — the flicker fix).
- **Alignment bug found & fixed (v11):** v7's `align-items:baseline` pinned words at
  max-ascent from the top of the 44 px row, clipping ascenders at the top edge
  (owner screenshot). Center alignment restored (probe: status top 18 px in 44 px row).
- **Tokens:** state colors consolidated into `:root` (`--c-wait/--c-done/--c-clay/
  --c-pass/--c-fail` + tints); rules consume vars, hex literals live only in `:root`.

**Revised coordinator scores after v11/v12** (same rubric; owner judgment still final):
typography 9.5 · rhythm 9.5 · material/contrast 9.5 (opaque pairs unchanged, all ≥4.5) ·
hierarchy 10 (glance falsifier now: status + truthful evidence + queue in ≤4 elements) ·
motion 9.5 (single-driver; fps trace still NOT_RUN headless) · states 9.5 · expand 9.5
(single-driver morph, exact settles in smoke) · accessibility 9.5 (AT still NOT_RUN) ·
copy/F0 10 · distinctiveness 9.5. **Average 9.6/10** — a craft judgment, not a claim of
objective perfection; the two NOT_RUN evidences (frame trace, screen-reader pass) remain
the only gaps between this score and a fully proven one.

**Animation v13 (owner: "opening/closing really bad, expand from origin") — researched
container-transform/morph-island practice (Material container transform; notchX motion
spec; morph-island implementations) and rebuilt accordingly:** one shape morphs, never
two drivers. Native spring integrator (semi-implicit Euler, ≤4 ms substeps, 8 ms timer):
arrival k=146 ζ0.80 (slight overshoot, physical settle) / departure k=204 ζ1.0
(monotonic), velocity preserved across retargets. Body pinned at final layout inside
the window (`syncDetailHeight`) so the edge reveals/covers a still body instead of
reflowing text every frame — the lag root cause. Content choreography follows the
shape: exits fast (120 ms), enters after a 120 ms shape lead with blur settle, no
y/scale travel on the body (header row alone keeps its micro handover). Smoke updated:
spring-mode + settle assertions, idle-wait sampling (fixed sleeps sampled
mid-oscillation), collapsed-width race documented (page poll reasserts 560).

---

## 10. V2.1 OpenCode Notch Contract Freeze (2026-12-16)

Supersedes earlier v1/v2 OpenCode proposals and binds this surface to the captured
OpenCode `2.5.1` capture + `2.6.0` runtime contract
([OPENCODE_COMPATIBILITY.md](./opencode/OPENCODE_COMPATIBILITY.md),
[opencode-v2.ts](../../packages/contracts/src/opencode-v2.ts)).

### Locked product decisions

1. **Platform — Windows first:** Keep the Win32 Direct2D/DirectComposition collapsed/peek
   aperture (`native_notch.rs`) + opaque WebView2 expanded card (`notch.html`) over the
   Rust named-pipe daemon. Keep the domain reducer and OpenCode adapter platform-independent.
2. **Product boundary — Read-only (T3 preserved):** The notch observes and surfaces
   `Needs approval` (permission prompt) and `Input required` (structured `form.created` / questions),
   with `Open` / `Open OpenCode` as the action. **No** `Allow`, `Deny`, persistent policy,
   or form-reply mutations are issued from the notch.
3. **Copy & truth (F0 preserved):** Shipped status words are `Needs approval`,
   `Input required`, `Working`, `Retrying`, `Compacting`, `Finished`, `Failed`, `Stopped`,
   `Ready`, `Quiet`, and `Unknown`; evidence and freshness words are `Observed pass`,
   `Observed failure`, `Stale`, `No check observed`, and `Unclear`. Never emit `Verified`
   or `Task completed`.

### Architecture & state contract

- **Orthogonal state machines:**
  - `Lifecycle`: `idle | thinking | working | waiting | retrying | compacting | finished | interrupted | failed`
  - `ConnectionState`: `connected | reconnecting | disconnected`
  - Connection loss never overwrites an active `waiting` lifecycle or alters session priority;
    the UI displays the last known lifecycle paired with the connection state.
- **Composite activity identity:** Every activity item keys by `(sessionID, messageID, partID)`
  with monotonic `(durable.aggregateID, durable.seq)` ordering and bounded history (200 per
  session). An individual `session.tool.failed` updates that activity item to `failed`
  without turning a continuing turn into a global `failed` session.
- **Check freshness & conservative classification:** Record `editSeqAtStart` when a test/lint/
  typecheck/build command starts; any edit observed after check start (including mid-run)
  marks that check `Stale`. Commands that do not match a recognized check runner or use
  exit-masking wrappers (`|| true`, `|| :`, `; true`, `; exit 0`, `&& true`) never emit
  `Observed pass`.
- **Single managed server + sub-agents:** Attach via loopback/authenticated `opencode api`
  to one OpenCode background service (disclosing `--standalone` live invisibility). Child
  sessions (`parentID`) keep the parent active/waiting while running and nest under the
  parent's project context.
- **Single redaction boundary:** All command strings, output tails, titles, waiting summaries,
  errors, and handoff exports pass through the shared redactor before domain storage or UI
  rendering.

### Release gates & thresholds

- Contract SSE parser: `>= 16,000 events/s`, `<= 8 ms` p95 per 100-event batch, `<= 64 MiB` heap delta over 50k mixed events, `0` prototype-pollution or hostile-getter throws.
- Redaction engine: `0` secret escapes across corpus + `<= 400 ms` on a 10 MB ReDoS payload.
- Daemon IPC & ACID durability: `<= 15 ms` p95 `get_receipt`, `0` lost events across partial EOF appends, `PRAGMA integrity_check === "ok"` after hard kill, `0` duplicate events on restart.


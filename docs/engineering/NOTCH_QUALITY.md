# Notch Quality Bar — acceptance rubric and proof protocol

**Purpose.** The Product Owner rejected the first notch as "3/10, cheap quality" and
requires agency-level finish with proof, not self-assertion. This file fixes the bar
before review so the claim cannot drift to match whatever was built. A score is a
design judgment, not an award claim and not user validation.

## What "10/10" means here

Ten axes, each scored 1–10 from rendered evidence. **Pass requires average ≥ 9.5 and
no axis below 9.** Anything lower goes back with the specific defect named. Scores
must cite an observable (screenshot region, computed value, DOM/ARIA fact), never a
vibe. Two independent passes are required: the design agent's self-score and the
coordinator's review of the real shell on the real desktop. The lower score wins.

> **Status note (2026-12-17):** the scores recorded in `NOTCH_DESIGN.md` are
> maintainer self-assessments from an iterative build pass. No independent second
> pass, screen-reader (AT) pass, or 120 fps frame trace has been recorded yet;
> treat those scores as unverified self-review until such evidence exists.

Screenshots are captured at 2× device scale and reviewed at 100%: collapsed (waiting,
active, finished), expanded (normal, long unknowns), loading, unreachable, empty,
hover, focus-visible. The browser preview is used for iteration speed; the native
shell is the acceptance surface (glass rung, DPI, topmost strip on the real desktop).

## The ten axes

1. **Typographic craft** — one family pair with clear roles; 13px/12px/11px ramp
   with intentional weights (400/500/600, no synthetic bold); tabular numerals for
   times and counts; mono session id at a slightly muted color; no orphaned
   punctuation, no ellipsis mid-token where a segment can be elided whole; optical
   alignment of the left cluster and right metric cluster.
2. **Spatial rhythm** — 4px base grid; padding and gaps consistent between collapsed
   and expanded; density comfortable at 480–680px width; expanded sections separated
   by rhythm and hairlines, not boxed cards; nothing touching the strip edge.
3. **Material, colour, contrast** — purposeful surface (glass over the desktop or a
   solid rung that still reads as material), hairline border + inset highlight +
   layered shadow with believable light direction; one accent doing semantic work;
   every text pair ≥4.5:1 (computed and listed); unknown/waiting states never
   colour-only.
4. **Hierarchy and scanability** — the status word is the first thing read; session
   identity second; metrics quiet; `+N more` visible but subordinate; the eye lands
   left-to-right without hunting; expanded card's first 3 lines tell you if you need
   to read the rest.
5. **Motion quality** — one easing family, durations 120–240ms, opacity/transform
   only (no layout thrash), interruptible, no jump on data change, native resize
   lands exactly, pulse only while active/waiting, reduced-motion renders final
   states instantly. Motion must explain a change (expand = opening, crossfade =
   data swap), never decorate.
6. **State completeness** — loading, unreachable, no sessions, receipt-null, many
   unknowns, long paths/ids, multiple sessions, hover, pressed, focus, expanded
   scroll. Empty states are calm and literal; failure states never fake data and
   never use alarm colour for a routine disconnection.
7. **Expand/collapse transition** — feels like the notch opening, not a card
   appearing; radius and shadow evolve coherently; content fades/rises once; no
   clipped text at any intermediate height; scroll position resets on collapse;
   Esc/click both work; focus stays sane.
8. **Accessibility** — keyboard operable (Enter/Space/Escape), visible focus ring,
   aria-expanded, button semantics, tooltips as supplements not sole labels, text
   scaling respected, contrast per axis 3, reduced-motion handshake honored.
9. **Copy and honesty (F0)** — exact frozen vocabulary; `No check observed` never
   softened into an implied pass; provenance visible where a check exists
   (observed vs reported); unknowns counted and listed; no `Verified`, no readiness
   claims; no emoji; abbreviations only where unambiguous.
10. **Distinctiveness** — one memorable, justified idea (e.g., an instrument-grade
    readout, a display-edge notch with a real lamp) executed with restraint; not a
    generic dark pill, not a SaaS card kit, not gradient/glass decoration. Removing
    any element would lose information, not just ornament.

## Automatic failure conditions

- Any banned tell: gradient, glow, emoji, icon font, middot-chained meta string,
  all-caps eyebrow, fake data, rounded-card grid.
- Any F0 violation or invented certainty.
- Strip content that wraps, clips, or truncates mid-token at the shipped width.
- Layout shift when live data changes.
- Reduced-motion path that leaves a pulse or a stuck intermediate size.
- Console window in the shipped launch path; black/broken native glass rung.
- A claim of "10/10" without the scorecard, screenshots, and the coordinator's
  independent pass.

## Evidence pack (stored with the change)

`docs/engineering/NOTCH_DESIGN.md` — concept, tokens, iterations, self-score,
asset licenses, limitations. Screenshot paths under `%TEMP%` for review, plus the
coordinator's native-shell captures. Measured contrast pairs and computed motion
values quoted verbatim. Honest note on any axis capped by the environment
(e.g. acrylic unavailable → page glass judged instead).

---
name: Selo
description: A local mail client on postcard paper where the AI sorts Gmail like a post office, and strong color only ever marks what you can press.
colors:
  paper-ground: "#F4EEE2"
  card-white: "#FFFFFF"
  paper-surface: "#EBE4D6"
  paper-surface-soft: "#F8F4EC"
  paper-border: "#DDD5C6"
  paper-border-strong: "#CBC1AF"
  ink: "#17263A"
  ink-soft: "#4F5D6E"
  ink-muted: "#5E6B7A"
  post-blue: "#1F4E79"
  post-blue-deep: "#183F63"
  post-blue-vivid: "#2F6FAE"
  post-blue-tint: "#DCE7F2"
  post-blue-halo: "#D6E4F3"
  post-blue-selection: "#CFE0F2"
  postmark: "#D2462F"
  postmark-ink: "#8E2616"
  postmark-tint: "#F6D9D2"
  moss: "#2F6B3F"
  moss-tint: "#E4EFE2"
  sepia: "#7A5A2E"
  sepia-tint: "#F1E7D6"
  wine: "#93323E"
  wine-tint: "#F6E1E3"
typography:
  display:
    fontFamily: "DM Serif Display, Georgia, serif"
    fontSize: "28px"
    fontWeight: 400
    lineHeight: 1.15
  headline:
    fontFamily: "DM Serif Display, Georgia, serif"
    fontSize: "24px"
    fontWeight: 400
    lineHeight: 1.25
  title:
    fontFamily: "DM Sans, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 800
    lineHeight: 1.5
  body:
    fontFamily: "DM Sans, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: 1.5
  reading:
    fontFamily: "DM Sans, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: 1.65
  label:
    fontFamily: "DM Sans, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 700
    lineHeight: 1.4
  caption:
    fontFamily: "DM Sans, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 800
    lineHeight: 1.4
    fontFeature: "\"tnum\" 1"
rounded:
  code: "6px"
  segment: "9px"
  control: "12px"
  field: "14px"
  card: "20px"
  panel: "24px"
  pill: "99px"
spacing:
  hair: "2px"
  xs: "4px"
  sm: "8px"
  md: "14px"
  lg: "22px"
  xl: "32px"
components:
  button-primary:
    backgroundColor: "{colors.post-blue}"
    textColor: "{colors.card-white}"
    typography: "{typography.label}"
    rounded: "{rounded.control}"
    padding: "8px 14px"
  button-primary-hover:
    backgroundColor: "{colors.post-blue-deep}"
    textColor: "{colors.card-white}"
  button-secondary:
    backgroundColor: "{colors.card-white}"
    textColor: "{colors.ink}"
    rounded: "{rounded.control}"
    padding: "8px 14px"
  button-secondary-hover:
    backgroundColor: "{colors.paper-surface-soft}"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.ink-soft}"
    rounded: "{rounded.control}"
    padding: "8px 14px"
  button-ghost-hover:
    backgroundColor: "{colors.paper-surface}"
    textColor: "{colors.ink}"
  nav-item:
    backgroundColor: "transparent"
    textColor: "{colors.ink-soft}"
    rounded: "{rounded.control}"
    padding: "8px 12px"
  nav-item-active:
    backgroundColor: "{colors.card-white}"
    textColor: "{colors.ink}"
  card-message:
    backgroundColor: "{colors.card-white}"
    textColor: "{colors.ink}"
    rounded: "{rounded.card}"
    padding: "13px 15px"
  reading-panel:
    backgroundColor: "{colors.card-white}"
    rounded: "{rounded.panel}"
    padding: "22px 32px 32px"
  ai-card:
    backgroundColor: "{colors.paper-surface-soft}"
    textColor: "{colors.ink}"
    rounded: "{rounded.field}"
    padding: "14px 16px"
  filter-pill:
    backgroundColor: "{colors.card-white}"
    textColor: "{colors.ink-soft}"
    typography: "{typography.label}"
    rounded: "{rounded.pill}"
    padding: "5px 12px"
  filter-pill-active:
    backgroundColor: "{colors.ink}"
    textColor: "{colors.paper-ground}"
  tag:
    backgroundColor: "{colors.paper-surface}"
    textColor: "{colors.ink-soft}"
    rounded: "{rounded.pill}"
    padding: "1px 9px"
  tag-pede-acao:
    backgroundColor: "{colors.postmark-tint}"
    textColor: "{colors.postmark-ink}"
  tag-manter:
    backgroundColor: "{colors.moss-tint}"
    textColor: "{colors.moss}"
  tag-arquivar:
    backgroundColor: "{colors.sepia-tint}"
    textColor: "{colors.sepia}"
  tag-lixeira:
    backgroundColor: "{colors.wine-tint}"
    textColor: "{colors.wine}"
  segmented:
    backgroundColor: "{colors.card-white}"
    rounded: "{rounded.control}"
    padding: "3px"
  search-field:
    backgroundColor: "{colors.card-white}"
    textColor: "{colors.ink}"
    rounded: "{rounded.field}"
    padding: "0 12px"
  toast:
    backgroundColor: "{colors.ink}"
    textColor: "{colors.paper-ground}"
    rounded: "{rounded.field}"
    padding: "10px 18px"
---

# Design System: Selo

## Overview

**Creative North Star: "The Post Office Counter"**

Selo is a postage stamp turned into a desk you sit at every morning. The ground is postcard paper (the room), white rounded cards sit on it like letters already sorted, and the only loud color in the whole interface is post-office blue that marks the things you can press. A red postmark appears only where something needs your action. The AI speaks in one plain sentence next to each email, and correcting it is a single tap inside that sentence's card. Nothing is gray, nothing is technical, nothing shouts.

Density is that of a working tool: three columns on desktop (sidebar, card list, reading panel), 14px gutters, 15px body, short sessions done by keyboard and mouse. Warmth comes from color temperature and rounded geometry, never from decoration. The build rejects the gray three-pane client with technical labels; that is the one confirmed anti-reference.

Motion is a soft spring on press: buttons, pills, cards and switches dip slightly and bounce back. The one authored moment is the AI draft revealing itself out of a blur into the compose box.

**Key Characteristics:**
- Paper ground, white cards, paper surfaces; navy ink, never neutral gray.
- One strong color (post blue), reserved for pressable things and small non-text marks.
- Triage state as tinted pills in three muted hues (moss, sepia, wine), plus a postmark-red "pede ação" pill.
- DM Serif Display for titles (the postcard voice), DM Sans for everything else, heavy weights (700/800) for anything you scan.
- Hand-drawn 1.75px stroke icons, round caps and joins.
- Spring press on every tappable surface.

## Colors

A postcard paper palette with one post-office blue for action, a postmark red for what needs you, and three muted hues for what the AI decided.

### Primary
- **Post Blue** (#1F4E79): the fill of every primary button (Responder, Escrever, Criar regra) with white text, link text, checkbox accent, caret, and the icon of the active nav item. It means "press here".
- **Post Blue Deep** (#183F63): hover state of Post Blue fills.
- **Vivid Blue** (#2F6FAE): non-text marks only. The unread dot on a message card, the focus outline, the border of the selected message card and of focused fields, the pulsing "running" dot. Never used for text.
- **Post Blue as text** (#1F4E79): the one place the action color is plain text on paper: the "Rodando" status line in the sidebar mode card (a recorded divergence, not a pattern to extend).
- **Postmark** (#D2462F): the stamp's postmark in the logo. Brand mark only, never in the interface.
- **Blue Halo** (#D6E4F3): the 3px soft ring around a selected card or focused field, always paired with Vivid Blue.
- **Blue Selection** (#CFE0F2): text selection background.

### Secondary
State hues for the AI's three actions, always as a tinted pill (tint background, deep text), never as a solid fill.
- **Moss** (#2F6B3F) on **Moss Tint** (#E4EFE2): manter (keep).
- **Sepia** (#7A5A2E) on **Sepia Tint** (#F1E7D6): arquivar (archive).
- **Wine** (#93323E) on **Wine Tint** (#F6E1E3): lixeira (trash). Wine also fills the mode switch when "Executar" is on, because that mode really touches Gmail.

### Tertiary
- **Postmark Ink** (#8E2616) on **Postmark Tint** (#F6D9D2): the "pede ação" pill. Deliberately not blue, so "needs your action" never competes with "press here".

### Neutral
- **Paper Ground** (#F4EEE2): the app background behind every column; also the text color on dark ink surfaces (toast, active filter pill).
- **Card White** (#FFFFFF): message cards, the reading panel, buttons, inputs, the mode card.
- **Paper Surface** (#EBE4D6): hover fill for nav items and ghost buttons, neutral tags, count badges, avatar circles, hairline dividers inside white panels.
- **Paper Surface Soft** (#F8F4EC): the AI card, the AI request field, the suggestion box, secondary-button hover.
- **Paper Border** (#DDD5C6): default 1px border on buttons, inputs, pills, segmented control.
- **Paper Border Strong** (#CBC1AF): hover border, scrollbar thumb, the dashed edge of an AI suggestion, the switch track when off.
- **Ink** (#17263A): primary text; also the dark fill of the active filter pill, the toast and the task log.
- **Ink Soft** (#4F5D6E): secondary text, inactive nav items, message excerpts.
- **Ink Muted** (#5E6B7A): timestamps, placeholders, field labels, nav group labels, table headers.

### Named Rules
**The Only-Pressable-Is-Loud Rule.** Post Blue fills and Post Blue text appear only on things you can click. Status, labels and decoration take the paper and ink neutrals or a tinted state pill. Vivid Blue is allowed as a small non-text mark (dot, ring, outline). The build carries two divergences that new surfaces should not copy: the Post Blue sparkle glyph on the non-pressable AI card and AI request field, and the Post Blue "Rodando" status line.

**The Tint-Not-Fill Rule.** Triage state is a pale tint with deep same-hue text. No solid green, blue or red blocks anywhere.

**The Paper-and-Ink Rule.** There is no neutral gray. Light neutrals lean toward postcard paper (#F8F4EC to #CBC1AF), dark ones toward navy ink (#17263A to #5E6B7A); secondary text on colored surfaces uses that surface's own hue.

## Typography

**Display Font:** DM Serif Display (with Georgia, serif)
**Body Font:** DM Sans (with system-ui, sans-serif)

**Character:** A postcard serif for the few big titles and a geometric sans for everything else, both self-hosted (`web/fonts/`; DM Sans as a variable font, weights 100 to 1000). In the interface, hierarchy comes from weight jumps (400 body, 700 labels, 800 names); the serif only sets titles and the app name.

### Hierarchy
- **Display** (DM Serif Display 400, 28px, 1.15): titles of the wide screens (Regras, Resumo do dia, Tarefas). The column header (Caixa de entrada) uses the same voice at 26px, the app name at 24px, the summary numbers at 24px.
- **Headline** (DM Serif Display 400, 24px, 1.25, balanced wrap): the subject line at the top of the reading panel.
- **Title** (800, 15px): sender names, card headings, compose title, empty-state headline (17px).
- **Body** (400, 15px, 1.5): interface default.
- **Reading** (400, 15px, 1.65, max 72ch): email bodies and the daily summary.
- **Label** (700, 13–14px): buttons (14px), pills, segmented control, field labels, secondary lines.
- **Caption** (800, 12px, tabular numerals): timestamps, counts, confidence ("95% de certeza"), tags, nav group labels.

### Named Rules
**The Heavy-to-Scan Rule.** Anything the eye scans (names, counts, labels, buttons) is 700 or 800. Regular 400 is reserved for prose you read. The serif is never bold and never below 24px.

**The Tabular Count Rule.** Every number that can change (counts, times, percentages, stats) sets tabular numerals.

## Layout

Desktop is a three-column grid inside a 14px padded frame with 14px gaps: a 248px sidebar, a message column of 360–440px, and a reading panel that takes the rest. Wide screens (Regras, Resumo, Tarefas) collapse to two columns, sidebar plus one large panel whose content tops out at 980px; reading content tops out at 900px.

At 1180px and below the sidebar becomes a 72px icon rail (labels, counts, group labels and the mode card's text hide; the Escrever button becomes an icon) and the list narrows to 320–400px. At 860px and below only one of list or reader shows at a time, with a back button.

Spacing is dense and small-stepped: 4, 6, 8, 10, 12, 14px dominate gaps and padding; 22–36px appear only as the inner padding of the big panels. Message cards stack with 8px between them; nav items with 2px. The sidebar nav fades out at its bottom edge with a 28px mask rather than a hard cut.

## Elevation & Depth

A hybrid: tonal layering (white on paper surface on paper ground) does most of the work, and soft ink-blue shadows lift what is interactive or active. Shadows always carry a vertical offset and blur, tinted with navy ink (rgba(23,38,58,…)), never black.

### Shadow Vocabulary
- **Resting card** (`box-shadow: 0 1px 2px rgba(23,38,58,.05)`): message cards at rest.
- **Lift** (`box-shadow: 0 1px 2px rgba(23,38,58,.06), 0 6px 18px -8px rgba(23,38,58,.14)`): hovered message cards and task tiles, the reading panel, the active nav item, the mode card.
- **High** (`box-shadow: 0 2px 4px rgba(23,38,58,.08), 0 18px 40px -12px rgba(23,38,58,.28)`): the compose box and the toast, things that float above the flow.
- **Blue glow** (`box-shadow: 0 1px 2px rgba(15,40,70,.2), 0 6px 14px -6px rgba(31,78,121,.45)`): primary buttons only.
- **Selection ring** (`box-shadow: 0 0 0 3px #D6E4F3`): selected card and focused search or form field, with a Vivid Blue border.

### Named Rules
**The Lift-Means-Live Rule.** A shadow says "this is active or pressable". Static containers inside the reading panel (conversation letters, rule blocks) use a 1px paper hairline instead.

## Shapes

Soft and generous, graded by size: 6px for inline code and key caps, 9px for the inner segments of a segmented control, 12px for buttons and nav items, 14px for fields, the AI card and the toast, 20px for message cards and the compose box, 24px for the reading panel, full pills (99px) for filters, tags, counts and the switch. Avatars are circles with an initial. Borders are 1px; the AI suggestion box alone uses a dashed border to say "not yet yours".

Icons are authored inline SVG on a 24px grid, drawn at 18px with a 1.75px stroke, round caps and round joins, no fills. The logo is a post-blue postage stamp with a perforated edge on a paper tile, a paper envelope in the middle and a postmark-red ring over the top right corner (`web/marca.svg`).

## Components

### Buttons
Tactile and friendly: heavy label, soft corners, a spring dip on press.
- **Shape:** gently rounded (12px); the sidebar Escrever button is larger (12px padding, 14px radius, centered).
- **Primary:** Post Blue fill, white 14px/700 label, Blue glow shadow, 8px 14px padding, optional 18px leading icon with 7px gap.
- **Secondary:** white fill, paper border, ink label; hover moves to Paper Surface Soft with the strong border.
- **Ghost:** no border, Ink Soft label; hover fills Paper Surface and darkens to Ink. Icon-only variant is a square 8px-padded ghost.
- **Press:** scale to 0.96 in 80ms, release on the spring curve over 350ms. Disabled drops to 45% opacity with no shadow or press.
- **Focus:** 2px Vivid Blue outline, 2px offset, on every focusable element.

### Chips
- **Filter pills:** white with paper border, 13px/700 Ink Soft label and a dimmed tabular count; active pill inverts to an Ink fill with paper text. Press scales to 0.95.
- **Tags:** small 12px/700 pills, no border. Neutral tags (category, "corrigido", attachments) are paper on Ink Soft; state tags use the tint pairs (moss, sepia, wine); "pede ação" uses the postmark pair.

### Cards / Containers
- **Message card:** white, 20px radius, 13px 15px padding, grid of a 38px avatar, sender plus time, subject, a two-line excerpt, then tags. Unread cards set sender and subject in 800, tint the avatar to #DCE7F2 and add an 8px Vivid Blue dot in the corner. Selected cards take the Vivid Blue border plus the halo ring. Press scales to 0.985.
- **Reading panel:** one large white sheet (24px radius, Lift shadow) with a sticky action bar separated by a paper hairline.
- **Conversation letters:** 14px radius, paper hairline, no shadow; collapsed letters show only their header row.
- **Task tiles:** white, paper border, 14px radius, Post Blue icon, lift on hover, scale 0.97 on press.

### Inputs / Fields
- **Search:** white, paper border, 14px radius, muted 18px search icon; focus turns the border Vivid Blue with the Blue Halo ring.
- **Form fields and selects:** white, paper border, 12px radius, 13px/700 text; selects carry a hand-drawn chevron.
- **Compose fields:** borderless rows divided by paper hairlines, a 64px muted label column, the caret in Post Blue.

### Navigation
- **Sidebar items:** 8px 12px, 12px radius, 18px icon with 11px gap, Ink Soft 600 label. Hover fills Paper Surface. Active becomes a white card with the Lift shadow, 800 label and an Post Blue icon. Counts sit in a paper pill.
- **Group labels:** 12px/800 Ink Muted, sentence case, 16px above.
- **Rail mode (≤1180px):** icons only, centered.

### AI Card (signature)
The AI's verdict next to each email. A Paper Surface Soft panel (14px radius, paper border) holding a sparkle glyph (shipped in Post Blue; see the Only-Pressable-Is-Loud Rule), one plain sentence, a smaller Ink Soft reason line, then the correction row indented under the sentence: a segmented control (white track, 3px padding, 9px inner segments; the chosen action lights up in its state tint), a category select, and the confidence as a right-aligned caption.

### Mode Switch
A 44×26px pill track with a white 20px knob that springs 18px across. Off is Paper Border Strong (simulation); on is Wine (execute, it touches Gmail).

### Compose and AI Draft
A white card with the High shadow that enters with a 10px rise over 450ms on the exit curve. The "Sugerir com IA" request field is a Paper Surface Soft pill with a sparkle glyph and a secondary button ("Sugerir com IA" / "Melhorar com IA") at its end. While the AI writes, shimmering paper bars stand in for lines; the suggestion arrives in a dashed box and reveals from a 6px blur over 700ms.

### Loading, Empty, Toast
Skeletons are white blocks with a paper shimmer sweeping across in 1.3s. Empty states center a 17px/800 headline over a short Ink Soft sentence (max 36ch) that says what to do next. The toast is an Ink pill with paper 700 text, rising from 20px below on the spring curve.

## Do's and Don'ts

### Do:
- **Do** put Post Blue (#1F4E79) on the one primary action of each view, with white text and the Blue glow.
- **Do** show triage state as tinted pills: moss for manter, sepia for arquivar, wine for lixeira, postmark for "pede ação".
- **Do** use the spring curve (cubic-bezier(.34,1.4,.64,1)) for press and toggle feedback, and the exit curve (cubic-bezier(.16,1,.3,1)) for entrances.
- **Do** draw new icons on the 24px grid at 1.75px stroke with round caps and joins.
- **Do** lean every neutral toward paper or navy ink and tint every shadow with rgba(23,38,58,…).
- **Do** keep email and summary prose at 15px/1.65 within 72ch.
- **Do** honor reduced motion: all animation and transition collapse to near zero.

### Don't:
- **Don't** use Post Blue or Vivid Blue for text or fills on anything that is not pressable.
- **Don't** fill a surface with solid moss, blue or wine; state is always a tint.
- **Don't** introduce neutral gray, a second typeface, or a system display face.
- **Don't** use Unicode glyphs or emoji as icons.
- **Don't** add shadows to static content inside the reading panel; use a paper hairline.
- **Don't** build the gray three-pane client with technical labels.

# Corral theme catalog v1

[`catalog.json`](catalog.json) is the source for both clients. It contains opaque sRGB `#rrggbb`
colors, not platform tokens. The app embeds it via `model::theme_catalog::catalog()`; Pi imports it
statically via `src/ui/theme-catalog.ts`, including when compiled into a Bun executable. Neither
client needs a file lookup, a project theme, an ambient Pi extension or a daemon request.

## Presets and appearance

| Family | Light preset IDs | Dark preset IDs |
| --- | --- | --- |
| Corral | `corral-light` | `corral-dark`, `corral-contrast` (high contrast) |
| Dracula | — | `dracula-dark` (classic Dracula, not Dracula Pro) |
| Nord | — | `nord-dark` |
| Gruvbox | `gruvbox-light` | `gruvbox-dark` (both based on the upstream medium background) |
| Catppuccin | `catppuccin-latte` | `catppuccin-frappe`, `catppuccin-macchiato`, `catppuccin-mocha` |

Persist the literal ID, not the label or position in a menu. IDs and role keys are stable; a new
incompatible format needs a new catalog version. `appearance` is `light` or `dark`; `contrast`
is independently `normal` or `high`. Upstream families without a shipped light preset do not get
an invented one. Family names and `system` are not preset IDs.

- In fixed mode, use a known ID even if it differs from current OS/terminal appearance. The legacy
  slugs `light`, `dark` and `contrast` resolve as fixed Corral aliases. Keep the app's existing
  *System* preference as a mode, not a preset.
- In System mode, keep separate light and dark slots. A missing, unknown or wrong-appearance ID
  uses the catalog default for that slot (`corral-light` or `corral-dark`). An unknown ID in fixed
  mode uses the same defaults by detected appearance. If appearance cannot be detected, use dark.
  Fallback is for rendering; it does not rewrite stored settings. Use the respective `resolve` and
  `resolve_slot` (Rust) or `resolveTheme` and `resolveThemeSlot` (Pi) helpers.
- Use catalog colors on graphical surfaces and truecolor terminals where both foreground and
  background can be painted. For 256-color, 16-color, mono, `NO_COLOR` or unknown capability, use
  the client terminal's default foreground **and** background, not independently quantized pairs or
  catalog ink on an unknown background. Do not change the selected preset on this account. Use
  reverse video or a visible marker for focus/selection, labels or glyphs for status and review
  cues, `+`/`-` for diff lines, and underline or bold for links and marks where supported. Preserve
  readable plain text and these semantic labels even if no attributes can be emitted.

Pi applies this as follows (`src/ui/appearance.ts`): its Appearance preference stores `dark`, `light`,
`contrast`, a preset ID, or `system`. System uses the terminal's appearance as Pi detects it (reported
background, then colour-scheme report, then `COLORFGBG`); without any of them, dark. Pi reports
`truecolor` or `256color` (from `COLORTERM` and known terminals; `PI_TRUE_COLOR=1` forces truecolor), and a
non-empty `NO_COLOR` counts as `mono`.

## Role contract

| Roles | Usage |
| --- | --- |
| `background`, `surface`, `surface_*` | Canvas, base card, inset, raised, keycap, dialog and user-message backgrounds. |
| `shell_*` | Navigation/chrome with its own text and secondary text, selection fill, rule and focus indicator. Do not use body text roles here. |
| `text`, `secondary_text`, `border`, `border_strong` | Body, secondary or explanatory text, and structural rules. Never use a rule as text ink. |
| `accent`, `on_accent`, `focus`, `selection_background`, `hover_background` | Accent ink or fill (pair with `on_accent` on a solid fill), focus indicator, selected and hovered body surfaces. Never rely on a fill alone to show selection; add a marker or other non-color cue in all modes. Put a focus ring on the surrounding surface, not over solid accent fill; use a contrasting indicator when it must sit on the fill. |
| `success`, `warning`, `error`, `info` and `*_background` | Semantic ink and paired status fills; use a readable label/icon as well. |
| `diff_context`, `diff_added_*`, `diff_removed_*` | Unchanged text on a body surface; added/removed rows use their named pairs. |
| `markdown_*` | Headings, link labels, quotes, bullets, rules and an inline code pair. Quiet reading may use body ink and typographic cues; Colorful uses these accents. |
| `code_background`, `code_text`, `syntax_*` | Fenced code surface and plain-code fallback; language tokens are ink on that surface. |
| `review_*` | Decision, warning, blocker and next-step label ink on body surfaces, not coloring the whole paragraph. |
| `personal_mark_*`, `search_*` | Paired ink and fill for a personal phrase or a search hit. Use each as one pair; do not compose two fills. Explicit search takes precedence over personal marks, and selection may replace both colors with body ink on selection while preserving a non-color cue. |

Packaged RGB contrast only applies to the named foreground/background combinations. Do not blend
alpha, independently dim text, or put reading colors on backgrounds with different roles unless
that rendered pair is checked. `python3 scripts/check_theme_catalog.py` checks the schema,
required roles, references, and WCAG 4.5:1 text contrasts on every supported pairing.

## Appearance preview

[`sample-review.md`](sample-review.md) is the one review both clients' appearance editors preview:
a heading, every review cue, a link, a filename in inline code, a table and a language-tagged fence.
Pi imports it statically (`src/ui/appearance-editor.ts`); the app should embed the same file rather
than its own copy. It is presentation only and never enters a transcript, prompt or copy.

Pi's editor is Settings › Appearance & reading: palette, Quiet/Colorful Markdown, review cues and
personal phrases, with Reset. Changes show at once in the running terminal; Apply writes only the
changed personal preference files, and Cancel (Esc) restores exactly what the terminal showed when
the editor opened. It says rather than hides what a terminal cannot show: no truecolor (palette kept,
terminal colors used, Quiet and Colorful alike, marks underlined) and System following the terminal's
background with Corral Light/Dark (separate System light/dark palettes are app-only).

## Sources and attribution

The named presets are **Corral adaptations**, not pixel-exact upstream editor themes. Base
colors and hues come from the sources below; selection/surface tints and some foreground tones
are adapted for the shared roles and contrast. Ship the accompanying [MIT notices](THEME-NOTICES.txt)
with distributions of these palettes. The Unix release installer keeps the notice beside the runtime
binaries; web builds include it at the site root.

- **Corral:** first-party colors; light, dark and high contrast retain the existing Pi workbench
  appearance colors. The sidebar roles are adapted from the Corral app's `theme.json`. The app draws
  its original `theme.json` until the owner picks a palette (`apps/corral-app/src/model/palette.rs`).
- **Dracula:** [classic Dracula color spec](https://spec.draculatheme.com/), with the [upstream MIT
  notice](https://github.com/dracula/dracula-theme/blob/8d33e5492b56740c4857c5ebe7c5d5ab4040caf1/LICENSE).
- **Nord:** [Nord CSS swatches](https://github.com/nordtheme/nord/blob/1cef71605416a222e57225b544540ce0fcec18d4/src/nord.css)
  and [MIT license](https://github.com/nordtheme/nord/blob/1cef71605416a222e57225b544540ce0fcec18d4/license).
- **Gruvbox:** Pavel Pertsev's [Vim palette](https://github.com/morhetz/gruvbox/blob/ef8864bb42bf244f0295d1c5a403b27e3d139695/colors/gruvbox.vim)
  and [MIT declaration](https://github.com/morhetz/gruvbox/blob/ef8864bb42bf244f0295d1c5a403b27e3d139695/package.json).
- **Catppuccin:** [official flavor values](https://github.com/catppuccin/palette/blob/07d02aa110ef9eb7e7427afca5c73ba9cf7f8ebd/palette.json)
  and [MIT license](https://github.com/catppuccin/palette/blob/07d02aa110ef9eb7e7427afca5c73ba9cf7f8ebd/LICENSE).

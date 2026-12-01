# Appearance and reading themes

Choose a palette for the interface, a Markdown style for reading, and optional marks for review labels and words you want to spot. These are personal display settings. They don't change the daemon or project configuration, send anything to the model, or rewrite a conversation, artifact, or copied reply. The Corral app and Corral Pi don't sync these settings with each other or across devices.

## Corral app

Open **Settings → General → This device → Appearance**. It works without a daemon connection.

- **Theme** picks **System**, **Light**, or **Dark**. System follows the device. **Light palette** and **Dark palette** choose what each appearance looks like; choosing a palette doesn't switch Theme. Leave a slot on **Original** to keep the app's original interface colors.
- **Preview in** temporarily shows the whole app in **Light** or **Dark**, or **As Theme**. Use it to inspect the other slot without saving a Theme change. Leaving General, choosing a Theme, or pressing Apply or Cancel ends the slot preview.
- Set **Markdown**, **Review cues**, and **Personal phrases** beside the review preview. The preview is below the controls on narrow screens. Edits take effect immediately, but **Apply** saves them on this device and **Cancel** restores the previous look and phrases. A Theme choice made during an unapplied edit is part of that edit. Starting the app again before Apply loads the last saved settings. The app's command-palette choices for palettes, Markdown and cues save immediately unless there's already an unapplied edit.

On upgrade, the saved **System/Light/Dark** choice is kept; both palette slots start on Original unless you opt in. If an already stored named preset is unknown or belongs to the other slot, the app draws Corral Light or Corral Dark for that slot without rewriting the preference. To restore defaults, choose **Reset to defaults**, then **Apply** if there's a change: both slots return to Original, Markdown to Quiet, review cues to Show and the phrase list to empty. Reset leaves Theme alone; choose System separately if you want to follow the device again.

## Corral Pi

In the rich workbench, run **`/settings`** (or **F2 → Saved settings…**) and open **Appearance & reading**. Use ↑/↓ to choose a control, ←/→ or Space to change its value, and Enter to open a list or activate a control. In the palette list, ↑/↓ previews and Enter keeps the choice in the draft. Open **Phrases**, choose **Add a phrase**, type it and press Enter. Press Enter on an existing phrase to remove it. **Tab** shows the preview and terminal limits in short panes; ↑/↓ or PgUp/PgDn scrolls, and Tab returns to the controls. Esc goes back from a list or the preview first; Esc from the main controls, or **Cancel**, restores what the workbench showed when the editor opened. **Apply** saves the changes for future Pi sessions under your local user profile. The **F2 → Display** palette choices are just for the running workbench.

Old Pi `dark`, `light` and `contrast` settings still select their corresponding Corral presets. **System** uses Corral Light or Dark from the terminal's reported appearance; when it can't be detected, it uses Dark. An unrecognized saved palette is treated as System without rewriting it. Pi has no separate System palette slots. To restore defaults, select **Reset to defaults** and **Apply**: Corral Dark, Colorful Markdown, review cues on, no personal phrases. Other settings, such as density, are left alone.

## Presets and terminal limits

| Family | Light | Dark |
| --- | --- | --- |
| Corral | Corral Light | Corral Dark, Corral High Contrast |
| Dracula | — | Dracula Dark |
| Nord | — | Nord Dark |
| Gruvbox | Gruvbox Light | Gruvbox Dark |
| Catppuccin | Catppuccin Latte | Catppuccin Frappé, Catppuccin Macchiato, Catppuccin Mocha |

These are Corral adaptations; see the [shared catalog](../../packages/corral-pi/assets/themes/README.md) for preset IDs and attribution. The app draws named RGB palettes on graphical surfaces, but its terminal form uses the terminal's default foreground and background for named presets even in a truecolor terminal. Pi can paint named RGB palettes in truecolor. With reduced colors or `NO_COLOR`, Pi keeps the selected preset but uses the terminal's own foreground and background. Look for bold, underline, reverse video and text labels instead of palette colors. In this mode Quiet and Colorful look alike, and syntax colors aren't available. Terminal support also controls whether hyperlink targets and clipboard requests can be used.

## What gets marked

**Quiet** keeps Markdown subdued; **Colorful** uses more of the palette's accents. Headings, links and code keep their structure. In Pi, where a palette's inline-code colour alone is not readable on both the canvas and your message bubble, Colorful draws inline code in the palette's inline-code colour on its own fill. Language-tagged fences can show syntax roles; unsupported languages still read as plain code. Reading marks are separate from Markdown style.

- **Review cues** mark only `Decision:`, `Warning:`, `Blocker:`, and `Next step:` at the start of a paragraph or list-item paragraph, even when bold. Case doesn't matter; the colon is required. Headings, table cells, and labels in mid-sentence aren't cue starts.
- **Personal phrases** are case-insensitive whole words or phrases, not regular expressions. For example, `gate` matches `Gate` and `gate-check`, not `delegate` or `gate_log`. Interior spaces and punctuation are literal; `a+b` matches `a+b`, not `aab`. Add up to 32 entries, each up to 64 Unicode scalar values after trimming ordinary spaces at both ends. Empty, duplicate, multiline and control-character entries aren't accepted. A cue wins any overlap; among phrases the earliest start wins, then the longest at that start.
- Marks apply to Markdown prose, including headings and table cells for personal phrases. They don't touch link labels or destinations, inline code, fenced code, commands, raw tool output, logs or diffs, and don't cross a line break. In a streaming reply the unfinished block waits until it settles. Pi also leaves the user's own bubble and the agent's thinking unmarked.

Use **Find** above the app conversation (**Ctrl+F** on desktop or terminal) or **Ctrl+Shift+F** in Pi (**Ctrl+F** with its Windows/WSL keymap) to search for a marked word. Selection and search don't edit the mark. **Copy reply** in the app or **`/copy`** in Pi copies the reply as Markdown, not colored text; copying a selection copies the selected text. See the [reading marks contract](../contracts/reading-marks-v1/README.md) for exact Unicode and overlap rules.

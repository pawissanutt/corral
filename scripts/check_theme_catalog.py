#!/usr/bin/env python3
"""Validate the shared app/Pi theme catalog without third-party dependencies."""

import json
import re
import sys
from pathlib import Path

CATALOG = Path(__file__).resolve().parent.parent / "packages/corral-pi/assets/themes/catalog.json"

PRESETS = {
    "corral-light": ("light", "normal"),
    "corral-dark": ("dark", "normal"),
    "corral-contrast": ("dark", "high"),
    "dracula-dark": ("dark", "normal"),
    "nord-dark": ("dark", "normal"),
    "gruvbox-light": ("light", "normal"),
    "gruvbox-dark": ("dark", "normal"),
    "catppuccin-latte": ("light", "normal"),
    "catppuccin-frappe": ("dark", "normal"),
    "catppuccin-macchiato": ("dark", "normal"),
    "catppuccin-mocha": ("dark", "normal"),
}
LEGACY_IDS = {"light": "corral-light", "dark": "corral-dark", "contrast": "corral-contrast"}
TERMINAL_COLORS = {
    "truecolor": "catalog", "256": "terminal-default", "16": "terminal-default",
    "mono": "terminal-default", "unknown": "terminal-default",
}

# Each group describes a Cartesian product of foregrounds and backgrounds.
PAIR_GROUPS = [
    ("text secondary_text accent success warning error info markdown_heading markdown_link "
     "markdown_quote markdown_bullet review_decision review_warning review_blocker "
     "review_next_step diff_context",
     "background surface surface_sunken surface_raised surface_key surface_dialog "
     "surface_user selection_background hover_background"),
    ("shell_text shell_secondary", "shell_background shell_selection"),
    ("on_accent", "accent"),
    ("text secondary_text success", "success_background"),
    ("text secondary_text warning", "warning_background"),
    ("text secondary_text error", "error_background"),
    ("text secondary_text info", "info_background"),
    ("markdown_inline_code_text", "markdown_inline_code_background"),
    ("code_text syntax_comment syntax_keyword syntax_function syntax_variable syntax_string "
     "syntax_number syntax_type syntax_operator syntax_punctuation", "code_background"),
    ("diff_added_text", "diff_added_background"),
    ("diff_removed_text", "diff_removed_background"),
    ("personal_mark_text", "personal_mark_background"),
    ("search_text", "search_background"),
]
PAIRS = [(fg, bg) for foregrounds, backgrounds in PAIR_GROUPS
         for fg in foregrounds.split() for bg in backgrounds.split()]
ROLES = {role for pair in PAIRS for role in pair} | set(
    "border border_strong shell_border focus shell_focus markdown_rule".split()
)
COLOR = re.compile(r"#[0-9a-f]{6}\Z")
ID = re.compile(r"[a-z][a-z0-9]*(?:-[a-z0-9]+)+\Z")


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key!r}")
        result[key] = value
    return result


def luminance(color):
    channels = [int(color[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
              for c in channels]
    return sum(c * weight for c, weight in zip(linear, (0.2126, 0.7152, 0.0722)))


def check_fields(value, expected, path, errors):
    if not isinstance(value, dict):
        errors.append(f"{path}: expected object")
        return False
    for key in sorted(expected - value.keys()):
        errors.append(f"{path}: missing field {key!r}")
    for key in sorted(value.keys() - expected):
        errors.append(f"{path}: unexpected field {key!r}")
    return True


def validate(catalog):
    errors = []
    top = {"version", "defaults", "legacy_ids", "terminal_colors", "presets"}
    if not check_fields(catalog, top, "catalog", errors):
        return errors
    if type(catalog.get("version")) is not int or catalog["version"] != 1:
        errors.append("version: expected integer 1")

    for name, expected in (("legacy_ids", LEGACY_IDS), ("terminal_colors", TERMINAL_COLORS)):
        value = catalog.get(name)
        if check_fields(value, set(expected), name, errors):
            for key, wanted in expected.items():
                if key in value and value[key] != wanted:
                    errors.append(f"{name}.{key}: expected {wanted!r}")

    presets = catalog.get("presets")
    if check_fields(presets, set(PRESETS), "presets", errors):
        for preset_id, preset in presets.items():
            path = f"presets.{preset_id}"
            if not ID.fullmatch(preset_id):
                errors.append(f"{path}: invalid preset ID")
            if not check_fields(preset, {"family", "label", "appearance", "contrast", "roles"},
                                path, errors):
                continue
            if "family" in preset and preset["family"] != preset_id.split("-", 1)[0]:
                errors.append(f"{path}.family: expected ID prefix {preset_id.split('-', 1)[0]!r}")
            if "label" in preset and (not isinstance(preset["label"], str) or not preset["label"].strip()):
                errors.append(f"{path}.label: expected nonempty string")
            if preset_id in PRESETS:
                for key, wanted in zip(("appearance", "contrast"), PRESETS[preset_id]):
                    if key in preset and preset[key] != wanted:
                        errors.append(f"{path}.{key}: expected {wanted!r}")
            else:
                for key, allowed in (("appearance", ("light", "dark")), ("contrast", ("normal", "high"))):
                    if key in preset and preset[key] not in allowed:
                        errors.append(f"{path}.{key}: expected one of {allowed}")
            roles = preset.get("roles")
            if not check_fields(roles, ROLES, f"{path}.roles", errors):
                continue
            valid = {}
            for role, color in roles.items():
                if not isinstance(color, str) or not COLOR.fullmatch(color):
                    errors.append(f"{path}.roles.{role}: expected lowercase #rrggbb")
                else:
                    valid[role] = luminance(color)
            for fg, bg in PAIRS:
                if fg in valid and bg in valid:
                    lighter, darker = max(valid[fg], valid[bg]), min(valid[fg], valid[bg])
                    ratio = (lighter + 0.05) / (darker + 0.05)
                    if ratio < 4.5:
                        errors.append(f"{path}: contrast {fg} on {bg} is {ratio:.3f}:1 (requires >= 4.5:1)")

    defaults = catalog.get("defaults")
    if check_fields(defaults, {"light", "dark"}, "defaults", errors):
        for appearance in ("light", "dark"):
            if appearance not in defaults:
                continue
            preset_id = defaults[appearance]
            if not isinstance(preset_id, str) or preset_id not in PRESETS or PRESETS[preset_id][0] != appearance:
                errors.append(f"defaults.{appearance}: expected an existing {appearance} preset ID")
            elif not isinstance(presets, dict) or preset_id not in presets:
                errors.append(f"defaults.{appearance}: preset {preset_id!r} is missing")
    return errors


def main():
    try:
        with CATALOG.open(encoding="utf-8") as stream:
            catalog = json.load(stream, object_pairs_hook=unique_object)
    except (OSError, UnicodeError, ValueError) as exc:
        print(f"{CATALOG}: {exc}", file=sys.stderr)
        return 1
    errors = validate(catalog)
    if errors:
        print(f"{CATALOG}: {len(errors)} validation error(s):", file=sys.stderr)
        for error in errors:
            print(f"  {error}", file=sys.stderr)
        return 1
    print(f"{CATALOG}: valid ({len(PRESETS)} presets, {len(ROLES)} roles each)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

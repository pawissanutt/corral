import type { BuildSettings, ChildKind } from "../../build/types.ts";

export function delegationFacts(settings: Pick<BuildSettings, "delegation">, allowedKinds: readonly ChildKind[], label = ""): string[] {
  const mode = settings.delegation?.mode ?? "standard";
  const routes = (settings.delegation?.routes ?? []).filter(route => allowedKinds.includes(route.kind));
  const writers = allowedKinds.includes("slice");
  return [
    `## Effective ${label ? `${label} ` : ""}delegation policy`,
    "",
    `Mode: ${mode}`,
    writers
      ? mode === "proactive"
        ? "Scope only enough to settle shared decisions. Dispatch ready independent outputs early in one task call. Use bounded read-only exploration for specific unknowns while doing known work. Give every child an acceptance check and every writer exclusive paths. Keep integration with the parent; use findings as they arrive and wait only when blocked. Keep coupled edits and known-file lookups inline."
        : "Split work into parallel children when there are substantial independent slices with separable files and a clear interface. Use scouts for bounded factual questions; route analytical deliverables by difficulty and required tools."
      : mode === "proactive"
        ? "Dispatch useful independent read-only assignments early and continue work that does not depend on their reports. Keep trivial lookups and integration inline."
        : "Delegate substantial independent read-only assignments when useful; keep trivial lookups and integration inline.",
    "",
    "Ordered routes (first clearly applicable match per assignment):",
    ...(routes.length ? routes.map(({ match, kind, profile, strategy }, index) =>
      `${index + 1}. ${JSON.stringify(match)} → task kind=${kind}, profile=${JSON.stringify(profile)}, strategy=${strategy}`) : ["- None"]),
  ];
}

export function childProfilesContract(settings: Pick<BuildSettings, "profiles" | "defaultChild">,
  allowedKinds: readonly ChildKind[], requireNamedWritersAndReviewers = false): string[] {
  const profiles = settings.profiles.filter(profile => profile.name.trim() && profile.name !== "default");
  const defaultAllowed = !requireNamedWritersAndReviewers || allowedKinds.includes("explore");
  return ["## Child profiles", "",
    ...(requireNamedWritersAndReviewers ? ["Slice and review children require an exact named profile. Continue inline if no named profile can be used."] : []),
    ...(defaultAllowed ? [`- default${requireNamedWritersAndReviewers ? " (explore only)" : ""}: ${settings.defaultChild === undefined
      ? "inherits the parent's launch model and effort" : `uses ${JSON.stringify(settings.defaultChild)}`}`] : []),
    ...(profiles.length ? profiles.map(profile =>
      `- ${profile.name}: ${profile.model}${profile.effort ? `; effort=${profile.effort}` : ""}${profile.description ? `; ${profile.description}` : ""}`)
      : ["No named child profiles are configured."]),
  ];
}

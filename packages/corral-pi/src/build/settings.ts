import { z } from "zod";
import type { ModelChoice } from "../host/config.ts";
import { profileSettings, type ResolvedProfile } from "../host/resolved-profile.ts";
import { buildChildProfiles } from "./profiles.ts";
import { DEFAULT_MAX_PARALLEL, MAX_PARALLEL_LIMIT, type BuildSettings } from "./types.ts";

const Build = z.strictObject({
  max_parallel: z.number().int().min(1).max(MAX_PARALLEL_LIMIT).default(DEFAULT_MAX_PARALLEL),
}).prefault({});

export function readBuildSettings(binding: { readonly workspaceRoot?: string }, profile: ResolvedProfile | null | undefined, parent?: ModelChoice): BuildSettings {
  const result = Build.safeParse(profileSettings(profile).build);
  if (!result.success) {
    const issues = result.error.issues.map(issue => `${["build", ...issue.path].join(".")}: ${issue.message}`);
    throw new Error(`Profile config: ${issues.join("; ")}`);
  }
  const delegation = profile?.config?.delegation;
  return {
    exitPolicy: binding.workspaceRoot ? "review" : "none", maxParallel: result.data.max_parallel,
    profiles: buildChildProfiles(profile, parent),
    delegation: delegation ? { mode: delegation.mode, routes: delegation.routes } : { mode: "standard", routes: [] },
    ...(delegation?.default_child != null ? { defaultChild: delegation.default_child } : {}),
    ...(delegation?.review_child != null ? { reviewChild: delegation.review_child } : {}),
  };
}

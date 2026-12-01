import { modelSettings, qualifiedModel, type ModelChoice } from "../host/config.ts";
import type { ResolvedProfile } from "../host/resolved-profile.ts";
import type { BuildProfile } from "./types.ts";

/** Child configs do not apply to children: the parent's role and config still bound their tools. */
export function buildChildProfiles(profile: ResolvedProfile | null | undefined, parent?: ModelChoice): BuildProfile[] {
  const selector = (choice: ModelChoice) => choice.model.startsWith(`${choice.provider}/`) ? choice.model : `${choice.provider}/${choice.model}`;
  return (profile?.config?.delegation?.children ?? []).map(child => {
    // Until the fleet consumes nullable child models directly, materialize their parent route here.
    const choice = child.model === null ? parent ?? modelSettings({}) : modelSettings({ model: child.model });
    const model = selector(choice);
    const tier = child.service_tier;
    if (!qualifiedModel(model) || (tier !== null && tier !== "default" && (tier !== "priority" || !model.startsWith("openai-codex/")))) {
      throw new Error(`Invalid child profile ${JSON.stringify(child.name)}: expected a supported provider/model and service tier`);
    }
    return { name: child.name, model, effort: child.effort ?? undefined, description: child.description ?? undefined,
      ...(tier === "priority" ? { serviceTier: tier } : {}) };
  });
}

import type { ThinkingLevel } from "@earendil-works/pi-agent-core";
import type { BuildProfile, BuildSettings, ChildKind } from "../../build/types.ts";
import { launchThinkingDefault } from "../../host/capabilities.ts";

export interface ResolvedModel {
  readonly profile: string;
  readonly role?: string;
  readonly provider: string;
  readonly model: string;
  readonly effort?: string;
  readonly serviceTier?: "priority";
}

export function resolveProfiles(settings: Pick<BuildSettings, "profiles" | "defaultChild">,
  parent: { provider: string; model: string; effort?: string }): BuildProfile[] {
  const profiles = settings.profiles.filter(profile => profile.name !== "default").map(profile => ({ ...profile }));
  const configured = settings.defaultChild === undefined ? undefined
    : settings.profiles.find(profile => profile.name === settings.defaultChild);
  if (settings.defaultChild !== undefined && !configured) throw new Error(`Unknown default child profile: ${settings.defaultChild}`);
  return [configured ? { ...configured, name: "default" }
    : { name: "default", model: `${parent.provider}/${parent.model}`, effort: parent.effort }, ...profiles];
}

export function resolveModel(choice: string | undefined, profiles: readonly BuildProfile[], approved: readonly string[]): ResolvedModel {
  const name = choice ?? "default";
  const profile = profiles.find(profile => profile.name === name);
  if (!profile && name.includes("/")) throw new Error("Use a child profile from this session's list, not a provider/model");
  if (!profile) throw new Error(`Unknown child profile: ${JSON.stringify(name)}`);
  return resolveChoice(name, profile.model, approved, profile);
}

/** A Worker task requires a named profile for writers and reviewers. Explore may use `default`. */
export function resolveTaskProfile(choice: string | undefined, profiles: readonly BuildProfile[], approved: readonly string[], kind: ChildKind): ResolvedModel {
  if (typeof choice !== "string" || !choice.trim()) throw new Error("A configured child profile is required");
  if (choice === "default" && kind !== "explore") throw new Error('The "default" profile is not allowed for Worker slice or review tasks');
  return resolveModel(choice, profiles, approved);
}

/** Owner model switching and the legacy standalone Explore tool are not model-selected `task` starts. */
export function resolveModelSelector(value: string, approved: readonly string[]): ResolvedModel {
  return resolveChoice(value, value, approved);
}

export function childThinking(effort?: string, provider?: string): ThinkingLevel {
  if (effort === undefined) return launchThinkingDefault(provider);
  if (!["off", "minimal", "low", "medium", "high", "xhigh", "max"].includes(effort)) throw new Error(`Unknown child effort: ${effort}`);
  return effort as ThinkingLevel;
}

function resolveChoice(name: string, value: string, approved: readonly string[], profile?: BuildProfile): ResolvedModel {
  const slash = value.indexOf("/");
  if (slash < 1 || slash === value.length - 1) throw new Error(`Invalid child model ${value}; expected <provider>/<id>`);
  const provider = value.slice(0, slash);
  if (!approved.includes(provider)) throw new Error(`Child model provider is not approved: ${provider}`);
  const id = value.slice(slash + 1);
  // Profile model IDs may already carry the provider prefix.
  const model = profile && id.startsWith(`${provider}/`) ? id.slice(provider.length + 1) : id;
  return { profile: name, provider, model, effort: profile?.effort,
    ...(profile?.role ? { role: profile.role } : {}), ...(profile?.serviceTier ? { serviceTier: profile.serviceTier } : {}) };
}

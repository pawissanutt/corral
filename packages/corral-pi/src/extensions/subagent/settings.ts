import { z } from "zod";
import { MAX_PARALLEL_LIMIT } from "../../build/types.ts";

/** Research ceilings, not targets: most runs stop well before them. */
export const EXPLORE_DEFAULT_MAX_TURNS = 24;
export const EXPLORE_DEFAULT_TIMEOUT_SECS = 300;
const max_turns = z.number().int().min(1).max(64);
const timeout_secs = z.number().int().min(1).max(600);
export const ExploreConfigSchema = z.strictObject({
  max_turns: max_turns.default(EXPLORE_DEFAULT_MAX_TURNS),
  timeout_secs: timeout_secs.default(EXPLORE_DEFAULT_TIMEOUT_SECS),
});
export const ExploreSettingsSchema = z.strictObject({
  max_parallel: z.number().int().min(1).max(MAX_PARALLEL_LIMIT), max_turns, timeout_secs,
});
export type ExploreSettings = z.infer<typeof ExploreSettingsSchema>;

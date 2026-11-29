import { stripVTControlCharacters } from "node:util";

export const keys = ["mode", "model", "effort"] as const;
export type Key = (typeof keys)[number];
export type AcpStartupOptions = Readonly<Partial<Record<Key, string>>>;
const categories = { mode: "mode", model: "model", effort: "thought_level" } as const;
export const legacy = {
  mode: { field: "modes", available: "availableModes", current: "currentModeId", item: "id", arg: "modeId" },
  model: { field: "models", available: "availableModels", current: "currentModelId", item: "modelId", arg: "modelId" },
} as const;
export type LegacyKey = keyof typeof legacy;
export type Obj = Record<string, unknown>;
export const obj = (value: unknown): Obj | undefined =>
  value !== null && typeof value === "object" && !Array.isArray(value) ? value as Obj : undefined;
export const wireId = (value: unknown): value is string => typeof value === "string" && value.length > 0;
const controls = /[\x00-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/;
export const recordableId = (value: unknown): value is string => wireId(value) && value.isWellFormed() &&
  Buffer.byteLength(value) <= 4096 && !controls.test(value);
export const actorId = (value: unknown): value is string => recordableId(value) && Buffer.byteLength(value) <= 256;

export interface AcpOptionValue { readonly id: string; readonly name: string }
export interface AcpConfigOption {
  readonly id: string;
  readonly name: string;
  readonly category?: string;
  readonly current_value: string;
  readonly values: readonly AcpOptionValue[];
}
export interface AcpSessionSettings {
  readonly requested: AcpStartupOptions;
  readonly options: readonly AcpConfigOption[];
}
export interface AcpOptionReceipt {
  readonly actor: string;
  readonly config_id: string;
  readonly old_value: string;
  readonly new_value: string;
}
export interface Choice { readonly option: AcpConfigOption; readonly legacyKey?: LegacyKey }
export const offered = (choice: Choice | undefined, target: string): choice is Choice =>
  choice?.option.values.some(value => value.id === target) === true;

const MAX_OPTIONS = 64;
const MAX_VALUES = 128;
export const MAX_SETTINGS_BYTES = 5 * 1024;

function name(value: unknown, fallback: string): string {
  if (typeof value !== "string") return fallback;
  return stripVTControlCharacters(value).replace(new RegExp(controls.source, "g"), "")
    .slice(0, 192).toWellFormed().trim() || fallback;
}

function selectorValues(options: unknown): unknown[] | undefined {
  if (!Array.isArray(options) || options.length > MAX_VALUES) return;
  const flat: unknown[] = [];
  for (const entry of options) {
    const group = obj(entry);
    if (group && wireId(group.group) && Array.isArray(group.options) && group.value === undefined) {
      if (flat.length + group.options.length > MAX_VALUES) return;
      for (const item of group.options) flat.push(item);
    } else {
      flat.push(entry);
    }
    if (flat.length > MAX_VALUES) return;
  }
  return flat;
}

function normalize(id: unknown, label: unknown, category: unknown, current: unknown, available: unknown, field: string): AcpConfigOption | undefined {
  if (!recordableId(id) || !recordableId(current) || !Array.isArray(available) || available.length > MAX_VALUES) return;
  const values = new Map<string, AcpOptionValue>();
  for (const entry of available) {
    const value = obj(entry);
    const id = value?.[field];
    if (!recordableId(id) || values.has(id)) return;
    values.set(id, Object.freeze({ id, name: name(value?.name, id) }));
  }
  if (!values.has(current)) return;
  return Object.freeze({ id, name: name(label, id), current_value: current, values: Object.freeze([...values.values()]),
    ...(recordableId(category) ? { category } : {}),
  });
}

/** Bounded view of selectable facts. Omitted entries cannot be set. */
export function choices(config: unknown, opened: Obj, current: Partial<Record<LegacyKey, string>>, requested: AcpStartupOptions): readonly Choice[] {
  if (config != null && (!Array.isArray(config) || config.length > MAX_OPTIONS)) return [];
  const native = (Array.isArray(config) ? config : []).map(obj);
  const out: Choice[] = [];
  let size = Buffer.byteLength(JSON.stringify({ requested, options: [] }));
  const add = (option: AcpConfigOption | undefined, legacyKey?: LegacyKey) => {
    if (!option) return;
    size += Buffer.byteLength(JSON.stringify(option)) + 1;
    out.push({ option, legacyKey });
  };
  for (const entry of native) {
    if (!entry || entry.type !== "select" || native.filter(candidate => candidate?.id === entry.id).length !== 1) continue;
    add(normalize(entry.id, entry.name, entry.category, entry.currentValue, selectorValues(entry.options), "value"));
  }
  for (const key of ["mode", "model"] as const) {
    const definition = legacy[key];
    const id = `legacy:${key}`;
    if (native.some(candidate => candidate?.id === id || candidate?.category === categories[key])) continue;
    add(normalize(id, key === "mode" ? "Mode" : "Model", categories[key], current[key],
      obj(opened[definition.field])?.[definition.available], definition.item), key);
  }
  return size <= MAX_SETTINGS_BYTES ? out : [];
}

export function byCategory(config: unknown, list: readonly Choice[], key: Key): Choice | undefined {
  if (Array.isArray(config) && config.filter(entry => obj(entry)?.category === categories[key]).length > 1) return;
  return list.find(({ option }) => option.category === categories[key]);
}

/** Whether no selector in a category remains, as when a model change drops its effort option. */
export const withdrawn = (list: readonly Choice[], key: Key): boolean =>
  !list.some(({ option }) => option.category === categories[key]);

/**
 * A set_config_option result is the whole catalog, not a patch. ACP lets a change reshape it:
 * an agent may drop selectors the change made irrelevant (agy drops effort for some models).
 */
export function completeConfig(after: unknown): boolean {
  if (!Array.isArray(after) || after.length > MAX_OPTIONS) return false;
  return after.every(entry => {
    const id = obj(entry)?.id;
    return wireId(id) && after.filter(candidate => obj(candidate)?.id === id).length === 1;
  });
}

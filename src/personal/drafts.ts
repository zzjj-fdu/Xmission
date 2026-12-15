/** Field-level merge prevents a stale editor from overwriting a PA's unrelated edits. */
export interface SafePatch<T extends object> {
  patch: Partial<T>;
  conflicts: (keyof T)[];
}
const equal = (a: unknown, b: unknown): boolean => JSON.stringify(a) === JSON.stringify(b);
export function buildSafeTaskPatch<T extends object>(baseline: T, edited: T, current: T): SafePatch<T> {
  const patch: Partial<T> = {};
  const conflicts: (keyof T)[] = [];
  for (const key of Object.keys(edited) as (keyof T)[]) {
    if (equal(edited[key], baseline[key]) || equal(edited[key], current[key])) continue;
    if (!equal(current[key], baseline[key])) conflicts.push(key);
    else patch[key] = edited[key];
  }
  return { patch, conflicts };
}

export interface DraftStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}
export interface DraftScope { product: string; account: string; taskId: string }
export interface TaskDraft<T extends object> {
  format: 'personal-task-draft-v1';
  scope: DraftScope;
  baseline: T;
  edited: T;
  savedAt: number;
}
export function draftKey(scope: DraftScope): string {
  return ['personal-task-draft-v1', scope.product, scope.account, scope.taskId].map(encodeURIComponent).join(':');
}
export function saveTaskDraft<T extends object>(storage: DraftStorage, scope: DraftScope, baseline: T, edited: T, now = Date.now()): void {
  storage.setItem(draftKey(scope), JSON.stringify({ format: 'personal-task-draft-v1', scope, baseline, edited, savedAt: now }));
}
export function readTaskDraft<T extends object>(storage: DraftStorage, scope: DraftScope, now = Date.now()): TaskDraft<T> | null {
  try {
    const raw = storage.getItem(draftKey(scope));
    if (!raw) return null;
    const draft = JSON.parse(raw) as TaskDraft<T>;
    const object = (v: unknown): boolean => !!v && typeof v === 'object' && !Array.isArray(v);
    if (draft.format !== 'personal-task-draft-v1' || !object(draft.baseline) || !object(draft.edited) ||
        !equal(draft.scope, scope) || !Number.isFinite(draft.savedAt) || draft.savedAt > now || now - draft.savedAt > 30 * 86400_000) return null;
    return draft;
  } catch { return null; }
}
export function clearTaskDraft(storage: DraftStorage, scope: DraftScope): void { storage.removeItem(draftKey(scope)); }

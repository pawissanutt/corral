// Content-keyed memo for formatted terminal rows. A row's text, width and surface fully determine its clipped and
// padded form, so an unchanged row on the next paint is a lookup instead of a width measurement; a row whose text
// changes (a spinner frame, a clock) misses and is formatted again. The memo forgets everything once it holds
// `limit` rows, which bounds it to a few screens of distinct rows.
export class RowMemo {
  /** Rows formatted by every memo since start, for measuring how much a paint or a resize formats again. */
  static formatted = 0;
  private readonly rows = new Map<string, string>();
  constructor(private readonly limit = 4096) {}
  get(key: string, format: () => string): string {
    const hit = this.rows.get(key);
    if (hit !== undefined) return hit;
    if (this.rows.size >= this.limit) this.rows.clear();
    RowMemo.formatted++;
    const row = format();
    this.rows.set(key, row);
    return row;
  }
}

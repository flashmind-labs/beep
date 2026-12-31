// State and heading labels for inline Markdown item switchers (`### Name · tag`).

export interface ReplyItemTitle {
  title: string;
  tag: string | null;
}

export type ItemPick =
  | { kind: "one"; index: number }
  | { kind: "all" };

export const FIRST_ITEM: ItemPick = { kind: "one", index: 0 };
export const ALL_ITEMS: ItemPick = { kind: "all" };

const TAG_SPLITS = [" \u00b7 ", " \u2022 ", " \u2014 ", " \u2013 ", " - "] as const;

/// Splits `### Name · short tag` into its main title and optional right-hand tag.
export function parseItemTitle(raw: string): ReplyItemTitle {
  const text = raw.trim();

  for (const separator of TAG_SPLITS) {
    const at = text.indexOf(separator);
    if (at <= 0) continue;

    const title = text.slice(0, at).trim();
    const tag = text.slice(at + separator.length).trim();
    if (title && tag) return { title, tag };
  }

  return { title: text, tag: null };
}

/// Keeps `pick` within `0..count - 1` when items arrive or leave.
export function clampItemPick(pick: ItemPick, count: number): ItemPick {
  if (pick.kind === "all") return pick;
  return { kind: "one", index: Math.min(Math.max(0, pick.index), Math.max(0, count - 1)) };
}

/// Moves one item forward or back while viewing a single item; null at the ends or in "Show all".
export function stepItemPick(pick: ItemPick, count: number, delta: 1 | -1): ItemPick | null {
  if (pick.kind === "all") return null;

  const next = pick.index + delta;
  if (next < 0 || next >= count) return null;

  return { kind: "one", index: next };
}

/// Position text shown beside the item switcher, such as `1 of 4` or `1 of 3 so far`.
export function itemPlaceLabel(pick: ItemPick, count: number, running: boolean): string {
  const suffix = running ? " so far" : "";
  if (pick.kind === "all") return `${count} items${suffix}`;
  return `${pick.index + 1} of ${count}${suffix}`;
}

export function sameItemTitles(a: readonly ReplyItemTitle[], b: readonly ReplyItemTitle[]): boolean {
  return a.length === b.length && a.every((item, index) => item.title === b[index]?.title && item.tag === b[index]?.tag);
}

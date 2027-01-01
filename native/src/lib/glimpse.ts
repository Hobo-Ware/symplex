import type { Item } from '@web/lib/types';

const MOST = 40;
const seen = new Map<string, Item>();

/** Remembers a title as its list knew it, so that its page opens with artwork and words instead of grey boxes. */
export function glimpse(item: Item) {
  seen.delete(item.ratingKey);
  seen.set(item.ratingKey, item);
  if (seen.size > MOST) seen.delete(seen.keys().next().value!);
}

export const glimpseOf = (id: string) => seen.get(id);

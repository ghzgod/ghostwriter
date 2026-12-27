/**
 * Where the item opened for editing is in `list`: at `index` still, or wherever
 * the one with its `key` went, as when a removal that failed puts the items
 * before it back. One renamed since keeps its place.
 */
export const editPlace = <T>(
  list: readonly T[],
  index: number,
  key: string,
  keyOf: (item: T) => string,
): number => {
  const at = list[index];
  if (at && keyOf(at) === key) return index;
  const moved = list.findIndex((item) => keyOf(item) === key);
  return moved === -1 ? index : moved;
};

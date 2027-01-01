import { type ReactElement, type Ref, useImperativeHandle, useLayoutEffect, useRef, useState } from 'react';
import { scrollers } from './focus';
import { useNode } from './refs';
import { scroller } from './scroller';
import { View } from './View';

type Seen<T> = { item: T; index: number };
type Props<T> = {
  ref?: Ref<unknown>;
  data: T[];
  extraData?: unknown;
  numColumns?: number;
  keyExtractor: (item: T, index: number) => string;
  renderItem: (info: { item: T; index: number }) => ReactElement;
  ListHeaderComponent?: ReactElement;
  ListEmptyComponent?: ReactElement;
  contentContainerStyle?: object;
  onViewableItemsChanged?: (info: { viewableItems: Seen<T>[] }) => void;
};

const SPARE = 1;

export function FlashList<T>({ ref, data, numColumns = 1, keyExtractor, renderItem, ListHeaderComponent, ListEmptyComponent, contentContainerStyle, onViewableItemsChanged }: Props<T>) {
  const [at, setAt] = useState(0);
  const [size, setSize] = useState({ head: 0, row: 0, view: 1080 });
  const inner = useRef<HTMLElement>(null);
  const head = useRef<HTMLElement>(null);
  const body = useRef<HTMLElement>(null);
  const shape = useRef(size);
  shape.current = size;
  const [outer, set] = useNode<HTMLElement>(undefined, (node) => void scrollers.set(node, reveal));
  const [scroll] = useState(() => scroller(() => outer.current, () => inner.current, false, setAt));

  const rows = Math.ceil(data.length / numColumns);
  const rowTop = (row: number) => (body.current?.offsetTop ?? shape.current.head) + row * shape.current.row;

  function reveal(target: HTMLElement) {
    const row = target.closest<HTMLElement>('[data-row]');
    if (!row) return scroll.to(0);
    const index = Number(row.getAttribute('data-row'));
    const { view, row: height } = shape.current;
    const top = rowTop(index);
    if (!index) scroll.to(0);
    else if (top - view * 0.16 < scroll.at()) scroll.to(top - view * 0.16);
    else if (top + height > scroll.at() + view) scroll.to(top + height - view);
  }

  useImperativeHandle(ref, () => ({ scrollToIndex: ({ index, viewOffset = 0 }: { index: number; viewOffset?: number }) => scroll.to(rowTop(Math.floor(index / numColumns)) + viewOffset, false) }), [numColumns, scroll]);

  useLayoutEffect(() => {
    const tallest = Math.max(0, ...Array.from(body.current?.children ?? [], (row) => Math.max(0, ...Array.from(row.children, (cell) => (cell as HTMLElement).offsetHeight))));
    const next = { head: head.current?.offsetHeight ?? 0, row: Math.max(tallest, size.row), view: outer.current?.clientHeight || 1080 };
    if (next.head !== size.head || next.row !== size.row || next.view !== size.view) setSize(next);
    else scroll.clamp();
  });

  const height = size.row || 1;
  const above = at - size.head;
  const first = size.row ? Math.max(0, Math.floor(above / height) - SPARE) : 0;
  const last = Math.min(rows - 1, size.row ? Math.floor((above + size.view) / height) + SPARE : 2);

  const from = Math.max(0, Math.ceil((above - height / 2) / height)) * numColumns;
  const to = size.row ? Math.min(data.length, (Math.floor((above + size.view - height / 2) / height) + 1) * numColumns) : 0;
  useLayoutEffect(() => {
    if (to > from) onViewableItemsChanged?.({ viewableItems: data.slice(from, to).map((item, n) => ({ item, index: from + n })) });
  }, [from, to, data]);

  const shown = [];
  for (let row = first; row <= last; row++) {
    const cells = data.slice(row * numColumns, (row + 1) * numColumns);
    shown.push(
      <View key={row} dataSet={{ row: String(row) }} style={{ position: 'absolute', top: row * size.row, left: 0, right: 0, flexDirection: 'row', alignItems: 'flex-start' }}>
        {cells.map((item, n) => (
          <View key={keyExtractor(item, row * numColumns + n)} style={{ width: `${100 / numColumns}%` }}>{renderItem({ item, index: row * numColumns + n })}</View>
        ))}
      </View>,
    );
  }
  return (
    <View ref={set} dataSet={{ tvlist: '' }} style={{ flex: 1, overflow: 'hidden' }}>
      <View ref={inner} style={contentContainerStyle}>
        <View ref={head}>{ListHeaderComponent}</View>
        <View ref={body} style={{ height: rows * size.row }}>{shown}</View>
        {data.length ? null : ListEmptyComponent}
      </View>
    </View>
  );
}

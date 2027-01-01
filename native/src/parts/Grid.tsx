import type { Container, Item } from '@web/lib/types';
import { FlashList, type FlashListRef } from '@shopify/flash-list';
import { type ReactElement, type Ref, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useWindowDimensions, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { type Params } from '../lib/address';
import { useAgain } from '../lib/again';
import { get, onPatch } from '../lib/server';
import { card, far, gutter, rail, round, size, tabBar, tablet, tv } from '../look/sizes';
import { Bone } from './Bones';
import { Card, heightOf, type Look } from './Card';
import { Notice } from './Notice';

const PAGE = 60;
const HALF_SEEN = { itemVisiblePercentThreshold: 50 };

export type GridHandle = FlashListRef<number>;
type Props = { path: string; params?: Params; look?: Look; header?: ReactElement; empty: string; onFirst?: (item?: Item) => void; onTotal?: (total: number) => void; onSeen?: (at: number) => void; right?: number; ref?: Ref<GridHandle> };

/** Any long list of titles. It knows its full length at once and fetches only the part on screen. */
export function Grid({ path, params = {}, look = 'poster', header, empty, onFirst, onTotal, onSeen, right = 0, ref }: Props) {
  const window = useWindowDimensions();
  const edge = useSafeAreaInsets();
  const key = JSON.stringify([path, params]);
  const [pages, setPages] = useState<Record<number, Item[]>>({});
  const [total, setTotal] = useState<number | null>(null);
  const [failure, setFailure] = useState('');
  const asked = useRef(new Set<number>());
  const now = useRef(key);

  const load = useCallback(
    async (page: number) => {
      if (asked.current.has(page)) return;
      asked.current.add(page);
      try {
        const answer: Container = await get(path, { ...params, 'X-Plex-Container-Start': page * PAGE, 'X-Plex-Container-Size': PAGE });
        if (now.current !== key) return;
        setPages((known) => ({ ...known, [page]: answer.Metadata ?? [] }));
        setFailure('');
        setTotal(answer.totalSize ?? answer.size ?? answer.Metadata?.length ?? 0);
        onTotal?.(answer.totalSize ?? answer.size ?? 0);
        if (!page) onFirst?.(answer.Metadata?.[0]);
      } catch (error) {
        asked.current.delete(page);
        if (now.current !== key) return;
        if (page) setTimeout(() => now.current === key && void load(page), 4000);
        else setFailure((error as Error).message);
      }
    },
    [key],
  );

  useEffect(() => {
    now.current = key;
    asked.current = new Set();
    setPages({});
    setTotal(null);
    setFailure('');
    void load(0);
  }, [key, load]);

  useEffect(
    () =>
      onPatch((ids, patch) =>
        setPages((known) => Object.fromEntries(Object.entries(known).map(([page, items]) => [page, items.some((item) => ids.includes(item.ratingKey)) ? items.map((item) => (ids.includes(item.ratingKey) ? { ...item, ...patch } : item)) : items]))),
      ),
    [],
  );

  const left = gutter + rail;
  const room = window.width - left - gutter - right;
  const gap = tv ? far(36) : card.gap;
  const least = look === 'still' ? size(tablet ? 240 : 160, 392) : size(tablet ? 140 : 104, 212);
  const columns = Math.max(2, Math.floor((room + gap) / (least + gap)));
  const width = Math.floor((room - gap * (columns - 1)) / columns);
  const tall = heightOf(look, width);
  const data = useMemo(() => Array.from({ length: total ?? columns * 4 }, (_, n) => n), [total, columns]);

  useAgain(!!failure, () => void load(0));

  if (failure) {
    return (
      <View style={{ flex: 1, paddingLeft: left - gap / 2, paddingRight: gutter + right - gap / 2, paddingBottom: tabBar }}>
        {header}
        <Notice icon="offline" title="This did not load" text={failure} action="Try again" onAction={() => void load(0)} />
      </View>
    );
  }
  return (
    <FlashList
      ref={ref}
      key={columns}
      data={data}
      extraData={pages}
      numColumns={columns}
      keyExtractor={(n) => String(n)}
      ListHeaderComponent={header}
      ListEmptyComponent={<View style={{ height: window.height * 0.5 }}><Notice icon="film" title={empty} /></View>}
      contentContainerStyle={{ paddingLeft: left - gap / 2, paddingRight: gutter + right - gap / 2, paddingBottom: tabBar + edge.bottom + size(24, 80) }}
      showsVerticalScrollIndicator={false}
      drawDistance={window.height}
      viewabilityConfig={HALF_SEEN}
      onViewableItemsChanged={({ viewableItems }) => {
        for (const { item } of viewableItems) void load(Math.floor(item / PAGE));
        if (viewableItems[0]) void load(Math.floor(Math.max(0, viewableItems[0].item - columns) / PAGE));
        const last = viewableItems.at(-1);
        if (last) void load(Math.floor(Math.min(data.length - 1, last.item + columns * 2) / PAGE));
        const seen = viewableItems[Math.min(columns, viewableItems.length) - 1];
        if (seen) onSeen?.(seen.item);
      }}
      renderItem={({ item: n }) => {
        const item = pages[Math.floor(n / PAGE)]?.[n % PAGE];
        return (
          <View style={{ paddingHorizontal: gap / 2, paddingBottom: size(18, 36) }}>
            {item ? <Card item={item} look={look} width={width} caption /> : <Bones width={width} tall={tall} />}
          </View>
        );
      }}
    />
  );
}

function Bones({ width, tall }: { width: number; tall: number }) {
  return (
    <View style={{ gap: size(7, 16) }}>
      <Bone width={width} height={tall} radius={round.m} />
      <Bone width={width * 0.7} height={size(38, 64)} />
    </View>
  );
}

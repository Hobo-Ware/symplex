import type { Hub, Item } from '@web/lib/types';
import { useEffect, useState } from 'react';
import { View } from 'react-native';
import Animated, { FadeIn, FadeOut } from 'react-native-reanimated';
import { timeLeft } from '@web/lib/format';
import { artOf, logoOf, nameOf } from '../lib/facts';
import { far, gutter, rail } from '../look/sizes';
import { Backdrop } from '../parts/Backdrop';
import { Deck } from '../parts/Deck';
import { Facts } from '../parts/Facts';
import { HubShelf } from '../parts/HubShelf';
import { Logo } from '../parts/Logo';
import { Words } from '../parts/Words';

const SETTLES = 130;

type Spot = { row: string; at: number; item: Item };

const inRow = (hubs: Hub[], spot: Spot) => hubs.find((hub) => hub.hubIdentifier === spot.row)?.Metadata?.find((item) => item.ratingKey === spot.item.ratingKey);

/** Where the remote goes when the title it was on has left its row: the one that moved into its place. */
function standIn(hubs: Hub[], spot: Spot): Spot {
  const hub = hubs.find((entry) => entry.hubIdentifier === spot.row && entry.Metadata?.length) ?? hubs[0]!;
  const at = Math.min(spot.at, hub.Metadata!.length - 1);
  return { row: hub.hubIdentifier, at, item: hub.Metadata![at]! };
}

/** The title under the remote fills the screen, and the rows stay low so that there is room to read about it. */
export function FarHome({ hubs }: { hubs: Hub[] }) {
  const [chosen, setChosen] = useState<Spot>(() => ({ row: hubs[0]!.hubIdentifier, at: 0, item: hubs[0]!.Metadata![0]! }));
  const [under, setShown] = useState(chosen);
  const [moved, setMoved] = useState<Spot>();
  useEffect(() => {
    const timer = setTimeout(() => setShown(chosen), SETTLES);
    return () => clearTimeout(timer);
  }, [chosen]);
  if (!inRow(hubs, chosen)) {
    const next = standIn(hubs, chosen);
    setChosen(next);
    setShown(next);
    setMoved(next);
  }
  const shown = inRow(hubs, under) ?? under.item;
  return (
    <View style={{ flex: 1 }}>
      <Backdrop url={artOf(shown)} colors={shown.UltraBlurColors} />
      <View pointerEvents="none" style={{ position: 'absolute', top: far(72), left: gutter + rail, width: far(820), height: far(440) }}>
        <About key={shown.ratingKey} item={shown} />
      </View>
      <Deck rows={hubs.map((hub, n) => ({ key: hub.hubIdentifier, body: <HubShelf hub={hub} first={n === 0} wanted={moved?.row === hub.hubIdentifier ? moved.item.ratingKey : undefined} onItem={(item, at) => setChosen({ row: hub.hubIdentifier, at, item })} /> }))} anchor={far(590)} gap={far(56)} />
    </View>
  );
}

function About({ item }: { item: Item }) {
  return (
    <Animated.View entering={FadeIn.delay(60).duration(220)} exiting={FadeOut.duration(110)} style={{ position: 'absolute', inset: 0, gap: far(20) }}>
      <Logo url={logoOf(item)} title={nameOf(item)} width={far(640)} height={far(190)} />
      {item.type === 'episode' ? <Words weight="medium" size="l" numberOfLines={1}>{item.title}</Words> : null}
      <Facts item={item} extra={timeLeft(item)} />
      <Words tone="soft" numberOfLines={3}>{item.summary}</Words>
    </Animated.View>
  );
}

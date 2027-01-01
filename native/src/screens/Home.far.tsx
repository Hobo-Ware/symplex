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

/** The title under the remote fills the screen, and the rows stay low so that there is room to read about it. */
export function FarHome({ hubs }: { hubs: Hub[] }) {
  const [chosen, setChosen] = useState<Item | undefined>(hubs[0]?.Metadata?.[0]);
  const [shown, setShown] = useState(chosen);
  useEffect(() => {
    const timer = setTimeout(() => setShown(chosen), SETTLES);
    return () => clearTimeout(timer);
  }, [chosen]);
  return (
    <View style={{ flex: 1 }}>
      <Backdrop url={shown && artOf(shown)} colors={shown?.UltraBlurColors} />
      <View pointerEvents="none" style={{ position: 'absolute', top: far(72), left: gutter + rail, width: far(820), height: far(440) }}>
        {shown ? <About key={shown.ratingKey} item={shown} /> : null}
      </View>
      <Deck rows={hubs.map((hub, n) => ({ key: hub.hubIdentifier, body: <HubShelf hub={hub} first={n === 0} onItem={setChosen} /> }))} anchor={far(590)} gap={far(56)} />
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

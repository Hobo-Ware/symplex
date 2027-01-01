import type { Item } from '@web/lib/types';
import { View } from 'react-native';
import { palette } from '../look/palette';
import { size } from '../look/sizes';
import { factsOf } from '../lib/facts';
import { Icon } from './Icon';
import { Words } from './Words';

export function Facts({ item, centred, extra }: { item: Item; centred?: boolean; extra?: string }) {
  const score = item.audienceRating ?? item.rating;
  const facts = [...factsOf(item), extra].filter(Boolean) as string[];
  const spoken = [score ? `Rated ${score.toFixed(1)}` : '', ...facts].filter(Boolean).join(', ');
  return (
    <View accessible accessibilityLabel={spoken} style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', justifyContent: centred ? 'center' : 'flex-start', columnGap: size(10, 20), rowGap: 2 }}>
      {score ? (
        <View style={{ flexDirection: 'row', alignItems: 'center', gap: size(4, 8) }}>
          <Icon name="star" size={size(13, 24)} color={palette.gold} fill />
          <Words size="s" weight="medium" numbers>{score.toFixed(1)}</Words>
        </View>
      ) : null}
      {facts.map((fact, at) => (
        <Words key={`${fact}${at}`} size="s" tone="soft" numbers>{fact}</Words>
      ))}
    </View>
  );
}

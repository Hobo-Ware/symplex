import { count } from '@web/lib/format';
import type { Item } from '@web/lib/types';
import { useLocalSearchParams } from 'expo-router';
import { useEffect, useState } from 'react';
import { ScrollView, useWindowDimensions, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { get, session } from '../../lib/server';
import { card, gutter, rail, size } from '../../look/sizes';
import { Backdrop } from '../../parts/Backdrop';
import { ShelfBones } from '../../parts/Bones';
import { Card } from '../../parts/Card';
import { Notice } from '../../parts/Notice';
import { PageHead } from '../../parts/PageHead';
import { Face } from '../../parts/Person';

const JOBS = ['actor', 'director', 'writer'];

export default function Person() {
  const { id, name, thumb } = useLocalSearchParams<{ id: string; name: string; thumb?: string }>();
  const window = useWindowDimensions();
  const edge = useSafeAreaInsets();
  const [works, setWorks] = useState<Item[] | null>(null);

  useEffect(() => {
    const libraries = session.get().sections.filter((section) => section.type === 'movie' || section.type === 'show');
    void Promise.all(libraries.flatMap((section) => JOBS.map((job) => get(`/library/sections/${section.key}/all`, { [job]: id }).catch(() => null)))).then((answers) => {
      const found = new Map(answers.flatMap((answer) => answer?.Metadata ?? []).map((item) => [item.ratingKey, item]));
      setWorks([...found.values()].sort((a, b) => (b.year ?? 0) - (a.year ?? 0)));
    });
  }, [id]);

  const left = gutter + rail;
  const room = window.width - left - gutter;
  const columns = Math.max(3, Math.floor((room + card.gap) / (card.poster * 0.9 + card.gap)));
  const width = Math.floor((room - card.gap * (columns - 1)) / columns);
  return (
    <View style={{ flex: 1 }}>
      <Backdrop colors={works?.[0]?.UltraBlurColors} />
      <ScrollView showsVerticalScrollIndicator={false} contentContainerStyle={{ paddingLeft: left, paddingRight: gutter, paddingBottom: edge.bottom + size(32, 80) }}>
        <PageHead title={name} note={works?.length ? count(works.length, 'title') : ' '}><Face name={name} thumb={thumb} width={size(84, 160)} /></PageHead>
        {works === null ? (
          <View style={{ marginLeft: -gutter - rail }}><ShelfBones width={width} /></View>
        ) : works.length ? (
          <View style={{ flexDirection: 'row', flexWrap: 'wrap', columnGap: card.gap, rowGap: size(18, 40) }}>
            {works.map((item, at) => <Card key={item.ratingKey} item={item} width={width} caption first={at === 0} />)}
          </View>
        ) : <Notice icon="user" title="Nothing with them in your library" />}
      </ScrollView>
    </View>
  );
}

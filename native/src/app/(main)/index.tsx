import { useFocusEffect } from 'expo-router';
import { useCallback, useState } from 'react';
import { View } from 'react-native';
import { spotlight, videoHubs } from '../../lib/facts';
import { get, useAnswer } from '../../lib/server';
import { far, size, tv } from '../../look/sizes';
import { Backdrop } from '../../parts/Backdrop';
import { ShelfBones } from '../../parts/Bones';
import { Notice } from '../../parts/Notice';
import { FarHome } from '../../screens/Home.far';
import { HandHome } from '../../screens/Home.hand';

const PATH = '/hubs/promoted';
const PARAMS = { count: 24, includeMeta: 0 };

export default function Home() {
  const { value, failure, reload } = useAnswer(PATH, PARAMS);
  const [refreshing, setRefreshing] = useState(false);
  useFocusEffect(useCallback(() => reload(), []));
  const hubs = videoHubs(value?.Hub);

  async function refresh() {
    setRefreshing(true);
    await get(PATH, PARAMS).catch(() => {});
    setRefreshing(false);
  }

  if (failure) return <Notice icon="offline" title="Home did not load" text={failure} action="Try again" onAction={reload} />;
  if (!value)
    return (
      <View style={{ flex: 1, justifyContent: 'flex-end', paddingBottom: size(110, 40), gap: size(28, 56) }}>
        <Backdrop />
        <ShelfBones look="still" />
        {tv ? null : <ShelfBones />}
        {tv ? <View style={{ height: far(120) }} /> : null}
      </View>
    );
  if (!hubs.length) return <Notice icon="library" title="Nothing here yet" text="Add a film or show library on your server, and it appears here." action="Look again" onAction={reload} />;
  return tv ? <FarHome hubs={hubs} /> : <HandHome hubs={hubs} large={spotlight(hubs)} refreshing={refreshing} onRefresh={refresh} />;
}

import type { Item } from '@web/lib/types';
import { useLocalSearchParams } from 'expo-router';
import { useState } from 'react';
import { View } from 'react-native';
import { Backdrop } from '../parts/Backdrop';
import { Grid } from '../parts/Grid';
import { PageHead } from '../parts/PageHead';

export default function Browse() {
  const { path, title } = useLocalSearchParams<{ path: string; title: string }>();
  const [first, setFirst] = useState<Item>();
  return (
    <View style={{ flex: 1 }}>
      <Backdrop colors={first?.UltraBlurColors} />
      <Grid path={path} header={<PageHead title={title} inGrid />} empty="Nothing here yet" onFirst={setFirst} />
    </View>
  );
}

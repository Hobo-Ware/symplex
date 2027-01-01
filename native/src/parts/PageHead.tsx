import { router } from 'expo-router';
import type { ReactNode } from 'react';
import { View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { card, far, size, tv } from '../look/sizes';
import { Button } from './Button';
import { Words } from './Words';

const inner = (tv ? far(36) : card.gap) / 2;

export const goBack = () => (router.canGoBack() ? router.back() : router.replace('/'));

export function PageHead({ title, note, inGrid, children }: { title: string; note?: string; inGrid?: boolean; children?: ReactNode }) {
  const edge = useSafeAreaInsets();
  return (
    <View style={{ paddingTop: edge.top + size(8, 64), paddingBottom: size(18, inGrid ? 40 : 60), paddingHorizontal: inGrid ? inner : 0, gap: size(14, 20), alignItems: 'flex-start' }}>
      {tv ? null : <Button label="Back" icon="back" short onPress={goBack} />}
      <View style={{ flexDirection: 'row', alignItems: 'center', gap: size(16, 40) }}>
        {children}
        <View style={{ flex: 1 }}>
          <Words weight="title" accessibilityRole="header" numberOfLines={2} style={{ fontSize: size(30, 60), lineHeight: size(34, 66) }}>{title}</Words>
          {note ? <Words size="s" tone="faint">{note}</Words> : null}
        </View>
      </View>
    </View>
  );
}

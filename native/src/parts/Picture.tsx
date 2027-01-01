import { Image, type ImageContentPosition } from 'expo-image';
import { type ReactNode, useState } from 'react';
import { type StyleProp, View, type ViewStyle } from 'react-native';
import { palette } from '../look/palette';
import { size } from '../look/sizes';
import { picture } from '../lib/items';
import { Icon, type IconName } from './Icon';

type Props = { url?: string; instead?: string; width: number; height: number; radius?: number; icon?: IconName; empty?: ReactNode; style?: StyleProp<ViewStyle>; position?: ImageContentPosition; eager?: boolean };

export function Picture({ url, instead, width, height, radius = 0, icon = 'film', empty, style, position = 'center', eager }: Props) {
  const [broken, setBroken] = useState<string[]>([]);
  const shown = [url, instead].find((option) => option && !broken.includes(option));
  const source = picture(shown, width, height);
  return (
    <View style={[{ width, height, borderRadius: radius, overflow: 'hidden', backgroundColor: palette.raise, alignItems: 'center', justifyContent: 'center' }, style]}>
      {source ? (
        <Image source={source} recyclingKey={shown} style={{ width: '100%', height: '100%' }} contentFit="cover" contentPosition={position} transition={180} priority={eager ? 'high' : 'normal'} cachePolicy="memory-disk" onError={() => shown && setBroken((known) => [...known, shown])} />
      ) : (
        empty ?? <Icon name={icon} size={Math.min(width, height) * 0.28} color={palette.lineStrong} stroke={1.4} />
      )}
      <View pointerEvents="none" style={{ position: 'absolute', inset: 0, borderRadius: radius, borderWidth: size(0.5, 1), borderColor: palette.line }} />
    </View>
  );
}

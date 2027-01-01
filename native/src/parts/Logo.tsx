import { Image } from 'expo-image';
import { useState } from 'react';
import { View } from 'react-native';
import { size, text } from '../look/sizes';
import { lettering } from '../lib/items';
import { Words } from './Words';

type Props = { url?: string; title: string; width?: number; height?: number; centred?: boolean };

/** The title as its own lettering, or in our title face when it has none. Both keep the same room. */
export function Logo({ url, title, width = size(300, 760), height = size(104, 190), centred }: Props) {
  const [broken, setBroken] = useState<string>();
  const long = title.length > 26;
  return (
    <View style={{ width: centred ? '100%' : undefined, maxWidth: '100%', height, justifyContent: 'flex-end', alignItems: centred ? 'center' : 'flex-start' }} accessible accessibilityRole="header" accessibilityLabel={title}>
      {url && broken !== url ? (
        <Image source={lettering(url, width, height)} style={{ width, height, maxWidth: '100%' }} contentFit="contain" contentPosition={centred ? 'bottom' : 'bottom left'} transition={200} onError={() => setBroken(url)} cachePolicy="memory-disk" />
      ) : (
        <Words weight="title" size="title" numberOfLines={2} align={centred ? 'center' : 'left'} adjustsFontSizeToFit style={long ? { fontSize: text.title * 0.72, lineHeight: text.title * 0.8 } : undefined}>{title}</Words>
      )}
    </View>
  );
}

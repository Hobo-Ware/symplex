import { initials } from '@web/lib/format';
import type { Tag } from '@web/lib/types';
import { router } from 'expo-router';
import { View } from 'react-native';
import { palette } from '../look/palette';
import { size, text, tv } from '../look/sizes';
import { Ring } from './Card';
import { Picture } from './Picture';
import { Target } from './Target';
import { Words } from './Words';

export const PERSON = size(100, 184);

export function Face({ name, thumb, width = PERSON }: { name: string; thumb?: string; width?: number }) {
  const letters = (
    <View style={{ width, height: width, backgroundColor: palette.washStrong, alignItems: 'center', justifyContent: 'center' }}>
      <Words weight="heading" tone="soft" style={{ fontSize: text.xl, lineHeight: text.xl * 1.2 }}>{initials(name)}</Words>
    </View>
  );
  return <Picture url={thumb} width={width} height={width} radius={width / 2} empty={letters} position="top" />;
}

export function Person({ person, onFocus }: { person: Tag; onFocus?: () => void }) {
  return (
    <Target role="link" label={[person.tag, person.role].filter(Boolean).join(', ')} lift={tv ? 1.08 : 1} onFocus={onFocus} onPress={() => router.push({ pathname: '/person/[id]', params: { id: String(person.id), name: person.tag, ...(person.thumb ? { thumb: person.thumb } : {}) } })} style={{ width: PERSON }}>
      {(reach) => (
        <View style={{ gap: size(8, 18), alignItems: 'center' }}>
          <View>
            <Face name={person.tag} thumb={person.thumb} />
            {tv ? <Ring reach={reach} radius={PERSON / 2} /> : null}
          </View>
          <View style={{ alignSelf: 'stretch', marginHorizontal: size(-4, -10) }}>
            <Words size="xs" weight="medium" align="center" numberOfLines={1} adjustsFontSizeToFit={tv} minimumFontScale={0.78}>{person.tag}</Words>
            <Words size="xs" tone="faint" align="center" numberOfLines={1}>{person.role || ' '}</Words>
          </View>
        </View>
      )}
    </Target>
  );
}

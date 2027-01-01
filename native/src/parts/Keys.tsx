import { TVFocusGuideView, View } from 'react-native';
import Animated, { interpolateColor, useAnimatedStyle } from 'react-native-reanimated';
import { palette } from '../look/palette';
import { far, round } from '../look/sizes';
import { Icon, type IconName } from './Icon';
import { type Reach, Target } from './Target';
import { Words } from './Words';

const ROWS = ['abcdef', 'ghijkl', 'mnopqr', 'stuvwx', 'yz1234', '567890'];
const KEY = far(82);
const GAP = far(10);

/** A keyboard that stays beside the results, so each letter shows what it found at once. */
export function Keys({ text, onText }: { text: string; onText: (next: string) => void }) {
  return (
    <View style={{ gap: far(28) }}>
      <View style={{ height: far(84), flexDirection: 'row', alignItems: 'center', gap: far(16), borderBottomWidth: far(3), borderColor: palette.lineStrong }}>
        <Icon name="search" color={palette.faint} />
        <Words size="xl" numberOfLines={1} ellipsizeMode="head" tone={text ? 'text' : 'faint'} style={{ flexShrink: 1 }}>{text || 'Title or person'}</Words>
      </View>
      <TVFocusGuideView autoFocus style={{ gap: GAP }}>
        {ROWS.map((row, n) => (
          <View key={row} style={{ flexDirection: 'row', gap: GAP }}>
            {[...row].map((letter, at) => (
              <Target key={letter} label={letter} first={n === 0 && at === 0} onPress={() => onText(text + letter)}>{(reach) => <Key reach={reach} letter={letter} width={KEY} />}</Target>
            ))}
          </View>
        ))}
        <View style={{ flexDirection: 'row', gap: GAP }}>
          {([['Space', 'space', () => onText(text && !text.endsWith(' ') ? `${text} ` : text)], ['Delete', 'erase', () => onText(text.slice(0, -1))], ['Clear', 'close', () => onText('')]] as [string, IconName, () => void][]).map(([label, icon, run]) => (
            <Target key={label} label={label} onPress={run}>{(reach) => <Key reach={reach} icon={icon} width={KEY * 2 + GAP} />}</Target>
          ))}
        </View>
      </TVFocusGuideView>
    </View>
  );
}

function Key({ reach, letter, icon, width }: { reach: Reach; letter?: string; icon?: IconName; width: number }) {
  const box = useAnimatedStyle(() => ({ backgroundColor: interpolateColor(reach.focus.value, [0, 1], ['rgba(240, 244, 244, 0)', palette.text]), borderColor: interpolateColor(reach.focus.value, [0, 1], [palette.line, palette.text]) }));
  const ink = reach.focused ? palette.bg : palette.text;
  return (
    <Animated.View style={[{ width, height: far(74), borderRadius: round.s, borderWidth: far(2), alignItems: 'center', justifyContent: 'center' }, box]}>
      {icon ? <Icon name={icon} color={ink} /> : <Words weight="medium" style={{ color: ink }}>{letter}</Words>}
    </Animated.View>
  );
}

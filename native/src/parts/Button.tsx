import { type ComponentRef, type Ref } from 'react';
import { ActivityIndicator, type StyleProp, View, type ViewStyle } from 'react-native';
import Animated, { FadeIn, interpolateColor, useAnimatedStyle } from 'react-native-reanimated';
import { palette } from '../look/palette';
import { far, round, size, tv } from '../look/sizes';
import { Icon, type IconName } from './Icon';
import { type Reach, Target } from './Target';
import { Words } from './Words';

type Props = { label: string; icon?: IconName; fill?: boolean; main?: boolean; short?: boolean; on?: boolean; busy?: boolean; first?: boolean; onPress: () => void; onFocus?: () => void; style?: StyleProp<ViewStyle>; ref?: Ref<ComponentRef<typeof View>> };

export const TALL = size(46, 76);
const NAME = far(360);

/** An outline that fills with light when the remote is on it. `short` shows the icon alone. */
export function Button({ label, icon, fill, main, short, on, busy, first, onPress, onFocus, style, ref }: Props) {
  return (
    <Target ref={ref} label={label} onPress={onPress} onFocus={onFocus} first={first} state={{ selected: on, busy }} style={style} disabled={busy}>
      {(reach) => <Face {...{ label, icon, fill, main, short, on, busy, reach }} />}
    </Target>
  );
}

function Face({ label, icon, fill, main, short, on, busy, reach }: Omit<Props, 'onPress'> & { reach: Reach }) {
  const line = main || on ? palette.accent : palette.lineStrong;
  const box = useAnimatedStyle(() => ({
    backgroundColor: interpolateColor(reach.focus.value, [0, 1], ['rgba(11, 15, 17, 0.42)', palette.text]),
    borderColor: interpolateColor(reach.focus.value, [0, 1], [line, palette.text]),
  }));
  const ink = reach.focused ? palette.bg : main || on ? palette.accent : palette.text;
  return (
    <Animated.View style={[{ height: TALL, minWidth: TALL, borderRadius: round.full, borderWidth: size(1.5, 2.5), flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: size(8, 14), paddingHorizontal: short ? 0 : size(20, 36) }, box]}>
      {busy ? <ActivityIndicator size="small" color={ink} /> : icon ? <Icon name={icon} size={size(20, 32)} color={ink} fill={fill} /> : null}
      {short ? null : <Words size={size(1, 2) === 1 ? 'm' : 's'} weight="medium" numberOfLines={1} style={{ color: ink }}>{label}</Words>}
      {short && tv && reach.focused ? <Animated.View entering={FadeIn.duration(160)} pointerEvents="none" style={{ position: 'absolute', top: TALL + far(6), width: NAME, left: (TALL - NAME) / 2 }}><Words size="xs" weight="medium" align="center" numberOfLines={1}>{label}</Words></Animated.View> : null}
    </Animated.View>
  );
}

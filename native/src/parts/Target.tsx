import { type ComponentRef, type ReactNode, type Ref, useEffect, useImperativeHandle, useRef, useState } from 'react';
import { type AccessibilityState, Platform, Pressable, type StyleProp, View, type ViewStyle } from 'react-native';
import Animated, { Easing, type SharedValue, useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { tv } from '../look/sizes';

export type Reach = { focused: boolean; focus: SharedValue<number> };

type Props = {
  children: (reach: Reach) => ReactNode;
  label: string;
  hint?: string;
  state?: AccessibilityState;
  role?: 'button' | 'link' | 'tab' | 'menuitem' | 'switch';
  onPress?: () => void;
  onLongPress?: () => void;
  onFocus?: () => void;
  onBlur?: () => void;
  lift?: number;
  first?: boolean;
  disabled?: boolean;
  reachable?: boolean;
  style?: StyleProp<ViewStyle>;
  ref?: Ref<ComponentRef<typeof View>>;
};

const PRESSED = 0.965;
const nativeTV = tv && Platform.OS !== 'web';
const LAID_OUT = 50;
export const GLIDE = Easing.bezier(0.22, 0.8, 0.24, 1);

/** Everything a person can press. A finger makes it give way, and a remote lifts it towards them. */
export function Target({ children, label, hint, state, role = 'button', onPress, onLongPress, onFocus, onBlur, lift = 1.05, first, disabled, reachable = true, style, ref }: Props) {
  const [focused, setFocused] = useState(false);
  const focus = useSharedValue(0);
  const press = useSharedValue(0);
  const own = useRef<ComponentRef<typeof View>>(null);
  useImperativeHandle(ref, () => own.current!, []);
  // tvOS drops a preferred focus asked for before the view has a size, and Android one asked for on a screen that is not shown. Neither asks again.
  useEffect(() => {
    if (!nativeTV || !first) return;
    const timer = setTimeout(() => (own.current as unknown as { requestTVFocus?: () => void } | null)?.requestTVFocus?.(), LAID_OUT);
    return () => clearTimeout(timer);
  }, [first]);
  const moving = useAnimatedStyle(() => ({ transform: [{ scale: (1 + (lift - 1) * focus.value) * (1 - (1 - PRESSED) * press.value) }] }));
  return (
    <Pressable
      ref={own}
      accessible
      accessibilityRole={role}
      accessibilityLabel={label}
      accessibilityHint={hint}
      accessibilityState={state}
      disabled={disabled}
      focusable={reachable}
      onPress={onPress}
      onLongPress={onLongPress}
      delayLongPress={420}
      hasTVPreferredFocus={tv && first}
      tvParallaxProperties={{ enabled: false }}
      onFocus={() => {
        setFocused(true);
        focus.set(withTiming(1, { duration: 200, easing: GLIDE }));
        onFocus?.();
      }}
      onBlur={() => {
        setFocused(false);
        focus.set(withTiming(0, { duration: 260, easing: GLIDE }));
        onBlur?.();
      }}
      onPressIn={() => (press.set(withTiming(1, { duration: 90 })))}
      onPressOut={() => (press.set(withTiming(0, { duration: 220, easing: GLIDE })))}
      style={[focused && tv && { zIndex: 2 }, style]}
    >
      <Animated.View style={moving}>{children({ focused, focus })}</Animated.View>
    </Pressable>
  );
}

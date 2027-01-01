import type { ReactNode } from 'react';
import { KeyboardAvoidingView, Platform, ScrollView, useWindowDimensions, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { gutter, size, tablet, tv } from '../look/sizes';
import { Backdrop } from '../parts/Backdrop';
import { Mark } from '../parts/Mark';
import { Words } from '../parts/Words';

/** The pages before the library: what to do on one side, and the doing on the other. */
export function Entrance({ title, text, children }: { title: string; text: string; children: ReactNode }) {
  const window = useWindowDimensions();
  const edge = useSafeAreaInsets();
  const split = tv || (tablet && window.width > window.height);
  return (
    <View style={{ flex: 1 }}>
      <Backdrop />
      <KeyboardAvoidingView style={{ flex: 1 }} behavior={Platform.OS === 'ios' && !tv ? 'padding' : undefined}>
        <ScrollView contentContainerStyle={{ flexGrow: 1, justifyContent: 'center', padding: gutter, paddingTop: edge.top + gutter, paddingBottom: edge.bottom + gutter }} keyboardShouldPersistTaps="handled" showsVerticalScrollIndicator={false}>
          <View style={{ flexDirection: split ? 'row' : 'column', alignItems: split ? 'center' : 'stretch', alignSelf: 'center', gap: split ? size(72, 180) : 32, width: '100%', maxWidth: split ? size(960, 1560) : 420 }}>
            <View style={{ flex: split ? 1 : undefined, gap: size(10, 22), alignItems: split ? 'flex-start' : 'center' }}>
              <Mark size={size(64, 120)} />
              <Words size="title" weight="title" align={split ? 'left' : 'center'} style={{ marginTop: size(10, 20), fontSize: size(32, 72), lineHeight: size(36, 80) }} accessibilityRole="header">{title}</Words>
              <Words tone="soft" size={tv ? 'm' : 'l'} align={split ? 'left' : 'center'}>{text}</Words>
            </View>
            <View style={{ flex: split ? 1 : undefined, gap: size(16, 30) }}>{children}</View>
          </View>
        </ScrollView>
      </KeyboardAvoidingView>
    </View>
  );
}

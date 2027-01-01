import { useLocalSearchParams } from 'expo-router';
import { StatusBar } from 'expo-status-bar';
import { VideoView } from 'expo-video';
import { type ComponentRef, useEffect, useRef } from 'react';
import { StyleSheet, View } from 'react-native';
import Animated, { useAnimatedStyle, useDerivedValue, withTiming } from 'react-native-reanimated';
import { tv } from '../../look/sizes';
import { turnFor } from '../../lib/turn';
import { Notice } from '../../parts/Notice';
import { FarControls } from '../../player/Controls.far';
import { HandControls } from '../../player/Controls.hand';
import { useWatch } from '../../player/watch';

export default function WatchPage() {
  const { id, from } = useLocalSearchParams<{ id: string; from?: string }>();
  const watch = useWatch(id, from);
  const view = useRef<ComponentRef<typeof VideoView>>(null);
  const { shown } = watch;
  const seen = useDerivedValue(() => withTiming(shown ? 1 : 0, { duration: shown ? 320 : 120 }));
  const arriving = useAnimatedStyle(() => ({ opacity: seen.value }));
  useEffect(() => {
    turnFor('film');
    return () => turnFor('pages');
  }, []);
  return (
    <View style={{ flex: 1, backgroundColor: '#000' }}>
      <StatusBar hidden animated />
      <Animated.View style={[StyleSheet.absoluteFill, arriving]}>
        <VideoView ref={view} player={watch.player} nativeControls={false} contentFit="contain" style={StyleSheet.absoluteFill} allowsPictureInPicture={!tv} startsPictureInPictureAutomatically={!tv} />
      </Animated.View>
      {watch.failure ? <Notice icon="offline" title="This did not play" text={watch.failure} action="Try again" onAction={watch.retry} /> : tv ? <FarControls watch={watch} /> : null}
      {tv ? null : <HandControls watch={watch} pip={() => void view.current?.startPictureInPicture()} />}
    </View>
  );
}

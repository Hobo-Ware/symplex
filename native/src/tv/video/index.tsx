import { type ComponentRef, useEffect, useRef, useState } from 'react';
import { type StyleProp, View, type ViewStyle } from 'react-native';
import { VideoPlayer } from './player';

export { VideoPlayer };

export function useVideoPlayer(_source: null, setup?: (player: VideoPlayer) => void) {
  const [player] = useState(() => {
    const made = new VideoPlayer();
    setup?.(made);
    return made;
  });
  useEffect(() => () => player.release(), [player]);
  return player;
}

export function VideoView({ player, contentFit = 'contain', style }: { player: VideoPlayer; contentFit?: 'contain' | 'cover' | 'fill'; style?: StyleProp<ViewStyle> }) {
  const box = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    player.fit(contentFit);
    return player.show(box.current as unknown as HTMLElement);
  }, [player, contentFit]);
  return <View ref={box} pointerEvents="none" style={style} />;
}

export const VideoAirPlayButton = () => null;

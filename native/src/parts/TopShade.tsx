import { View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

/** Keeps the clock readable while artwork scrolls under it. */
export function TopShade() {
  const { top } = useSafeAreaInsets();
  return <View pointerEvents="none" style={{ position: 'absolute', top: 0, left: 0, right: 0, height: top * 1.5, experimental_backgroundImage: 'linear-gradient(to bottom, rgba(11, 15, 17, 0.82) 0%, rgba(11, 15, 17, 0.62) 50%, rgba(11, 15, 17, 0.2) 82%, rgba(11, 15, 17, 0) 100%)' }} />;
}

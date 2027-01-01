import { Image, StyleSheet } from 'react-native';

/** Dark colour fades show steps on most screens. This almost invisible grain hides them. */
export function Grain() {
  return <Image source={require('../../assets/grain.png')} resizeMode="repeat" fadeDuration={0} accessible={false} style={[StyleSheet.absoluteFill, { width: '100%', height: '100%' }]} />;
}

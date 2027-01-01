import Svg, { Defs, LinearGradient, Path, Rect, Stop } from 'react-native-svg';

export function Mark({ size }: { size: number }) {
  return (
    <Svg width={size} height={size} viewBox="0 0 64 64">
      <Defs>
        <LinearGradient id="a" x1="0" y1="0" x2="1" y2="1"><Stop stopColor="#8ff0d6" /><Stop offset="1" stopColor="#3fb8a6" /></LinearGradient>
        <LinearGradient id="b" x1="1" y1="0" x2="0" y2="1"><Stop stopColor="#e9fff8" /><Stop offset="1" stopColor="#9fdccf" /></LinearGradient>
      </Defs>
      <Rect width="64" height="64" rx="15" fill="#10181a" />
      <Path d="M15 16.5v31a2.6 2.6 0 0 0 4 2.2L44 34.2a2.6 2.6 0 0 0 0-4.4L19 14.3a2.6 2.6 0 0 0-4 2.2Z" fill="url(#a)" />
      <Path d="M49 16.5v31a2.6 2.6 0 0 1-4 2.2L20 34.2a2.6 2.6 0 0 1 0-4.4L45 14.3a2.6 2.6 0 0 1 4 2.2Z" fill="url(#b)" fillOpacity=".62" />
    </Svg>
  );
}

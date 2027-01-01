import { Platform as Web } from 'react-native-web';

export const Platform = { OS: 'web' as const, isTV: true, Version: Web.OS, select: <T,>(choices: Record<string, T>) => ('web' in choices ? choices.web : choices.default) };
export default Platform;

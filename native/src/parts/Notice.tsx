import { View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { palette } from '../look/palette';
import { gutter, size, tv } from '../look/sizes';
import { Button } from './Button';
import { goBack } from './PageHead';
import { Icon, type IconName } from './Icon';
import { Words } from './Words';

type Props = { icon: IconName; title: string; text?: string; action?: string; onAction?: () => void; back?: boolean };

/** What a page says when it has nothing to show, always with a way on. */
export function Notice({ icon, title, text, action, onAction, back }: Props) {
  const edge = useSafeAreaInsets();
  return (
    <View style={{ flex: 1, alignItems: 'center', justifyContent: 'center', padding: gutter, gap: size(8, 16) }}>
      {back && !tv ? <View style={{ position: 'absolute', top: edge.top + 5, left: gutter - 4 }}><Button label="Back" icon="back" short onPress={goBack} /></View> : null}
      <Icon name={icon} size={size(40, 76)} color={palette.faint} stroke={1.4} />
      <Words size="xl" weight="heading" align="center" style={{ marginTop: size(8, 12) }}>{title}</Words>
      {text ? <Words tone="soft" align="center" style={{ maxWidth: size(320, 760) }}>{text}</Words> : null}
      {action && onAction ? <Button label={action} onPress={onAction} first style={{ marginTop: size(12, 24) }} /> : null}
    </View>
  );
}

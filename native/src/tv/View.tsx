import { type ComponentProps, useLayoutEffect } from 'react';
import { View as Web, type ViewProps } from 'react-native-web';
import { watchLayout } from './layout';
import { useNode } from './refs';
import { css } from './style';

export type Props = ViewProps & ComponentProps<typeof Web> & { ref?: React.Ref<HTMLElement>; dataSet?: Record<string, string | undefined> };

export function View({ style, ref, onLayout, dataSet, ...rest }: Props) {
  const [node, set] = useNode(ref);
  const made = css(style);
  useLayoutEffect(() => {
    for (const [name, value] of made.vars) node.current?.style.setProperty(name, value);
  });
  const measured = !!onLayout;
  useLayoutEffect(() => (measured && node.current ? watchLayout(node.current, onLayout!) : undefined), [measured]);
  return <Web {...rest} ref={set} style={made.style} dataSet={{ ...dataSet, ...made.mark }} />;
}
export default View;

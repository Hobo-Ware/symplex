import { useLayoutEffect, useRef } from 'react';
import { TextInput as Web, type TextInputProps } from 'react-native-web';
import { type Item, items, prefer } from './focus';
import { useNode } from './refs';
import { css } from './style';

type Props = TextInputProps & { ref?: React.Ref<HTMLInputElement>; hasTVPreferredFocus?: boolean };

export function TextInput({ style, ref, hasTVPreferredFocus, onFocus, onBlur, onSubmitEditing, returnKeyType, ...rest }: Props) {
  const item = useRef<Item>({}).current;
  const [node, set] = useNode<HTMLInputElement>(ref, (input) => void items.set(input, item));
  Object.assign(item, {
    press: () => node.current?.focus(),
    focus: () => onFocus?.({} as never),
    blur: () => {
      node.current?.blur();
      onBlur?.({} as never);
    },
    submit: () => onSubmitEditing?.({ nativeEvent: { text: node.current?.value ?? '' } } as never),
    next: returnKeyType === 'next',
    preferred: hasTVPreferredFocus,
  });
  useLayoutEffect(() => {
    if (hasTVPreferredFocus && node.current) prefer(node.current);
  }, [hasTVPreferredFocus]);
  return <Web {...rest} ref={set as never} returnKeyType={returnKeyType} style={css(style).style} dataSet={{ tvf: '' }} />;
}
export default TextInput;

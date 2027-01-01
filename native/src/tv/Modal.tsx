import { type ReactNode, useLayoutEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { backs } from './backhandler';
import { look, scopes } from './focus';

export function Modal({ children, visible = true, onRequestClose }: { children?: ReactNode; visible?: boolean; onRequestClose?: () => void }) {
  const [host] = useState(() => {
    const layer = document.createElement('div');
    layer.style.cssText = 'position:fixed;left:0;top:0;width:100%;height:100%;display:flex;flex-direction:column;z-index:10';
    return layer;
  });
  useLayoutEffect(() => {
    if (!visible) return;
    document.body.appendChild(host);
    scopes.push(host);
    const close = () => (onRequestClose?.(), true);
    backs.unshift(close);
    return () => {
      scopes.splice(scopes.indexOf(host), 1);
      backs.splice(backs.indexOf(close), 1);
      host.remove();
      look();
    };
  }, [visible]);
  return visible ? createPortal(children, host) : null;
}
export default Modal;

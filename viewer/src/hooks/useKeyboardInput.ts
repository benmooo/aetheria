import { useEffect, useRef } from 'react';
import { Buttons, type InputSnapshot } from '../engine/types';

export function useKeyboardInput() {
  const inputRef = useRef<InputSnapshot>({
    moveX: 0,
    moveY: 0,
    aimX: 32767,
    aimY: 0,
    buttons: 0,
  });
  const keysRef = useRef<Set<string>>(new Set());

  // Keyboard bindings for live playtesting.
  useEffect(() => {
    const syncKeys = () => {
      const k = keysRef.current;
      let mx = 0;
      let my = 0;
      if (k.has('KeyA') || k.has('ArrowLeft')) mx -= 1;
      if (k.has('KeyD') || k.has('ArrowRight')) mx += 1;
      if (k.has('KeyW') || k.has('ArrowUp')) my -= 1;
      if (k.has('KeyS') || k.has('ArrowDown')) my += 1;
      inputRef.current.moveX = mx;
      inputRef.current.moveY = my;
      let btn = inputRef.current.buttons & (Buttons.PRIMARY | Buttons.SECONDARY);
      if (k.has('Space')) btn |= Buttons.DASH;
      if (k.has('KeyE')) btn |= Buttons.INTERACT;
      if (k.has('KeyQ')) btn |= Buttons.USE_ITEM;
      inputRef.current.buttons = btn;
    };

    const onDown = (e: KeyboardEvent) => {
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLTextAreaElement ||
        e.target instanceof HTMLSelectElement
      ) {
        return;
      }
      keysRef.current.add(e.code);
      if (e.code === 'Space' || e.code.startsWith('Arrow')) {
        e.preventDefault();
      }
      syncKeys();
    };

    const onUp = (e: KeyboardEvent) => {
      keysRef.current.delete(e.code);
      syncKeys();
    };

    window.addEventListener('keydown', onDown);
    window.addEventListener('keyup', onUp);
    return () => {
      window.removeEventListener('keydown', onDown);
      window.removeEventListener('keyup', onUp);
    };
  }, []);

  return inputRef;
}

import { useCallback, useRef } from "react";

/**
 * Grace window (ms) after `compositionend` during which a `keydown` event is
 * still treated as part of IME composition. Covers WebKit / macOS WKWebView
 * firing `compositionend` just before the confirming `Enter` `keydown`
 * (WebKit bug #165004).
 */
export const IME_COMPOSITION_END_GRACE_MS = 50;

export interface ImeKeyEventLike {
  isComposing?: boolean;
  keyCode?: number;
  nativeEvent?: {
    isComposing?: boolean;
    keyCode?: number;
  };
}

/**
 * Returns true if a keyboard event is part of an active IME composition
 * (Chinese, Japanese, Korean, dead keys) and must not trigger submit, cancel,
 * or navigation shortcuts.
 */
export function isImeEvent(
  event: ImeKeyEventLike,
  composedAtMs?: number,
  nowMs: number = Date.now(),
): boolean {
  if (event.isComposing || event.nativeEvent?.isComposing) return true;
  if (event.keyCode === 229 || event.nativeEvent?.keyCode === 229) return true;
  if (composedAtMs !== undefined) {
    const elapsed = nowMs - composedAtMs;
    if (elapsed >= 0 && elapsed <= IME_COMPOSITION_END_GRACE_MS) return true;
  }
  return false;
}

/**
 * Tracks IME composition state on an input or textarea, including the brief
 * post-`compositionend` window where WebKit dispatches the confirming Enter.
 */
export function useImeGuard() {
  const composingRef = useRef(false);
  const composedAtRef = useRef<number | undefined>(undefined);

  const onCompositionStart = useCallback(() => {
    composingRef.current = true;
    composedAtRef.current = undefined;
  }, []);

  const onCompositionEnd = useCallback(() => {
    composingRef.current = false;
    composedAtRef.current = Date.now();
  }, []);

  const isComposing = useCallback(
    (event: ImeKeyEventLike) =>
      composingRef.current || isImeEvent(event, composedAtRef.current),
    [],
  );

  return { onCompositionStart, onCompositionEnd, isComposing };
}

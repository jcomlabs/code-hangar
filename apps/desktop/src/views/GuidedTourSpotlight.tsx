import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import type { DialogReturnFocus } from "../dialogFocus";
import { tourReplayHint, tourSkipHelp, type GuidedTourMode, type TourFinishChoice, type TourStep } from "./GuidedTour";

// The spotlight of the guided tour. Kept apart from the steps and copy
// (GuidedTour.tsx) so the main bundle doesn't carry it: it loads when a tour
// starts.

interface SpotRect {
  top: number;
  left: number;
  width: number;
  height: number;
}

const CARD_WIDTH = 360;
const GAP = 12;

export function tourCardPosition(rect: SpotRect, viewportWidth: number, viewportHeight: number, measuredHeight: number) {
  const width = Math.min(CARD_WIDTH, Math.max(0, viewportWidth - GAP * 2));
  const height = Math.min(measuredHeight, Math.max(0, viewportHeight - GAP * 2));
  const below = rect.top + rect.height + GAP;
  const above = rect.top - height - GAP;
  let preferredTop = below + height <= viewportHeight - GAP ? below : above;
  let preferredLeft = rect.left;
  if (below + height > viewportHeight - GAP && above < GAP) {
    // A short window can have no vertical room. Prefer a clear side instead of
    // clamping the card over the very control the tutorial is explaining.
    if (rect.left + rect.width + GAP + width <= viewportWidth - GAP) {
      preferredLeft = rect.left + rect.width + GAP;
      preferredTop = rect.top;
    } else if (rect.left - GAP - width >= GAP) {
      preferredLeft = rect.left - GAP - width;
      preferredTop = rect.top;
    }
  }
  return {
    top: Math.max(GAP, Math.min(preferredTop, viewportHeight - height - GAP)),
    left: Math.max(GAP, Math.min(preferredLeft, viewportWidth - width - GAP)),
    width
  };
}

export function guidedTourArrowAction(
  event: { key: string; defaultPrevented: boolean; altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean },
  editingText: boolean
): "next" | "back" | null {
  if (event.defaultPrevented || editingText || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return null;
  if (event.key === "ArrowRight") return "next";
  if (event.key === "ArrowLeft") return "back";
  // Enter/Space activate the focused button natively, including Back and Skip.
  return null;
}

/**
 * A guided spotlight tour: dims the screen, cuts a hole around the current target
 * element, and shows a tooltip card with Back / Next / Skip. Steps with no selector
 * render a centered card (welcome / wrap-up). Targets are matched by CSS selector,
 * re-measured on every step and on resize/scroll, so the highlight follows the real
 * UI. Esc skips; local ←/→ navigate; Enter activates the focused button.
 */
export function GuidedTour({
  steps,
  mode,
  productName,
  returnFocus,
  onFinish,
  onSkip
}: {
  steps: TourStep[];
  mode: GuidedTourMode;
  productName: string;
  returnFocus?: DialogReturnFocus;
  onFinish: (choice?: TourFinishChoice) => void;
  onSkip: () => void;
}) {
  const [index, setIndex] = useState(0);
  const [rect, setRect] = useState<SpotRect | null>(null);
  const [cardHeight, setCardHeight] = useState(200);
  const cardRef = useRef<HTMLDivElement>(null);
  const [viewport, setViewport] = useState(() => ({
    width: typeof window === "undefined" ? 1280 : window.innerWidth,
    height: typeof window === "undefined" ? 800 : window.innerHeight
  }));
  const step = steps[index];
  const isLast = index === steps.length - 1;
  const nextButtonRef = useRef<HTMLButtonElement>(null);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onSkip, returnFocus);

  const goNext = useCallback(() => {
    if (isLast) onFinish("primary");
    else setIndex((value) => Math.min(steps.length - 1, value + 1));
  }, [isLast, onFinish, steps.length]);
  const goBack = useCallback(() => setIndex((value) => Math.max(0, value - 1)), []);

  // Run the step's side-effect (e.g. select a demo) when the step changes.
  useEffect(() => {
    step?.before?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [index]);

  useEffect(() => {
    nextButtonRef.current?.focus({ preventScroll: true });
  }, [index]);

  useLayoutEffect(() => {
    const card = cardRef.current;
    if (!card) return;
    const measure = () => setCardHeight(card.getBoundingClientRect().height);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(card);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const resize = () => setViewport({ width: window.innerWidth, height: window.innerHeight });
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);

  // Measure the spotlight target after the side-effect has had a chance to render.
  useLayoutEffect(() => {
    const selector = step?.selector;
    if (!selector) {
      setRect(null);
      return;
    }
    let raf1 = 0;
    let raf2 = 0;
    let lastElement: Element | null = null;
    const measure = () => {
      const element = document.querySelector(selector);
      if (!element) {
        setRect(null);
        return;
      }
      if (element !== lastElement) {
        if (lastElement) layout.unobserve(lastElement);
        layout.observe(element);
        element.scrollIntoView({ block: "nearest", inline: "nearest" });
        lastElement = element;
      }
      const r = element.getBoundingClientRect();
      if (r.width === 0 && r.height === 0) {
        setRect(null);
        return;
      }
      setRect((previous) => previous?.top === r.top && previous.left === r.left
        && previous.width === r.width && previous.height === r.height
        ? previous : { top: r.top, left: r.left, width: r.width, height: r.height });
    };
    const scheduleMeasure = () => {
      window.cancelAnimationFrame(raf2);
      raf2 = window.requestAnimationFrame(measure);
    };
    // Lazy routes, sidebar auto-collapse and wrapped tabs can move an already
    // mounted target after the initial two frames. Ignore our own overlay writes.
    const mutations = new MutationObserver((records) => {
      if (records.some((record) => !(record.target instanceof Element)
        || !record.target.closest(".tour-overlay"))) scheduleMeasure();
    });
    mutations.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "style", "hidden", "open"] });
    const layout = new ResizeObserver(scheduleMeasure);
    layout.observe(document.documentElement);
    // Two frames: one for the `before` side-effect to commit, one to measure.
    raf1 = window.requestAnimationFrame(() => {
      raf2 = window.requestAnimationFrame(measure);
    });
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", measure, true);
    window.addEventListener("transitionend", scheduleMeasure, true);
    return () => {
      window.cancelAnimationFrame(raf1);
      window.cancelAnimationFrame(raf2);
      mutations.disconnect();
      layout.disconnect();
      window.removeEventListener("resize", measure);
      window.removeEventListener("scroll", measure, true);
      window.removeEventListener("transitionend", scheduleMeasure, true);
    };
  }, [index, step?.selector]);

  const onTourKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    onDialogKeyDown(event);
    const target = event.target as HTMLElement;
    const editingText = Boolean(target.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])'));
    const action = guidedTourArrowAction(event, editingText);
    if (!action) return;
    event.preventDefault();
    event.stopPropagation();
    if (action === "next") goNext();
    else goBack();
  };

  if (!step) return null;

  const viewportHeight = viewport.height;
  const viewportWidth = viewport.width;

  // Place the card under the target if there's room, otherwise above; clamp to the
  // viewport. Centered when there's no target.
  let cardStyle: CSSProperties;
  if (rect) {
    cardStyle = { position: "fixed", ...tourCardPosition(rect, viewportWidth, viewportHeight, cardHeight) };
  } else {
    cardStyle = {
      position: "fixed",
      top: "50%",
      left: "50%",
      transform: "translate(-50%, -50%)",
      width: 440
    };
  }

  return (
    <div ref={dialogRef} className="tour-overlay" role="dialog" aria-modal="true" aria-label={`${productName} welcome tour`} onKeyDown={onTourKeyDown}>
      {rect ? (
        <div
          className="tour-spotlight"
          style={{
            position: "fixed",
            top: rect.top - 6,
            left: rect.left - 6,
            width: rect.width + 12,
            height: rect.height + 12
          }}
        />
      ) : (
        <div className="tour-scrim" />
      )}
      <div ref={cardRef} className="tour-card" style={cardStyle}>
        <div className="tour-step-count">
          Step {index + 1} of {steps.length}
        </div>
        <h3>{step.title}</h3>
        <p>{step.body}</p>
        <div className="tour-actions">
          {/* On the last card a second finish button (Finish) already closes the tour
              exactly as Skip would, so Skip isn't shown beside it. */}
          {isLast && step.secondaryActionLabel ? null : (
            <button type="button" className="tour-skip" onClick={onSkip} data-help={tourSkipHelp(mode, steps)}>
              {mode === "replay" ? "Close tour" : "Skip tour"}
            </button>
          )}
          <div className="tour-nav">
            {index > 0 ? (
              <button type="button" className="tour-back" onClick={goBack} data-help="Show the previous step of the tour again.">
                Back
              </button>
            ) : null}
            {isLast && step.secondaryActionLabel ? (
              <button type="button" className="tour-back tour-finish-secondary" onClick={() => onFinish("secondary")}
                data-help={step.secondaryActionHelp ?? "Close the tour. Nothing changes on your PC."}>
                {step.secondaryActionLabel}
              </button>
            ) : null}
            <button ref={nextButtonRef} data-dialog-initial-focus type="button" className="tour-next" onClick={goNext}
              data-help={isLast ? (step.actionHelp ?? "Close the tour. Nothing changes on your PC.") : "Show the next step of the tour."}>
              {isLast ? (step.actionLabel ?? "Finish tour") : "Next"}
            </button>
          </div>
        </div>
        <p className="tour-replay-hint">{tourReplayHint(mode, Boolean(isLast && step.secondaryActionLabel))}</p>
      </div>
    </div>
  );
}

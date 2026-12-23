import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { AlertTriangle, ArrowRight, Check, Info, X } from "lucide-react";

import { CountUp } from "./ui";

/**
 * Moments are the app's visible acknowledgement layer.
 *
 * Code Hangar already reports everything it does through `statusText`, but a
 * single line in the footer is easy to miss and cannot carry a follow-up. A
 * moment repeats the important half of that message next to the user's
 * attention, for a few seconds, and — where one exists — offers the step that
 * naturally comes next. The status bar keeps its role as the running log; this
 * layer never replaces it.
 */

export type MomentTone = "success" | "info" | "attention";

export interface MomentAction {
  label: string;
  run: () => void;
}

export interface MomentInput {
  tone?: MomentTone;
  title: string;
  detail?: string;
  /** Rendered with a short count-up so a result reads as an achievement. */
  count?: number;
  countLabel?: string;
  action?: MomentAction;
  durationMs?: number;
}

export interface Moment extends MomentInput {
  id: number;
}

export const MOMENT_STACK_LIMIT = 3;
export const MOMENT_DEFAULT_MS = 5200;
export const MOMENT_ACTION_MS = 9000;

/** A moment the user can act on stays long enough to be acted on. */
export function momentDuration(moment: MomentInput): number {
  if (typeof moment.durationMs === "number" && moment.durationMs > 0) return moment.durationMs;
  return moment.action ? MOMENT_ACTION_MS : MOMENT_DEFAULT_MS;
}

/** Newest last, capped so a burst of completions never covers the window. */
export function appendMoment(list: Moment[], moment: Moment): Moment[] {
  const next = [...list, moment];
  return next.length > MOMENT_STACK_LIMIT ? next.slice(next.length - MOMENT_STACK_LIMIT) : next;
}

export function removeMoment(list: Moment[], id: number): Moment[] {
  return list.filter((item) => item.id !== id);
}

export function useMoments() {
  const [moments, setMoments] = useState<Moment[]>([]);
  const nextId = useRef(1);

  const dismissMoment = useCallback((id: number) => {
    setMoments((current) => removeMoment(current, id));
  }, []);

  const showMoment = useCallback((input: MomentInput) => {
    const id = nextId.current;
    nextId.current += 1;
    setMoments((current) => appendMoment(current, { ...input, id }));
    return id;
  }, []);

  const clearMoments = useCallback(() => setMoments([]), []);

  return { moments, showMoment, dismissMoment, clearMoments };
}

function MomentIcon({ tone }: { tone: MomentTone }) {
  if (tone === "attention") return <AlertTriangle size={15} aria-hidden="true" />;
  if (tone === "info") return <Info size={15} aria-hidden="true" />;
  return <Check size={15} aria-hidden="true" />;
}

function MomentCard({
  moment,
  onDismiss,
  reduceMotion
}: {
  moment: Moment;
  onDismiss: (id: number) => void;
  reduceMotion: boolean;
}) {
  const [paused, setPaused] = useState(false);
  const tone = moment.tone ?? "success";

  useEffect(() => {
    if (paused) return;
    const timer = setTimeout(() => onDismiss(moment.id), momentDuration(moment));
    return () => clearTimeout(timer);
  }, [moment, onDismiss, paused]);

  return (
    <div
      className="moment-card"
      data-tone={tone}
      role={tone === "attention" ? "alert" : undefined}
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => setPaused(false)}
      onFocus={() => setPaused(true)}
      onBlur={() => setPaused(false)}
    >
      <span className="moment-mark" aria-hidden="true">
        <MomentIcon tone={tone} />
      </span>
      <div className="moment-body">
        <strong className="moment-title">{moment.title}</strong>
        {typeof moment.count === "number" ? (
          <span className="moment-count">
            <CountUp value={moment.count} startFrom={0} reduceMotion={reduceMotion} announceFinal />
            {moment.countLabel ? <span className="moment-count-label"> {moment.countLabel}</span> : null}
          </span>
        ) : null}
        {moment.detail ? <span className="moment-detail">{moment.detail}</span> : null}
        {moment.action ? (
          <button
            type="button"
            className="moment-action"
            data-help={`${moment.action.label}. This also closes the message.`}
            onClick={() => {
              onDismiss(moment.id);
              moment.action?.run();
            }}
          >
            {moment.action.label} <ArrowRight size={13} aria-hidden="true" />
          </button>
        ) : null}
      </div>
      <button
        type="button"
        className="moment-close"
        aria-label={`Dismiss: ${moment.title}`}
        data-help="Close this message. Nothing else changes."
        onClick={() => onDismiss(moment.id)}
      >
        <X size={13} aria-hidden="true" />
      </button>
    </div>
  );
}

export function MomentStack({
  moments,
  onDismiss,
  reduceMotion,
  pinned = null
}: {
  moments: Moment[];
  onDismiss: (id: number) => void;
  reduceMotion: boolean;
  /** A card that stays until the person answers it (the shrink suggestion), above the moments. */
  pinned?: ReactNode;
}) {
  // The live region stays mounted even when empty: a region that appears
  // together with its first card is often not announced at all.
  return (
    <div className="moment-stack" aria-live="polite" aria-atomic="false">
      {pinned}
      {moments.map((moment) => (
        <MomentCard key={moment.id} moment={moment} onDismiss={onDismiss} reduceMotion={reduceMotion} />
      ))}
    </div>
  );
}

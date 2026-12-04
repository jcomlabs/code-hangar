import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import {
  MOMENT_ACTION_MS,
  MOMENT_DEFAULT_MS,
  MOMENT_STACK_LIMIT,
  MomentStack,
  appendMoment,
  momentDuration,
  removeMoment,
  type Moment
} from "../moments";

const moment = (id: number, extra: Partial<Moment> = {}): Moment => ({
  id,
  title: `Moment ${id}`,
  ...extra
});

describe("moment lifetime", () => {
  it("keeps an actionable moment on screen long enough to act on it", () => {
    expect(momentDuration({ title: "Compacted" })).toBe(MOMENT_DEFAULT_MS);
    expect(momentDuration({ title: "Added", action: { label: "Open", run: () => {} } })).toBe(MOMENT_ACTION_MS);
    expect(MOMENT_ACTION_MS).toBeGreaterThan(MOMENT_DEFAULT_MS);
  });

  it("honours an explicit duration and ignores a nonsensical one", () => {
    expect(momentDuration({ title: "Custom", durationMs: 2000 })).toBe(2000);
    expect(momentDuration({ title: "Zero", durationMs: 0 })).toBe(MOMENT_DEFAULT_MS);
    expect(momentDuration({ title: "Negative", durationMs: -1 })).toBe(MOMENT_DEFAULT_MS);
  });
});

describe("moment stack", () => {
  it("shows the newest moments and never covers the window during a burst", () => {
    let list: Moment[] = [];
    for (let id = 1; id <= MOMENT_STACK_LIMIT + 3; id += 1) {
      list = appendMoment(list, moment(id));
    }

    expect(list).toHaveLength(MOMENT_STACK_LIMIT);
    expect(list[list.length - 1].id).toBe(MOMENT_STACK_LIMIT + 3);
    expect(list.some((item) => item.id === 1)).toBe(false);
  });

  it("removes only the dismissed moment", () => {
    const list = [moment(1), moment(2), moment(3)];

    expect(removeMoment(list, 2).map((item) => item.id)).toEqual([1, 3]);
    expect(removeMoment(list, 99)).toHaveLength(3);
  });
});

describe("moment rendering", () => {
  it("keeps an empty live region mounted so the first moment is announced", () => {
    // A live region that appears together with its first card is often not
    // read at all, so the container exists from mount (UI-6). It is fixed,
    // has no padding or background and takes no clicks, so it stays invisible.
    const html = renderToStaticMarkup(
      createElement(MomentStack, { moments: [], onDismiss: () => {}, reduceMotion: false })
    );

    expect(html).toBe('<div class="moment-stack" aria-live="polite" aria-atomic="false"></div>');
  });

  it("announces the completion, its count and the step that follows", () => {
    const html = renderToStaticMarkup(
      createElement(MomentStack, {
        moments: [
          moment(1, {
            title: "Deep Scan added your projects",
            count: 4,
            countLabel: "projects now mapped",
            detail: "2 more candidates are listed for you to review.",
            action: { label: "Review what was found", run: () => {} }
          })
        ],
        onDismiss: () => {},
        reduceMotion: false
      })
    );

    expect(html).toContain('aria-live="polite"');
    expect(html).toContain("Deep Scan added your projects");
    expect(html).toContain("projects now mapped");
    expect(html).toContain("Review what was found");
    expect(html).toContain("Dismiss: Deep Scan added your projects");
    // The moving digits are hidden from screen readers; only the final count is read.
    expect(html).toContain('<span aria-hidden="true">0</span>');
    expect(html).toContain('<span class="visually-hidden">4</span>');
  });

  it("lets the always-mounted container announce ordinary cards, and keeps problems as alerts", () => {
    const success = renderToStaticMarkup(
      createElement(MomentStack, { moments: [moment(1, { count: 3 })], onDismiss: () => {}, reduceMotion: false })
    );
    expect(success).not.toContain('role="status"');

    const attention = renderToStaticMarkup(
      createElement(MomentStack, {
        moments: [moment(1, { tone: "attention", title: "Backup could not finish" })],
        onDismiss: () => {},
        reduceMotion: false
      })
    );
    expect(attention).toContain('role="alert"');
    expect(attention).not.toContain('role="status"');
  });

  it("raises a problem to an alert and leaves ordinary completions polite", () => {
    const html = renderToStaticMarkup(
      createElement(MomentStack, {
        moments: [moment(1, { tone: "attention", title: "Backup could not finish" }), moment(2)],
        onDismiss: () => {},
        reduceMotion: false
      })
    );

    expect(html).toContain('role="alert"');
    expect(html).toContain('data-tone="attention"');
    expect(html).toContain('data-tone="success"');
  });
});

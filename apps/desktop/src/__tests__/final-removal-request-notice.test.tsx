import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { FinalRemovalRequestNotice } from "../views/FinalRemovalRequestNotice";

describe("connected-app final-removal request", () => {
  it("offers inspection and rejection without an approval or deletion form", () => {
    const onRecovery = vi.fn();
    const onReject = vi.fn();
    const html = renderToStaticMarkup(createElement(FinalRemovalRequestNotice, { busy: false, onRecovery, onReject }));
    expect(html).toContain("Review in Recovery");
    expect(html).toContain("does not approve this request or remove files");
    expect(html).toContain("stays pending until you reject it");
    expect(html).not.toContain("Delete permanently");
    expect(html).not.toContain("<input");
    expect(html.match(/<button/g)).toHaveLength(2);
    expect(onRecovery).not.toHaveBeenCalled();
    expect(onReject).not.toHaveBeenCalled();
  });

  it("offers Mark as handled only after the file was deleted, and closes the request the same way Reject does", () => {
    const onRecovery = vi.fn();
    const onReject = vi.fn();
    const html = renderToStaticMarkup(createElement(FinalRemovalRequestNotice, {
      busy: false, handled: true, targetPath: "C:\\held\\a.txt", onRecovery, onReject
    }));
    expect(html).toContain(">Mark as handled</button>");
    expect(html).toContain("the same way Reject does");
    expect(html).not.toContain(">Reject</button>");
    expect(html).not.toContain("Delete permanently");
    expect(html).not.toContain("<input");
    expect(html.match(/<button/g)).toHaveLength(2);
    const pending = renderToStaticMarkup(createElement(FinalRemovalRequestNotice, { busy: false, targetPath: "C:\\held\\a.txt", onRecovery, onReject }));
    expect(pending).not.toContain("Mark as handled");
    expect(pending).toContain(">Reject</button>");
    // Handled mode never tells the person to reject what they are marking as handled.
    expect(html).not.toContain("until you reject it");
    expect(html).toContain("stays open until you mark it as handled");
    expect(pending).toContain("stays pending until you reject it");
    expect(onReject).not.toHaveBeenCalled();
  });

  it("disables both controls while another request is resolving", () => {
    const html = renderToStaticMarkup(createElement(FinalRemovalRequestNotice, { busy: true, onRecovery: vi.fn(), onReject: vi.fn() }));
    expect(html.match(/disabled=""/g)).toHaveLength(2);
  });
});

import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { APP_SUPPORT, APP_SUPPORT_PC_NOTICE } from "../app-support";
import { AppSupportCatalog } from "../views/AppSupportCatalog";

describe("app support catalogue rendering", () => {
  it("declares every app and keeps Local free of connection setup controls", () => {
    const html = renderToStaticMarkup(<AppSupportCatalog />);
    for (const app of APP_SUPPORT) expect(html).toContain(app.label.replaceAll("&", "&amp;"));
    expect(html).not.toContain("Connected AI apps");
    expect(html).not.toContain("Connect this app in Settings");
    // Re-targeted to the current wording of the Connector-only connection row.
    expect(html).not.toContain(">Connection</dt>");
    expect(html).not.toContain("set up a connection");
    expect(html).not.toContain("Everything above works without it.");
  });

  it("does not promise conversations through the generic connection explanation", () => {
    const html = renderToStaticMarkup(<AppSupportCatalog connectorBuild />);
    expect(html.match(/Connect this app in Settings/g)).toHaveLength(3);
    // The VS Code card (the editor itself supplies no conversations) is switched off.
    expect(html).not.toContain("Code Hangar reads no conversations from the editor itself.");
    expect(html).not.toContain("The editor itself is not a conversation source.");
    expect(html).toContain("Not available. Everything above works without it.");
    expect(html).not.toContain("can still discover supported local projects and conversations");
  });

  it("says every listed app was tested on a real install", () => {
    const html = renderToStaticMarkup(<AppSupportCatalog />);
    expect(html).toContain(APP_SUPPORT_PC_NOTICE.replaceAll("'", "&#x27;"));
    expect(html).not.toContain("made-up sample data");
    expect(html.match(/Yes\. Tested on a real install\./g)).toHaveLength(APP_SUPPORT.length);
    expect(html).not.toContain("Not confirmed on a real install");
    expect(html).not.toMatch(/fixture|synthetic/i);
    expect(html).toContain("OpenCode");
    expect(html).toContain("Oh My Pi");
    expect(html).toContain("Hermes");
  });
});

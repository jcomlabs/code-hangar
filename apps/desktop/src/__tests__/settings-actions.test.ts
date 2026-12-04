import { describe, expect, it } from "vitest";

import {
  unregisterProjectConfirmationMessage,
  unregisterRootConfirmationMessage
} from "../settingsActions";

describe("Settings unregister confirmations", () => {
  it("names the exact scan folder and explains that disk files stay untouched", () => {
    const message = unregisterRootConfirmationMessage("C:\\AI\\Projects\\Example");

    expect(message).toContain("Remove C:\\AI\\Projects\\Example from Code Hangar?");
    expect(message).toContain("The folder and its files stay on your PC.");
    // Notes and comments are no longer always lost: the dialog under this
    // message asks to keep or delete them (remove-from-list-dialog.test.tsx),
    // so the message must not say they are forgotten.
    expect(message).toContain("Code Hangar forgets what it read there.");
    expect(message).not.toContain("including your notes and comments");
    expect(message).toContain("add the folder again later");
    expect(message).not.toMatch(/unregister|inventory/i);
  });

  it("gives orphan-project removals the same reversible metadata framing", () => {
    const message = unregisterProjectConfirmationMessage("Example");

    expect(message).toContain("Remove Example from Code Hangar?");
    expect(message).toContain("Its folder and files stay on your PC.");
    expect(message).toContain("Code Hangar forgets what it read there");
    expect(message).not.toContain("including your notes and comments");
    expect(message).toContain("add the project again later");
    expect(message).not.toMatch(/unregister|inventory/i);
  });
});

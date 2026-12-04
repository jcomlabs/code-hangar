// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { presentBackendMessage } from "../backendMessage";

// A save of a file with hidden extra data (an alternate data stream) fails the
// same way on every retry. The engine's wording must never reach the person,
// and the message must not suggest trying again.
const HEADLINE =
  "Not saved: this file carries hidden extra data (an alternate data stream) that Code Hangar can't keep when it saves.";

describe("saving a file with hidden extra data", () => {
  it("maps the engine's stream refusal to plain words", () => {
    const raw =
      "Not saved: Code Hangar couldn't confirm it's still the same file (mutation refuses file stream inventory (2 entries, 1 exact default streams, named/non-default=true)).";
    const message = presentBackendMessage(raw);
    expect(message.code).toBe("notSaved");
    expect(message.tone).toBe("refused");
    expect(message.headline).toBe(HEADLINE);
    expect(message.detail).toBe("Nothing was changed.");
    expect(message.nextStep).toBeNull();
    expect(message.technical).toBe(raw);
    for (const part of [message.headline, message.detail]) {
      expect(part).not.toMatch(/inventory|mutation|named\/non-default|try again/i);
    }
  });

  it("blames the folder, not the file, when a folder around it carries a stream", () => {
    // The shape of bound_fs.rs's refusal for a parent, ancestor or
    // previous-version folder with an alternate data stream.
    const raw =
      "Not saved: Code Hangar couldn't confirm it's still the same file (mutation refuses directory stream inventory (2 entries, 1 exact default streams, named/non-default=true)).";
    const message = presentBackendMessage(raw);
    expect(message.code).toBe("notSaved");
    expect(message.headline).toBe(
      "Not saved: a folder around this file carries hidden extra data (an alternate data stream), so Code Hangar won't change it."
    );
    expect(message.headline).not.toBe(HEADLINE);
    expect(message.detail).toBe("Nothing was changed.");
    expect(message.nextStep).toBeNull();
    for (const part of [message.headline, message.detail]) {
      expect(part).not.toMatch(/inventory|mutation|named\/non-default|try again/i);
    }
  });

  it("keeps operating-system text out of the put-back and legacy download-mark headlines", () => {
    const source = readFileSync(new URL("../../../../crates/hangar-api/src/edit_snapshot.rs", import.meta.url), "utf8");
    // The current exact-handle writer still emits the put-back error. The
    // download-mark text remains a presentation contract for errors retained
    // by older saved activity, even though current saves preserve the mark by
    // writing the same file object in place.
    expect(source).toContain('"Not saved: writing failed ({error}). The file was put back as it was."');
    expect(source).toContain("write_single_file_in_place");
    expect(source).toContain("allow_download_mark: true");
    const putBack = presentBackendMessage(
      "Not saved: writing failed (The disk is full. (os error 112)). The file was put back as it was."
    );
    expect(putBack.code).toBe("notSaved");
    expect(putBack.headline).toBe("Not saved: writing to the file failed, so Code Hangar put it back as it was.");
    expect(putBack.detail).toBe("Nothing was changed.");
    const mark = presentBackendMessage(
      "Not saved: Code Hangar couldn't keep the file's download mark (Access is denied. (os error 5)). Nothing was changed."
    );
    expect(mark.code).toBe("notSaved");
    expect(mark.headline).toBe("Not saved: Code Hangar couldn't keep the file's download mark.");
    expect(mark.detail).toBe("Nothing was changed.");
    for (const message of [putBack, mark]) {
      expect(`${message.headline} ${message.detail ?? ""}`).not.toMatch(/os error/i);
      expect(message.technical).toMatch(/os error/);
    }
  });

  it("says plainly when the count of a file's names can't be checked", () => {
    const source = readFileSync(new URL("../../../../crates/hangar-api/src/edit_snapshot.rs", import.meta.url), "utf8");
    const raw = "Not saved: Code Hangar couldn't check how many names this file has. Nothing was changed.";
    expect(source).toContain(raw);
    const message = presentBackendMessage(raw);
    expect(message.code).toBe("notSaved");
    expect(message.headline).toBe("Not saved: Code Hangar couldn't check how many names this file has.");
    expect(message.detail).toBe("Nothing was changed.");
  });

  it("gives the same words for the save path's own refusal of an oversized download mark", () => {
    // Current saves prove the stream profile through hangar-mutation before
    // recording a previous version. Keep the plain UI mapping stable for that
    // refusal and for activity retained from earlier builds.
    const source = readFileSync(new URL("../../../../crates/hangar-api/src/edit_snapshot.rs", import.meta.url), "utf8");
    const boundSource = readFileSync(new URL("../../../../crates/hangar-mutation/src/bound_fs.rs", import.meta.url), "utf8");
    const raw =
      "Not saved: this file carries hidden extra data (an alternate data stream) that Code Hangar can't keep when it saves. Nothing was changed.";
    expect(source).toContain("inspect_local_edit_file");
    expect(source).toContain("a_download_mark_too_large_to_keep_refuses_the_save");
    expect(boundSource).toContain("DOWNLOAD_MARK_MAX_BYTES");
    expect(boundSource).toContain("platform_open_existing_file_for_text_edit");
    const message = presentBackendMessage(raw);
    expect(message.headline).toBe(HEADLINE);
    expect(message.detail).toBe("Nothing was changed.");
  });

  it("maps the read-only precheck and the in-place write results without rewording them", () => {
    const source = readFileSync(new URL("../../../../crates/hangar-api/src/edit_snapshot.rs", import.meta.url), "utf8");
    const readOnly =
      "Not saved: this file is marked read-only. To change it, clear Read-only in the file's Properties, then save again. Nothing was changed.";
    const incomplete =
      "Not saved: writing failed and the file may be incomplete. The text from before is kept: use Previous versions to put it back.";
    expect(source).toContain(readOnly);
    expect(source).toContain(incomplete);
    const readOnlyMessage = presentBackendMessage(readOnly);
    expect(readOnlyMessage.code).toBe("notSaved");
    expect(readOnlyMessage.headline).toBe("Not saved: this file is marked read-only.");
    expect(`${readOnlyMessage.detail ?? ""} ${readOnlyMessage.nextStep ?? ""}`).toContain("clear Read-only");
    // A save that may have left the file incomplete is never presented as
    // "the file is unchanged".
    const incompleteMessage = presentBackendMessage(incomplete);
    expect(incompleteMessage.headline).toContain("the file may be incomplete");
    expect(`${incompleteMessage.detail ?? ""} ${incompleteMessage.nextStep ?? ""}`).toContain("Previous versions");
    expect(JSON.stringify(incompleteMessage)).not.toMatch(/unchanged|Nothing was changed/);
  });
});

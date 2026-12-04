import { useId, type ReactNode } from "react";

/**
 * A word or phrase a newcomer may not know, with its explanation on hover.
 *
 * The text gets a subtle dotted underline. Pointing at it, or tabbing to it,
 * shows `help` in the status bar at the bottom of the window: the app shell
 * reads the nearest `data-help` on mouseover and focus (App.tsx
 * updateHoverHelp), the same as for every button. Screen readers get the same
 * text as the term's description, from a hidden element it points to. No native
 * `title` tooltip: it would show a second, unstyled copy.
 *
 * Use it only in plain text, never inside a button, a link, a summary or a
 * label: those are already controls with their own help. The words of each
 * explanation follow docs/voice-and-terms.md ("Hover help on words").
 */
export function Term({ help, children }: { help: string; children: ReactNode }) {
  const id = useId();
  return (
    <>
      <span className="term" tabIndex={0} data-help={help} aria-describedby={id}>{children}</span>
      {/* display:none even where a stylesheet sets `span { display: … }`; a hidden
          element still gives its text to aria-describedby. */}
      <span id={id} hidden style={{ display: "none" }}>{help}</span>
    </>
  );
}

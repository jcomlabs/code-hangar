import { useEffect, useState } from "react";
import { call } from "../api";
import { backendErrorLine } from "../backendMessage";

/**
 * Settings › System (AI Connector only): whether Code Hangar may go online.
 * Allowing it happens only through the Windows question the first time Code Hangar
 * would connect; this card can only show the answer and take it back.
 */
export default function InternetUseCard() {
  const [allowed, setAllowed] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    call<boolean>("internet_use_allowed", undefined, async () => false)
      .then((value) => { if (current) setAllowed(value); })
      .catch((reason: unknown) => { if (current) setError(backendErrorLine(reason, "read this setting")); });
    return () => { current = false; };
  }, []);

  const takeBack = async () => {
    setBusy(true);
    setError(null);
    try {
      setAllowed(await call<boolean>("internet_use_revoke", undefined, async () => false));
    } catch (reason) {
      setError(backendErrorLine(reason, "take back the permission", { unchanged: "The setting wasn't changed." }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="dashboard-card" data-help="Whether Code Hangar may connect to the internet. It asks you the first time it would, with a Windows question.">
      <h3>Internet</h3>
      {allowed === null && !error ? <p className="muted help-copy">Checking…</p> : null}
      {allowed === false ? (
        <p className="muted help-copy">Code Hangar hasn't connected to the internet. The first time it would (an online AI service, or Codex), Windows asks you first. AI on this PC never needs it.</p>
      ) : null}
      {allowed ? (
        <>
          <p className="muted help-copy">You allowed Code Hangar to connect to the internet when you ask it to, for example to send a request to an online AI service. AI on this PC doesn't use it.</p>
          <div className="button-row compact">
            <button
              type="button"
              className="secondary-button"
              disabled={busy}
              onClick={() => void takeBack()}
              data-help="Takes back the permission. The next time Code Hangar would connect to the internet, Windows asks you again. Nothing else changes."
            >
              Ask me again before going online
            </button>
          </div>
        </>
      ) : null}
      {error ? <p className="scan-error">{error}</p> : null}
    </div>
  );
}

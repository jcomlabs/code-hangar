/**
 * A connected app can only ask for a permanent delete; it can never authorize one.
 * The person checks the file in Recovery and deletes it there, or closes the request.
 * "Mark as handled" appears only once Code Hangar has seen that file deleted, and it
 * closes the request through the same reject path as Reject.
 */
export function FinalRemovalRequestNotice({ busy, targetPath = null, handled = false, onRecovery, onReject }: {
  busy: boolean;
  targetPath?: string | null;
  handled?: boolean;
  onRecovery: (targetPath?: string) => void;
  onReject: () => void;
}) {
  return <div className="request-approve">
    <p className="muted help-copy">
      {handled
        ? "You've already deleted this file permanently in Recovery. Mark as handled closes the request, the same way Reject does. The request stays open until you mark it as handled."
        : "A connected app can only ask. To delete this file for good, check it yourself in Recovery. Opening Recovery does not approve this request or remove files. The request stays pending until you reject it."}
    </p>
    <div className="inline-actions">
      <button type="button" className="secondary-button slim" disabled={busy} onClick={() => onRecovery(targetPath ?? undefined)} data-help="Opens Recovery at this file so you can check it yourself. This doesn't approve the request or select anything for deletion.">Review in Recovery</button>
      {handled ? (
        <button type="button" className="secondary-button slim" disabled={busy} onClick={onReject} data-help="Closes this request the same way Reject does. Use it after you've deleted the file yourself in Recovery. Nothing else changes.">Mark as handled</button>
      ) : (
        <button type="button" className="secondary-button slim" disabled={busy} onClick={onReject} data-help="Rejects this request from the connected app. The file stays in the recovery folder.">Reject</button>
      )}
    </div>
  </div>;
}

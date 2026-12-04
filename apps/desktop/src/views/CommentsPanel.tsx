import { useCallback, useEffect, useRef, useState } from "react";
import { MessageSquare, Pencil, Trash2 } from "lucide-react";
import { api } from "../api";
import type { Comment } from "../types";
import { SectionTitle } from "../ui";
import { ConceptHelp } from "../BeginnerHelp";
import { commentsPanelHint, formatCommentMeta, isAgentComment, validateCommentBody } from "../comments";
import { useInlineConfirmFocus } from "../useInlineConfirmFocus";

// A reusable panel that lists and edits the comments attached to one node
// (a project, folder or file). It is keyed entirely by node id and never reads
// the file body, so it is safe to show on sensitive/protected files too.
//
// `connectorBuild` gates the AI-apps mention in the help copy: only the Connector
// edition lets connected AI apps write comments, so the base (Local) edition keeps
// the hint clean of the app's own AI capabilities. Defaults to the clean base copy.
export function CommentsPanel({ nodeId, connectorBuild = false, showHelp = false, scope = "file" }: {
  nodeId: number | null;
  connectorBuild?: boolean;
  /** A "?" on the Comments title, where nothing around the panel has one. */
  showHelp?: boolean;
  /** Whose comments these are. A project page says "Project comments", so they never
   *  read as the same thing as the Details panel's File comments (first-use review, 27 Nov 2026). */
  scope?: "project" | "file";
}) {
  const title = scope === "project" ? "Project comments" : "Comments";
  const [comments, setComments] = useState<Comment[]>([]);
  const [loading, setLoading] = useState(false);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<number | null>(null);
  const [editDraft, setEditDraft] = useState("");
  const [deletingId, setDeletingId] = useState<number | null>(null);
  const [deleteAcknowledged, setDeleteAcknowledged] = useState(false);
  // Keyboard focus (UI-7): opening the confirmation focuses its checkbox; Cancel
  // or Escape goes back to that comment's Delete button; after a delete, the next
  // comment's Delete, then the previous one's, then the "Add a comment" box.
  const addTextareaRef = useRef<HTMLTextAreaElement>(null);
  const { triggerRef, markCancelled, rememberNeighbours, onConfirmKeyDown } = useInlineConfirmFocus(
    deletingId === null ? null : `c-${deletingId}`,
    () => [addTextareaRef.current]
  );
  const cancelDelete = () => {
    markCancelled();
    setDeletingId(null);
    setDeleteAcknowledged(false);
  };

  const reload = useCallback(async (id: number) => {
    setLoading(true);
    try {
      setComments(await api.commentsForNode(id));
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (nodeId == null) {
      setComments([]);
      return;
    }
    setEditingId(null);
    setDeletingId(null);
    setDeleteAcknowledged(false);
    setDraft("");
    void reload(nodeId);
  }, [nodeId, reload]);

  if (nodeId == null) return null;

  const addComment = async () => {
    const validation = validateCommentBody(draft);
    if (!validation.ok) {
      setError(validation.error ?? "Type a comment first.");
      return;
    }
    setBusy(true);
    try {
      const created = await api.commentAdd(nodeId, validation.trimmed);
      setComments((current) => [...current, created]);
      setDraft("");
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const saveEdit = async (commentId: number) => {
    const validation = validateCommentBody(editDraft);
    if (!validation.ok) {
      setError(validation.error ?? "Type a comment first.");
      return;
    }
    setBusy(true);
    try {
      const updated = await api.commentEdit(commentId, validation.trimmed);
      setComments((current) => current.map((c) => (c.id === commentId ? updated : c)));
      setEditingId(null);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const removeComment = async (commentId: number) => {
    if (deletingId !== commentId || !deleteAcknowledged) return;
    // Before the row goes: where focus lands once it has.
    rememberNeighbours(comments.map((c) => `c-${c.id}`), `c-${commentId}`);
    setBusy(true);
    try {
      await api.commentDelete(commentId);
      setComments((current) => current.filter((c) => c.id !== commentId));
      setDeletingId(null);
      setDeleteAcknowledged(false);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="pane-section comments-panel" aria-label={title}>
      <SectionTitle
        icon={<MessageSquare size={15} />}
        label={comments.length > 0 ? `${title} (${comments.length})` : title}
        trailing={showHelp ? <ConceptHelp concept={scope === "project" ? "projectComments" : "fileComments"} /> : undefined}
      />
      <p className="comments-hint">{commentsPanelHint(connectorBuild)}</p>

      {comments.length === 0 && !loading ? (
        <div className="empty-state compact-empty">No comments yet. Add one below.</div>
      ) : (
        <ul className="comment-list">
          {comments.map((comment) => {
            const agent = isAgentComment(comment);
            const editing = editingId === comment.id;
            return (
              <li key={comment.id} className={`comment-row${agent ? " comment-row-agent" : ""}`}>
                <div className="comment-meta">
                  <span>{formatCommentMeta(comment)}</span>
                  {agent ? <span className="comment-agent-badge">AI</span> : null}
                </div>
                {editing ? (
                  <div className="comment-edit">
                    <textarea
                      className="comment-textarea"
                      aria-label="Edit your comment"
                      value={editDraft}
                      onChange={(event) => setEditDraft(event.target.value)}
                      rows={3}
                    />
                    <div className="comment-actions">
                      <button type="button" className="secondary-button" disabled={busy} data-help="Save the new text of your comment." onClick={() => void saveEdit(comment.id)}>
                        Save
                      </button>
                      <button type="button" className="secondary-button" disabled={busy} data-help="Stop editing and keep the comment as it was." onClick={() => setEditingId(null)}>
                        Cancel
                      </button>
                    </div>
                  </div>
                ) : (
                  <>
                    <div className="comment-body">{comment.body}</div>
                    {deletingId === comment.id ? (
                      <div className="comment-delete-confirm" role="group" aria-label="Delete this comment" onKeyDown={onConfirmKeyDown(cancelDelete, busy)}>
                        <label><input type="checkbox" autoFocus checked={deleteAcknowledged} onChange={(event) => setDeleteAcknowledged(event.target.checked)} /> Delete this comment permanently</label>
                        <div>
                          <button type="button" className="secondary-button" disabled={busy} data-help="Keep this comment. Nothing is deleted." onClick={cancelDelete}>Cancel</button>
                          <button type="button" className="danger-button" disabled={busy || !deleteAcknowledged} data-help="Delete this comment permanently. Your files are not affected." onClick={() => void removeComment(comment.id)}>Delete comment</button>
                        </div>
                      </div>
                    ) : <div className="comment-actions">
                      {/* You can edit only your own comments (an AI app's words are kept
                          as written), but you can delete any comment to clean up. */}
                      {!agent ? (
                        <button
                          type="button"
                          className="comment-icon-button"
                          disabled={busy}
                          data-help="Change the text of your comment."
                          onClick={() => {
                            setEditingId(comment.id);
                            setEditDraft(comment.body);
                          }}
                        >
                          <Pencil size={13} /> Edit
                        </button>
                      ) : null}
                      <button
                        type="button"
                        ref={triggerRef(`c-${comment.id}`)}
                        className="comment-icon-button"
                        disabled={busy}
                        data-help={agent ? "Delete this comment an AI app wrote. You confirm first, and your files are not affected." : "Delete your comment. You confirm first, and your files are not affected."}
                        onClick={() => { setDeletingId(comment.id); setDeleteAcknowledged(false); }}
                      >
                        <Trash2 size={13} /> Delete
                      </button>
                    </div>}
                  </>
                )}
              </li>
            );
          })}
        </ul>
      )}

      <div className="comment-add">
        <textarea
          ref={addTextareaRef}
          className="comment-textarea"
          aria-label={scope === "project" ? "Add a project comment" : "Add a comment"}
          placeholder="Add a comment…"
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          rows={2}
        />
        <div className="comment-actions">
          <button
            type="button"
            className="primary-button"
            disabled={busy || !validateCommentBody(draft).ok}
            data-help="Save this note on the selected project, folder or file. It's stored encrypted on this PC."
            onClick={() => void addComment()}
          >
            Add comment
          </button>
        </div>
      </div>

      {error ? <div className="comment-error">{error}</div> : null}
    </section>
  );
}

import {
  presentBackendMessage,
  technicalDetailsAddSomething,
  type BackendMessage,
  type BackendMessageContext
} from "./backendMessage";

interface BackendMessageDetailsProps {
  /** A presented message, or raw backend text to present here. */
  message: BackendMessage | string;
  context?: BackendMessageContext;
  className?: string;
  /** Offer the raw text under a closed "Technical details" toggle (on by default). */
  showTechnical?: boolean;
}

/**
 * Shows one backend message in plain words: what happened, what it means and
 * what to do next. The backend's exact text sits under a closed "Technical
 * details" toggle, and only when it says more than the plain words above it.
 */
export function BackendMessageDetails({ message, context, className, showTechnical = true }: BackendMessageDetailsProps) {
  const presented = typeof message === "string" ? presentBackendMessage(message, context) : message;
  const offerTechnical = showTechnical && technicalDetailsAddSomething(presented);
  return (
    <div
      className={className ? `backend-message ${className}` : "backend-message"}
      data-tone={presented.tone}
      data-code={presented.code}
    >
      <strong className="backend-message-headline">{presented.headline}</strong>
      {presented.detail ? <span className="backend-message-detail">{presented.detail}</span> : null}
      {presented.nextStep ? <span className="backend-message-next">{presented.nextStep}</span> : null}
      {offerTechnical ? (
        <details className="backend-message-technical">
          <summary data-help="Shows diagnostic text from the app. It can contain local details; review it before copying. Opening it changes nothing.">
            Technical details
          </summary>
          <code>{presented.technical.trim()}</code>
        </details>
      ) : null}
    </div>
  );
}

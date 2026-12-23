import { lazy, Suspense } from "react";
const ProviderReview = import.meta.env.MODE === "connector" || import.meta.env.MODE === "test"
  ? lazy(() => import("./DecisionProviderReview").then((module) => ({ default: module.DecisionProviderReview }))) : null;
export function DecisionAssessmentCard({ planJobId, fingerprint, onCheckOutdated }: { planJobId: string | null; fingerprint: string; onCheckOutdated?: () => void }) {
  if (!ProviderReview || !planJobId) return null;
  return <section className="plan-step" aria-label="Second opinion (optional)">
    {/* The caution shows only once Second opinion is set up, never next to its off card. */}
    <Suspense fallback={null}><ProviderReview key={`${planJobId}:${fingerprint}`} planJobId={planJobId} onCheckOutdated={onCheckOutdated} caution="AI can be wrong, and it only sees what Code Hangar scanned. Another program might still need these files, so check the findings yourself before you continue." /></Suspense>
  </section>;
}

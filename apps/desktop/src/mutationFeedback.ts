/** Refresh errors must never turn a completed disk action into a reported failure. */
export async function refreshCompletedMutationViews(
  refreshes: readonly { label: string; run: () => Promise<unknown> }[]
) {
  const results = await Promise.allSettled(refreshes.map((refresh) => Promise.resolve().then(refresh.run)));
  return results.flatMap((result, index) => result.status === "rejected"
    ? [`${refreshes[index].label}: ${result.reason instanceof Error ? result.reason.message : String(result.reason)}`]
    : []);
}

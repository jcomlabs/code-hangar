/** A component's request lifetime, not a backend cancellation mechanism. A file
 * write already sent still finishes and releases its global write lease, but its
 * result/error/finally must not paint a different file or a remounted view. */
export function createAsyncViewScope() {
  let generation = 0;
  let active = false;
  let sequence = 0;
  const requests = new Map<string, number>();
  return {
    activate() {
      const lifetime = ++generation;
      active = true;
      requests.clear();
      return () => {
        if (generation !== lifetime) return;
        active = false;
        generation += 1;
        requests.clear();
      };
    },
    begin(channel: "load" | "action", exclusive = false) {
      if (!active || (exclusive && requests.has(channel))) return null;
      const lifetime = generation;
      const request = ++sequence;
      requests.set(channel, request);
      const current = () => active && generation === lifetime && requests.get(channel) === request;
      return { current, finish: () => { if (current()) requests.delete(channel); } };
    }
  };
}

import { useCallback, useEffect, useRef, useState } from "react";

import { api } from "./api";
import { useRunningTask } from "./runningTasks";
import type { ExplorerMeasureProgress } from "./types";

/** Said by the Explorer when it starts measuring, so Running tasks looks at once. */
export const EXPLORER_MEASURE_STARTED_EVENT = "codehangar-explorer-measure-started";
export function announceExplorerMeasureStarted() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(EXPLORER_MEASURE_STARTED_EVENT));
}

export function explorerMeasureTaskLabel(job: Pick<ExplorerMeasureProgress, "path">): string {
  return `Measuring the size of ${job.path}`;
}

/**
 * Lists the Explorer's folder-size measurements in Running tasks, with the same
 * Stop the Explorer panel has. The measurement also runs after Find all my
 * projects while the Explorer is closed, so this lives in App, not in the
 * Explorer. It reads the backend's own job list: once at start, when a
 * measurement is announced, and every second while one runs; idle, it polls
 * nothing.
 */
export function ExplorerMeasureTasks({ signal }: { signal: number }) {
  const [jobs, setJobs] = useState<ExplorerMeasureProgress[]>([]);
  const [wake, setWake] = useState(0);
  const load = useCallback(() => {
    void api.explorerMeasureStatus().then(setJobs).catch(() => undefined);
  }, []);

  useEffect(() => {
    const onStarted = () => setWake((value) => value + 1);
    window.addEventListener(EXPLORER_MEASURE_STARTED_EVENT, onStarted);
    return () => window.removeEventListener(EXPLORER_MEASURE_STARTED_EVENT, onStarted);
  }, []);
  useEffect(() => { load(); }, [load, signal, wake]);

  const running = jobs.filter((job) => job.state === "running");
  const anyRunning = running.length > 0;
  useEffect(() => {
    if (!anyRunning) return;
    const timer = window.setInterval(load, 1000);
    return () => window.clearInterval(timer);
  }, [anyRunning, load]);

  return <>{running.map((job) => <ExplorerMeasureTask key={`${job.drive}\u0000${job.path}`} job={job} />)}</>;
}

function ExplorerMeasureTask({ job }: { job: ExplorerMeasureProgress }) {
  // Fixed once, so the elapsed time doesn't jump with every poll.
  const startedAt = useRef(Date.now() - job.elapsedMs);
  const [stopping, setStopping] = useState(false);
  useRunningTask({
    id: `explorer-measure:${job.drive}`,
    label: explorerMeasureTaskLabel(job),
    startedAt: startedAt.current,
    stop: {
      label: "Stop",
      help: "Stops measuring. The sizes measured so far are kept.",
      stopping,
      run: () => {
        setStopping(true);
        void api.explorerMeasureStop(job.drive).catch(() => setStopping(false));
      }
    }
  });
  return null;
}
